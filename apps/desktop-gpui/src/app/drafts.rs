//! Files that wait in the message field until the message is sent.

use super::{
    Yapper,
    appearance::{ACCENT, DANGER},
    attachments::{Transfer, file_chip, percent},
    chat::Chat,
    chat_view::message_icon_button,
};
use crate::{
    picture,
    server::{
        Failure,
        attachments::{MAX_FILE_BYTES, MAX_FILES, Source, UploadProgress},
    },
};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClipboardEntry, ClipboardItem, Context, Div, ExternalPaths, Image, ImageFormat,
    PathPromptOptions, div, px,
};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::watch;
use uuid::Uuid;

/// A file added to a message that is not sent yet.
pub(super) struct DraftFile {
    key: Uuid,
    name: String,
    size: u64,
    source: Source,
    state: FileState,
}

enum FileState {
    Uploading {
        /// Known once the server has reserved space for the file.
        id: Option<String>,
        sent: u64,
        _transfer: Transfer,
    },
    Ready(String),
    Failed(Failure),
}

/// A file as it comes from the file window, a drop, or the clipboard.
struct NewFile {
    name: String,
    size: u64,
    source: Source,
}

impl DraftFile {
    /// The file on the server, once all of it is there.
    pub(super) fn uploaded(&self) -> Option<&str> {
        match &self.state {
            FileState::Ready(id) => Some(id),
            FileState::Uploading { .. } | FileState::Failed(_) => None,
        }
    }

    /// The space that the file holds on the server, uploaded or not.
    fn into_reserved(self) -> Option<String> {
        match self.state {
            FileState::Uploading { id, .. } => id,
            FileState::Ready(id) => Some(id),
            FileState::Failed(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn ready(id: &str) -> Self {
        Self::test(FileState::Ready(id.to_owned()))
    }

    #[cfg(test)]
    pub(super) fn failed() -> Self {
        Self::test(FileState::Failed(Failure::Network))
    }

    #[cfg(test)]
    fn test(state: FileState) -> Self {
        Self {
            key: Uuid::new_v4(),
            name: "notes.txt".to_owned(),
            size: 1,
            source: Source::Memory(Arc::from([0])),
            state,
        }
    }
}

/// Another try cannot help a file that the server refuses for its content.
fn can_retry(failure: Failure) -> bool {
    !matches!(failure, Failure::AttachmentTooLarge | Failure::DamagedImage)
}

/// Reads what the upload needs to know about the files. Folders are left out.
fn inspect(paths: Vec<PathBuf>) -> Result<Vec<NewFile>, Failure> {
    let mut files = Vec::new();
    for path in paths {
        let metadata = std::fs::metadata(&path).map_err(|_| Failure::FileRead)?;
        let Some(name) = path.file_name().filter(|_| metadata.is_file()) else {
            continue;
        };
        files.push(NewFile {
            name: name.to_string_lossy().into_owned(),
            size: metadata.len(),
            source: Source::Path(path),
        });
    }
    Ok(files)
}

/// Windows offers screenshots as bitmaps, which are large and have no preview.
fn pasted_image(image: &Image) -> NewFile {
    let png = (image.format == ImageFormat::Bmp)
        .then(|| picture::png_from_bitmap(&image.bytes).ok())
        .flatten();
    let (extension, bytes) = match &png {
        Some(png) => ("png", png),
        None => (image.format.extension(), &image.bytes),
    };
    NewFile {
        name: format!("image.{extension}"),
        size: bytes.len() as u64,
        source: Source::Memory(Arc::from(bytes.as_slice())),
    }
}

impl Yapper {
    pub(super) fn pick_files(&mut self, cx: &mut Context<Self>) {
        let Some(generation) = self.chat.as_ref().map(|chat| chat.generation) else {
            return;
        };
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.language.copy().add_files.into()),
        });
        cx.spawn(async move |this, cx| {
            // A dropped answer means that the window closed without a choice.
            let Ok(answer) = answer.await else { return };
            let _ = this.update(cx, |app, cx| match answer {
                Ok(Some(paths)) => app.add_paths(generation, paths, cx),
                Ok(None) => {}
                Err(_) => app.show_file_failure(generation, Failure::FilePicker, cx),
            });
        })
        .detach();
    }

