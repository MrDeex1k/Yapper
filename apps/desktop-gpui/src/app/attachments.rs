//! Files in the message history: previews, downloads, and the enlarged image.

use super::{
    Yapper,
    appearance::{ACCENT, DANGER, HOVER, LINE, MUTED, PANEL, icon, outline_button, text_length},
    chat_view::message_icon_button,
};
use crate::{
    copy::Language,
    picture,
    server::{
        Failure, Message, Session,
        attachments::{Attachment, ImageInfo},
    },
};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, ObjectFit, RenderImage, Role, SharedString, WeakEntity,
    Window, div, img, px, rgb,
};
use gpui_component::{Disableable, WindowExt};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    sync::{Semaphore, watch},
    task::{AbortHandle, JoinHandle},
};

/// The largest preview in the history, in the pixels of the layout.
const PREVIEW_BOUNDS: (u32, u32) = (360, 300);

/// Previews are decoded for screens with up to two physical pixels per layout pixel.
const PREVIEW_PIXELS: (u32, u32) = (720, 600);

/// The largest enlarged image. Common graphics cards accept textures of this size.
const VIEWER_PIXELS: (u32, u32) = (4096, 4096);

/// Previews out of sight are kept until all of them together need more memory.
const PREVIEW_MEMORY: usize = 64 * 1024 * 1024;

/// How many previews load at once.
const PREVIEW_LOADS: usize = 4;

/// Space around the enlarged image for the window edge, the title, and the button.
const VIEWER_MARGIN: (f32, f32) = (112., 220.);

/// The narrowest dialog that still has room for the file name and the button.
const VIEWER_MIN_WIDTH: f32 = 320.;

const DIALOG_PADDING: f32 = 48.;

/// Stops a request when nothing waits for it anymore.
pub(super) struct Transfer(AbortHandle);

impl Transfer {
    pub(super) fn new<T>(request: &JoinHandle<T>) -> Self {
        Self(request.abort_handle())
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) enum Download {
    Running { received: u64, _transfer: Transfer },
    Failed(Failure),
}

enum Preview {
    Loading(#[expect(dead_code, reason = "held to stop the request on drop")] Transfer),
    Shown {
        image: Arc<RenderImage>,
        /// The last frame of the window that drew the preview.
        used: u64,
    },
    Failed,
}

/// The decoded images of the history.
pub(super) struct Previews {
    entries: HashMap<String, Preview>,
    slots: Arc<Semaphore>,
    frame: u64,
}

impl Default for Previews {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            slots: Arc::new(Semaphore::new(PREVIEW_LOADS)),
            frame: 0,
        }
    }
}

impl Previews {
    /// Notes that the window draws a new frame.
    pub(super) fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// Lets failed previews load again. Returns whether there were any.
    pub(super) fn forget_failures(&mut self) -> bool {
        let known = self.entries.len();
        self.entries
            .retain(|_, preview| !matches!(preview, Preview::Failed));
        self.entries.len() != known
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        for (_, preview) in self.entries.drain() {
            if let Preview::Shown { image, .. } = preview {
                cx.drop_image(image, None);
            }
        }
    }

    /// Removes the images that were out of sight the longest until the rest fits in the limit.
    fn evict(&mut self, limit: usize) -> Vec<Arc<RenderImage>> {
        let mut total = 0;
        let mut unused = Vec::new();
        for (id, preview) in &self.entries {
            if let Preview::Shown { image, used } = preview {
                let size = memory(image);
                total += size;
                if *used < self.frame {
                    unused.push((*used, size, id.clone()));
                }
            }
        }
        unused.sort_unstable();
        let mut removed = Vec::new();
        for (_, size, id) in unused {
            if total <= limit {
                break;
            }
            total -= size;
            if let Some(Preview::Shown { image, .. }) = self.entries.remove(&id) {
                removed.push(image);
            }
        }
        removed
    }
}

