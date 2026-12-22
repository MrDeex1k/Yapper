//! Reopens the window where the user left it.

use super::Yapper;
use gpui::{App, Bounds, Context, DisplayId, Pixels, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub(super) const MIN_WIDTH: f32 = 560.;
pub(super) const MIN_HEIGHT: f32 = 480.;

/// Moving a window reports many positions, so the file waits for the last one.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// The place of a window that is neither maximized nor full screen, in logical pixels.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub(super) struct Placement {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
    /// The stable identifier of the display, where the system has one.
    display: Option<String>,
}

impl Placement {
    fn new(bounds: WindowBounds, display: Option<String>) -> Self {
        let (WindowBounds::Windowed(place)
        | WindowBounds::Maximized(place)
        | WindowBounds::Fullscreen(place)) = bounds;
        Self {
            x: place.origin.x.into(),
            y: place.origin.y.into(),
            width: place.size.width.into(),
            height: place.size.height.into(),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
            display,
        }
    }

    /// Keeps the normal size of a maximized window when the system reports only the current one.
    ///
    /// X11 does this, and without the earlier place the window could not become smaller again.
    fn keeping_normal_size(mut self, earlier: Option<&Self>, current: Bounds<Pixels>) -> Self {
        let covers = size(px(self.width), px(self.height)) == current.size;
        if let Some(earlier) = earlier.filter(|_| self.maximized && covers) {
            (self.x, self.y) = (earlier.x, earlier.y);
            (self.width, self.height) = (earlier.width, earlier.height);
        }
        self
    }

    /// Returns the saved place, or `None` when the title bar would be outside this display.
    fn within(&self, display: Bounds<Pixels>) -> Option<WindowBounds> {
        let place = Bounds::new(
            point(px(self.x), px(self.y)),
            size(
                px(self.width.max(MIN_WIDTH)),
                px(self.height.max(MIN_HEIGHT)),
            ),
        );
        let title_bar = point(place.center().x, place.origin.y);
        display.contains(&title_bar).then_some(if self.maximized {
            WindowBounds::Maximized(place)
        } else {
            WindowBounds::Windowed(place)
        })
    }
}

/// Returns where to open the window. A display that is gone moves it to the center of the main one.
pub(super) fn restore(saved: Option<&Placement>, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let restored = saved.and_then(|saved| {
        let displays = cx.displays();
        let display = displays
            .iter()
            .find(|display| {
                let id = display.uuid().ok().map(|id| id.to_string());
                id.is_some() && id == saved.display
            })
            .cloned()
            .or_else(|| cx.primary_display())?;
        Some((saved.within(display.bounds())?, Some(display.id())))
    });
    restored.unwrap_or_else(|| {
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        (WindowBounds::Windowed(bounds), None)
    })
}

impl Yapper {
    pub(super) fn watch_placement(window: &mut Window, cx: &mut Context<Self>) {
        // The first change is handled only after this, so it cannot replace the saved state.
        #[cfg(target_os = "linux")]
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY / 2).await;
            let _ = this.update_in(cx, |app, window, _| {
                // An X11 window manager can miss a request made before the window is on screen.
                let maximized = app.preferences.window.as_ref().is_some_and(|w| w.maximized);
                if maximized && !window.is_maximized() {
                    window.zoom_window();
                }
            });
        })
        .detach();

        cx.observe_window_bounds(window, |app, window, cx| {
            app.placement_task = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                let _ = this.update_in(cx, |app, window, cx| app.save_placement(window, cx));
            }));
        })
        .detach();

        // A window closed right after a move leaves no time for the delayed save.
        let app = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| app.save_placement(window, cx));
            true
        });
    }

    fn save_placement(&mut self, window: &Window, cx: &App) {
        // A minimized window does not report whether it was maximized.
        if cfg!(target_os = "windows") && !window.visibility().is_visible() {
            return;
        }
        let display = window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|id| id.to_string());
        let earlier = self.preferences.window.as_ref();
        let placement = Placement::new(window.window_bounds(), display)
            .keeping_normal_size(earlier, window.bounds());
        if earlier != Some(&placement) {
            self.preferences.window = Some(placement);
            self.preferences.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_window_returns_to_its_place_and_state() {
        let display = area(0., 0., 1920., 1080.);
        for bounds in [
            WindowBounds::Windowed(area(100., 50., 900., 700.)),
            WindowBounds::Maximized(area(100., 50., 900., 700.)),
        ] {
            assert_eq!(Placement::new(bounds, None).within(display), Some(bounds));
        }
    }

    #[test]
    fn a_maximized_window_keeps_its_normal_size() {
        let normal = Placement::new(WindowBounds::Windowed(area(100., 50., 900., 700.)), None);
        let screen = area(0., 0., 1920., 1080.);
        let maximized = Placement::new(WindowBounds::Maximized(screen), None)
            .keeping_normal_size(Some(&normal), screen);
        assert_eq!(
            maximized,
            Placement {
                maximized: true,
                ..normal.clone()
            }
        );

        let reported = Placement::new(WindowBounds::Maximized(area(5., 5., 800., 600.)), None);
        let kept = reported.clone().keeping_normal_size(Some(&normal), screen);
        assert_eq!(kept, reported, "a size that the system reports wins");
    }

    #[test]
    fn full_screen_reopens_as_a_window() {
        let place = area(100., 50., 900., 700.);
        let saved = Placement::new(WindowBounds::Fullscreen(place), None);
        assert_eq!(
            saved.within(area(0., 0., 1920., 1080.)),
            Some(WindowBounds::Windowed(place))
        );
    }

    #[test]
    fn a_window_outside_the_display_is_not_restored() {
        let saved = Placement::new(
            WindowBounds::Windowed(area(2500., 50., 900., 700.)),
            Some("gone".to_owned()),
        );
        assert_eq!(saved.within(area(0., 0., 1920., 1080.)), None);
    }
}