    pub(super) fn drop_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if self.search.open {
            return;
        }
        if let Some(chat) = self
            .chat
            .as_ref()
            .filter(|chat| chat.edit.is_none() && chat.poll_form.is_none())
        {
            self.add_paths(chat.generation, paths.paths().to_vec(), cx);
        }
    }

    /// Takes files and images from the clipboard. Text, even next to an image, stays text.
    pub(super) fn paste_files(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let Some(generation) = self
            .chat
            .as_ref()
            .filter(|chat| chat.edit.is_none())
            .map(|chat| chat.generation)
        else {
            return false;
        };
        let mut paths = Vec::new();
        let mut images = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(text) if !text.text().is_empty() => return false,
                ClipboardEntry::String(_) => {}
                ClipboardEntry::ExternalPaths(files) => paths.extend_from_slice(files.paths()),
                ClipboardEntry::Image(image) => images.push(image.clone()),
            }
        }
        if !paths.is_empty() {
            self.add_paths(generation, paths, cx);
        } else if !images.is_empty() {
            self.add_images(generation, images, cx);
        } else {
            return false;
        }
        true
    }

    fn add_paths(&mut self, generation: Uuid, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // A network folder can answer slowly, so the window does not wait for it.
        let files = self.runtime.spawn_blocking(move || inspect(paths));
        cx.spawn(async move |this, cx| {
            let files = files.await.unwrap_or(Err(Failure::FileRead));
            let _ = this.update(cx, |app, cx| match files {
                Ok(files) => app.add_files(generation, files, cx),
                Err(failure) => app.show_file_failure(generation, failure, cx),
            });
        })
        .detach();
    }

    fn add_images(&mut self, generation: Uuid, images: Vec<Image>, cx: &mut Context<Self>) {
        // A large bitmap takes a moment to pack, so the window does not wait for it.
        let files = self
            .runtime
            .spawn_blocking(move || images.iter().map(pasted_image).collect());
        cx.spawn(async move |this, cx| {
            let files = files.await;
            let _ = this.update(cx, |app, cx| match files {
                Ok(files) => app.add_files(generation, files, cx),
                Err(_) => app.show_file_failure(generation, Failure::FileRead, cx),
            });
        })
        .detach();
    }

    /// Adds the files that fit in the message and starts their uploads.
    fn add_files(&mut self, generation: Uuid, files: Vec<NewFile>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_mut(generation) else {
            return;
        };
        let room = MAX_FILES.saturating_sub(chat.files.len());
        chat.send_error = (files.len() > room).then_some(Failure::TooManyFiles);
        for file in files.into_iter().take(room) {
            let key = Uuid::new_v4();
            let state = if file.size > MAX_FILE_BYTES {
                FileState::Failed(Failure::AttachmentTooLarge)
            } else {
                self.upload(key, file.name.clone(), file.source.clone(), cx)
            };
            if let Some(chat) = self.chat_mut(generation) {
                chat.files.push(DraftFile {
                    key,
                    name: file.name,
                    size: file.size,
                    source: file.source,
                    state,
                });
            }
        }
        cx.notify();
    }

    fn show_file_failure(&mut self, generation: Uuid, failure: Failure, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_mut(generation) {
            chat.send_error = Some(failure);
            cx.notify();
        }
    }

    pub(super) fn chat_mut(&mut self, generation: Uuid) -> Option<&mut Chat> {
        self.chat
            .iter_mut()
            .chain(self.inactive_chats.values_mut())
            .find(|chat| chat.generation == generation)
    }

    fn draft_file(&mut self, key: Uuid) -> Option<&mut DraftFile> {
        self.chat
            .iter_mut()
            .chain(self.inactive_chats.values_mut())
            .flat_map(|chat| &mut chat.files)
            .find(|file| file.key == key)
    }

    fn upload(&self, key: Uuid, name: String, source: Source, cx: &mut Context<Self>) -> FileState {
        let Some(admission) = &self.admission else {
            return FileState::Failed(Failure::Network);
        };
        let session = admission.session.clone();
        let slots = self.upload_slots.clone();
        let (progress, mut moved) = watch::channel(UploadProgress::default());
        let request = self.runtime.spawn(async move {
            let _slot = slots.acquire().await.map_err(|_| Failure::Network)?;
            session.upload_attachment(&name, &source, progress).await
        });
        let transfer = Transfer::new(&request);
        cx.spawn(async move |this, cx| {
            while moved.changed().await.is_ok() {
                let progress = moved.borrow_and_update().clone();
                let shown = this.update(cx, |app, cx| {
                    let Some(DraftFile {
                        size,
                        state: FileState::Uploading { id, sent, .. },
                        ..
                    }) = app.draft_file(key)
                    else {
                        return;
                    };
                    let changed = percent(*sent, *size) != percent(progress.sent, *size);
                    *id = progress.id;
                    *sent = progress.sent;
                    if changed {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = request.await.unwrap_or(Err(Failure::Network));
            let _ = this.update(cx, |app, cx| {
                let Some(file) = app.draft_file(key) else {
                    return;
                };
                let failed = result.as_ref().err().copied();
                let next = match result {
                    Ok(attachment) => FileState::Ready(attachment.id),
                    Err(failure) => FileState::Failed(failure),
                };
                let previous = std::mem::replace(&mut file.state, next);
                if failed.is_some()
                    && let FileState::Uploading { id: Some(id), .. } = previous
                {
                    app.discard(id);
                }
                cx.notify();
            });
        })
        .detach();
        FileState::Uploading {
            id: None,
            sent: 0,
            _transfer: transfer,
        }
    }

    fn retry_upload(&mut self, key: Uuid, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file(key) else {
            return;
        };
        let (name, source) = (file.name.clone(), file.source.clone());
        let state = self.upload(key, name, source, cx);
        if let Some(file) = self.draft_file(key) {
            file.state = state;
        }
        cx.notify();
    }

    fn remove_file(&mut self, key: Uuid, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut().filter(|chat| !chat.sending) else {
            return;
        };
        let Some(index) = chat.files.iter().position(|file| file.key == key) else {
            return;
        };
        let file = chat.files.remove(index);
        chat.send_error = None;
        if let Some(id) = file.into_reserved() {
            self.discard(id);
        }
        cx.notify();
    }

    /// Frees the space of a file early. The server removes it later if this fails.
    fn discard(&self, id: String) {
        if let Some(admission) = &self.admission {
            let session = admission.session.clone();
            self.runtime
                .spawn(async move { session.discard_attachment(&id).await });
        }
    }

    pub(super) fn draft_files(&self, chat: &Chat, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap(px(8.)).children(
            chat.files
                .iter()
                .map(|file| self.draft_chip(file, chat, cx)),
        )
    }

    fn draft_chip(&self, file: &DraftFile, chat: &Chat, cx: &mut Context<Self>) -> AnyElement {
        let copy = self.language.copy();
        let key = file.key;
        let (note, failure) = match &file.state {
            FileState::Uploading { sent, .. } => (
                format!("{} {}%", copy.uploading, percent(*sent, file.size)),
                None,
            ),
            FileState::Ready(_) => (self.language.file_size(file.size), None),
            FileState::Failed(failure) => (String::new(), Some(*failure)),
        };
        file_chip(
            &file.name,
            note,
            failure.map(|failure| self.language.failure(failure)),
        )
        .when(failure.is_some_and(can_retry), |chip| {
            chip.child(
                message_icon_button(
                    format!("retry-upload-{key}"),
                    "icons/rotate-cw.svg",
                    copy.retry_upload,
                    ACCENT,
                    chat.sending,
                    cx,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.retry_upload(key, cx))),
            )
        })
        .child(
            message_icon_button(
                format!("remove-file-{key}"),
                "icons/x.svg",
                copy.remove_file,
                DANGER,
                chat.sending,
                cx,
            )
            .on_click(cx.listener(move |app, _, _, cx| app.remove_file(key, cx))),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_left_out_and_missing_files_are_reported() {
        let folder = std::env::temp_dir().join(format!("yapper-test-{}", Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("zażółć.txt");
        std::fs::write(&file, "text").unwrap();

        let files = inspect(vec![folder.clone(), file]).unwrap();
        let missing = inspect(vec![folder.join("missing")]);
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!((files[0].name.as_str(), files[0].size), ("zażółć.txt", 4));
        assert_eq!(missing.err(), Some(Failure::FileRead));
    }
}