fn memory(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .filter_map(|frame| image.as_bytes(frame))
        .map(<[u8]>::len)
        .sum()
}

/// Shows an upload or a download in whole percent.
pub(super) fn percent(done: u64, size: u64) -> u64 {
    (done * 100).checked_div(size).unwrap_or(0).min(100)
}

/// Replaces what a file name must not contain on Windows or Linux.
fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|character| match character {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect();
    // Windows drops trailing dots, and names of only dots mean folders.
    match name.trim_end_matches(['.', ' ']) {
        "" => "file".to_owned(),
        name => name.to_owned(),
    }
}

fn download_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

async fn load_picture(
    session: Session,
    attachment: Attachment,
    media_type: String,
    bounds: (u32, u32),
) -> Result<RenderImage, Failure> {
    let bytes = session.attachment_bytes(&attachment).await?;
    tokio::task::spawn_blocking(move || picture::decode(&bytes, &media_type, bounds))
        .await
        .map_err(|_| Failure::DamagedImage)?
        .map_err(|_| Failure::DamagedImage)
}

impl Yapper {
    /// Starts loading the previews of a message that is about to be drawn.
    pub(super) fn prepare_previews(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(admission), Some(message)) = (
            &self.admission,
            self.chat
                .as_ref()
                .and_then(|chat| chat.messages.as_ref())
                .and_then(|messages| messages.get(index)),
        ) else {
            return;
        };
        for attachment in &message.attachments {
            let Some(info) = &attachment.image else {
                continue;
            };
            if let Some(preview) = self.previews.entries.get_mut(&attachment.id) {
                if let Preview::Shown { used, .. } = preview {
                    *used = self.previews.frame;
                }
                continue;
            }
            let load = load_picture(
                admission.session.clone(),
                attachment.clone(),
                info.media_type.clone(),
                PREVIEW_PIXELS,
            );
            let slots = self.previews.slots.clone();
            let request = self.runtime.spawn(async move {
                let _slot = slots.acquire().await.map_err(|_| Failure::Network)?;
                load.await
            });
            let transfer = Transfer::new(&request);
            let id = attachment.id.clone();
            self.previews
                .entries
                .insert(id.clone(), Preview::Loading(transfer));
            cx.spawn(async move |this, cx| {
                let result = request.await.unwrap_or(Err(Failure::Network));
                let _ = this.update(cx, |app, cx| app.show_preview(&id, result, cx));
            })
            .detach();
        }
    }

    fn show_preview(
        &mut self,
        id: &str,
        result: Result<RenderImage, Failure>,
        cx: &mut Context<Self>,
    ) {
        let used = self.previews.frame;
        let Some(preview) = self.previews.entries.get_mut(id) else {
            return;
        };
        match result {
            Ok(image) => {
                *preview = Preview::Shown {
                    image: Arc::new(image),
                    used,
                };
                for image in self.previews.evict(PREVIEW_MEMORY) {
                    cx.drop_image(image, None);
                }
            }
            Err(_) => {
                *preview = Preview::Failed;
                // The row of the file is lower than the space for the preview.
                self.remeasure_history();
            }
        }
        cx.notify();
    }

    pub(super) fn message_files(&self, message: &Message, cx: &mut Context<Self>) -> Div {
        div()
            .mt(px(8.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .children(message.attachments.iter().map(|attachment| {
                match (&attachment.image, self.previews.entries.get(&attachment.id)) {
                    (None, _) | (Some(_), Some(Preview::Failed)) => {
                        self.file_row(attachment, cx).into_any_element()
                    }
                    (Some(info), Some(Preview::Shown { image, .. })) => {
                        self.preview(attachment, info, Some(image), cx)
                    }
                    (Some(info), Some(Preview::Loading(_)) | None) => {
                        self.preview(attachment, info, None, cx)
                    }
                }
            }))
    }

    fn preview(
        &self,
        attachment: &Attachment,
        info: &ImageInfo,
        image: Option<&Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copy = self.language.copy();
        let (width, height) = picture::fit((info.width, info.height), PREVIEW_BOUNDS);
        let (width, height) = (px(width as f32), px(height as f32));
        let opened = attachment.clone();
        div()
            .id(SharedString::from(format!("image-{}", attachment.id)))
            .role(Role::Button)
            .aria_label(format!("{}: {}", copy.enlarge_image, attachment.name))
            .tab_index(0)
            .max_w_full()
            .w(width)
            .h(height)
            .rounded(px(8.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(PANEL))
            .focus_visible(|style| style.border_color(rgb(ACCENT)))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, window, cx| {
                app.enlarge_image(&opened, window, cx);
            }))
            .children(image.map(|image| {
                img(image.clone())
                    // The state of an animation belongs to the identified element.
                    .id("picture")
                    .size_full()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Contain)
            }))
            .into_any_element()
    }

    fn file_row(&self, attachment: &Attachment, cx: &mut Context<Self>) -> Div {
        let copy = self.language.copy();
        let download = self.downloads.get(&attachment.id);
        let id = attachment.id.clone();
        let chip = file_chip(
            &attachment.name,
            self.download_note(attachment),
            match download {
                Some(Download::Failed(failure)) => Some(self.language.failure(*failure)),
                Some(Download::Running { .. }) | None => None,
            },
        );
        if let Some(Download::Running { .. }) = download {
            return chip.child(
                message_icon_button(
                    format!("cancel-download-{id}"),
                    "icons/x.svg",
                    copy.cancel_download,
                    DANGER,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.cancel_download(&id, cx))),
            );
        }
        let attachment = attachment.clone();
        chip.child(
            message_icon_button(
                format!("download-{id}"),
                "icons/download.svg",
                copy.download_file,
                ACCENT,
                false,
                cx,
            )
            .on_click(cx.listener(move |app, _, _, cx| app.download(&attachment, cx))),
        )
    }

    /// Shows the size of a file, with the part that has arrived during a download.
    fn download_note(&self, attachment: &Attachment) -> String {
        let size = self.language.file_size(attachment.size);
        match self.downloads.get(&attachment.id) {
            Some(Download::Running { received, .. }) => {
                format!("{}% / {size}", percent(*received, attachment.size))
            }
            Some(Download::Failed(_)) | None => size,
        }
    }

    fn cancel_download(&mut self, id: &str, cx: &mut Context<Self>) {
        self.downloads.remove(id);
        cx.notify();
    }

    /// Asks where to save a file, then downloads it there.
    fn download(&mut self, attachment: &Attachment, cx: &mut Context<Self>) {
        let Some(session) = self
            .admission
            .as_ref()
            .map(|admission| admission.session.clone())
        else {
            return;
        };
        self.downloads.remove(&attachment.id);
        cx.notify();
        let answer = cx.prompt_for_new_path(&download_folder(), Some(&safe_name(&attachment.name)));
        let attachment = attachment.clone();
        cx.spawn(async move |this, cx| {
            // A dropped answer means that the window closed without a choice.
            let Ok(answer) = answer.await else { return };
            let _ = this.update(cx, |app, cx| match answer {
                Ok(Some(destination)) => app.save(session, attachment, &destination, cx),
                Ok(None) => {}
                Err(_) => {
                    app.downloads
                        .insert(attachment.id, Download::Failed(Failure::FilePicker));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save(
        &mut self,
        session: Session,
        attachment: Attachment,
        destination: &Path,
        cx: &mut Context<Self>,
    ) {
        if self.admission.is_none() || self.is_downloading(&attachment.id) {
            return;
        }
        let (progress, mut moved) = watch::channel(0);
        let id = attachment.id.clone();
        let size = attachment.size;
        let destination = destination.to_owned();
        let request = self.runtime.spawn(async move {
            session
                .save_attachment(&attachment, &destination, progress)
                .await
        });
        self.downloads.insert(
            id.clone(),
            Download::Running {
                received: 0,
                _transfer: Transfer::new(&request),
            },
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            while moved.changed().await.is_ok() {
                let next = *moved.borrow_and_update();
                let shown = this.update(cx, |app, cx| {
                    if let Some(Download::Running { received, .. }) = app.downloads.get_mut(&id) {
                        let changed = percent(*received, size) != percent(next, size);
                        *received = next;
                        if changed {
                            cx.notify();
                        }
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let Ok(result) = request.await else {
                // Cancelled. Another download of the file may already run.
                return;
            };
            let _ = this.update(cx, |app, cx| {
                match result {
                    Ok(()) => app.downloads.remove(&id),
                    Err(failure) => app.downloads.insert(id, Download::Failed(failure)),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn is_downloading(&self, id: &str) -> bool {
        matches!(self.downloads.get(id), Some(Download::Running { .. }))
    }

    fn enlarge_image(
        &mut self,
        attachment: &Attachment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(admission), Some(info)) = (&self.admission, &attachment.image) else {
            return;
        };
        let load = self.runtime.spawn(load_picture(
            admission.session.clone(),
            attachment.clone(),
            info.media_type.clone(),
            VIEWER_PIXELS,
        ));
        let thumbnail = match self.previews.entries.get(&attachment.id) {
            Some(Preview::Shown { image, .. }) => Some(image.clone()),
            Some(Preview::Loading(_) | Preview::Failed) | None => None,
        };
        self.release_push_to_talk(cx);
        let size = (info.width, info.height);
        let app = cx.entity();
        let viewer = cx.new(|cx| {
            Viewer::new(
                &app,
                attachment.clone(),
                size,
                self.language,
                thumbnail,
                load,
                cx,
            )
        });
        let title = SharedString::from(attachment.name.clone());
        window.open_dialog(cx, move |dialog, window, _| {
            let (width, _) = viewer_size(size, window);
            dialog
                .title(div().pr(px(24.)).truncate().child(title.clone()))
                .w(px(width.max(VIEWER_MIN_WIDTH) + DIALOG_PADDING))
                .margin_top(px(32.))
                .child(viewer.clone())
        });
    }
}

/// Fits the image in the window. It never appears larger than its own size.
fn viewer_size((width, height): (u32, u32), window: &Window) -> (f32, f32) {
    let available = window.viewport_size();
    let (width, height) = (width as f32, height as f32);
    let scale = ((f32::from(available.width) - VIEWER_MARGIN.0) / width)
        .min((f32::from(available.height) - VIEWER_MARGIN.1) / height)
        .clamp(0., 1.);
    ((width * scale).max(1.), (height * scale).max(1.))
}

/// An enlarged image with its download.
struct Viewer {
    app: WeakEntity<Yapper>,
    attachment: Attachment,
    size: (u32, u32),
    language: Language,
    /// The preview stands in until the full image arrives.
    thumbnail: Option<Arc<RenderImage>>,
    picture: Option<Arc<RenderImage>>,
    failure: Option<Failure>,
    _transfer: Transfer,
}

impl Viewer {
    fn new(
        app: &Entity<Yapper>,
        attachment: Attachment,
        size: (u32, u32),
        language: Language,
        thumbnail: Option<Arc<RenderImage>>,
        load: JoinHandle<Result<RenderImage, Failure>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(app, |_, _, cx| cx.notify()).detach();
        cx.on_release(|viewer, cx| {
            if let Some(picture) = viewer.picture.take() {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        let transfer = Transfer::new(&load);
        cx.spawn(async move |this, cx| {
            let result = load.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |viewer, cx| {
                match result {
                    Ok(picture) => viewer.picture = Some(Arc::new(picture)),
                    Err(failure) => viewer.failure = Some(failure),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            app: app.downgrade(),
            attachment,
            size,
            language,
            thumbnail,
            picture: None,
            failure: None,
            _transfer: transfer,
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = self.language.copy();
        let (width, height) = viewer_size(self.size, window);
        let (note, failure, running) = self.app.upgrade().map_or_else(
            || (String::new(), None, false),
            |app| {
                let app = app.read(cx);
                let failure = match app.downloads.get(&self.attachment.id) {
                    Some(Download::Failed(failure)) => Some(*failure),
                    Some(Download::Running { .. }) | None => None,
                };
                (
                    app.download_note(&self.attachment),
                    failure,
                    app.is_downloading(&self.attachment.id),
                )
            },
        );
        let failure = failure.or(self.failure);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div().flex().justify_center().child(
                    div().w(px(width)).h(px(height)).bg(rgb(PANEL)).children(
                        self.picture
                            .as_ref()
                            .or(self.thumbnail.as_ref())
                            .map(|picture| {
                                img(picture.clone())
                                    .id("enlarged")
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                            }),
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .text_size(text_length(13.))
                    .text_color(rgb(if failure.is_some() { DANGER } else { MUTED }))
                    .child(div().min_w(px(0.)).child(failure.map_or_else(
                        || SharedString::from(note),
                        |failure| self.language.failure(failure).into(),
                    )))
                    .child(if running {
                        outline_button("viewer-cancel-download", cx)
                            .label(copy.cancel_download)
                            .on_click(cx.listener(|viewer, _, _, cx| {
                                let id = viewer.attachment.id.clone();
                                let _ = viewer
                                    .app
                                    .update(cx, |app, cx| app.cancel_download(&id, cx));
                            }))
                    } else {
                        outline_button("viewer-download", cx)
                            .label(copy.download_file)
                            .disabled(self.app.upgrade().is_none())
                            .on_click(cx.listener(|viewer, _, _, cx| {
                                let attachment = viewer.attachment.clone();
                                let _ = viewer
                                    .app
                                    .update(cx, |app, cx| app.download(&attachment, cx));
                            }))
                    }),
            )
    }
}

/// Shows the name of a file with a note or an error below it. Actions go at the end.
pub(super) fn file_chip(name: &str, note: String, failure: Option<&'static str>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .w(text_length(280.))
        .max_w_full()
        .min_h(text_length(53.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(PANEL))
        .hover(|style| style.border_color(rgb(HOVER)))
        .child(icon("icons/file.svg", 18., MUTED))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .truncate()
                        .text_size(text_length(13.))
                        .child(name.to_owned()),
                )
                .child(match failure {
                    Some(failure) => div()
                        .text_size(text_length(12.))
                        .text_color(rgb(DANGER))
                        .child(failure),
                    None => div()
                        .text_size(text_length(12.))
                        .text_color(rgb(MUTED))
                        .child(note),
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Frame, RgbaImage};

    #[test]
    fn a_file_name_is_safe_on_every_system() {
        for (name, expected) in [
            ("raport.pdf", "raport.pdf"),
            ("a/b\\c:d*?.txt", "a_b_c_d__.txt"),
            ("line\nbreak", "line_break"),
            ("..", "file"),
            ("name. ", "name"),
        ] {
            assert_eq!(safe_name(name), expected, "name {name:?}");
        }
    }

    #[test]
    fn progress_of_an_empty_file_is_defined() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(3, 3), 100);
    }

    #[test]
    fn the_longest_unseen_previews_leave_first() {
        let shown = |used| Preview::Shown {
            image: Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::new(5, 5))])),
            used,
        };
        let mut previews = Previews {
            frame: 3,
            ..Previews::default()
        };
        for (id, used) in [("old", 1), ("older", 0), ("visible", 3)] {
            previews.entries.insert(id.to_owned(), shown(used));
        }
        assert_eq!(previews.evict(300).len(), 0);
        assert_eq!(previews.evict(200).len(), 1);
        assert!(!previews.entries.contains_key("older"));
        assert_eq!(previews.evict(0).len(), 1);
        assert!(previews.entries.contains_key("visible"));
    }
}
