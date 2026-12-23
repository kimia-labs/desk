//! Widgets in their own window (`?widget=<id>`), for a second monitor. Every window has its own
//! stream and subscriptions over the one set of venue links, wallet and lock state in `App`.
//! The main window owns the list of popped-out widgets: it opens them at launch and puts one back
//! on the board when its window is closed.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::app::{App, Sink, lock};
use crate::dto::{ErrorDto, Sub};

/// Label prefix; `capabilities/popout.json` names the same one.
const PREFIX: &str = "widget-";
const MIN_SIZE: (f64, f64) = (280.0, 200.0);

/// Where a widget window was, in points.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The title bar's middle is on a screen (`(x, y, w, h)` in points), so it can be dragged. False
/// once the monitor it was on is gone.
fn is_reachable(f: &Frame, screens: &[(f64, f64, f64, f64)]) -> bool {
    let (x, y) = (f.x + f.w / 2.0, f.y + 10.0);
    screens
        .iter()
        .any(|&(sx, sy, w, h)| x >= sx && x < sx + w && y >= sy && y < sy + h)
}

/// The id goes into a window label and a URL.
fn label_of(id: &str) -> Result<String, ErrorDto> {
    let is_ok = !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if is_ok {
        Ok(format!("{PREFIX}{id}"))
    } else {
        Err(rejected("bad widget id".into()))
    }
}

pub fn is_widget_window(label: &str) -> bool {
    label.starts_with(PREFIX)
}

fn rejected(message: String) -> ErrorDto {
    desk_model::Error::Other(message).into()
}

fn screens(handle: &AppHandle) -> Vec<(f64, f64, f64, f64)> {
    let points = |p: &PhysicalPosition<i32>, s: &PhysicalSize<u32>, scale: f64| {
        let (p, s) = (p.to_logical::<f64>(scale), s.to_logical::<f64>(scale));
        (p.x, p.y, s.width, s.height)
    };
    handle
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| points(m.position(), m.size(), m.scale_factor()))
        .collect()
}

/// Opens the widget's window; one already open stays as it is.
#[tauri::command]
pub fn widget_window_open(
    handle: AppHandle,
    id: String,
    title: String,
    frame: Option<Frame>,
) -> Result<(), ErrorDto> {
    let label = label_of(&id)?;
    if handle.get_webview_window(&label).is_some() {
        return Ok(());
    }
    let url = tauri::WebviewUrl::App(format!("index.html?widget={id}").into());
    let (w, h) = frame.map_or((720.0, 480.0), |f| (f.w, f.h));
    let mut window = tauri::WebviewWindowBuilder::new(&handle, label, url)
        .title(title)
        .inner_size(w.max(MIN_SIZE.0), h.max(MIN_SIZE.1))
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .theme(Some(tauri::Theme::Dark))
        .background_color(tauri::window::Color(22, 23, 23, 255))
        // prices keep moving while another window covers it
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
    if let Some(f) = frame.filter(|f| is_reachable(f, &screens(&handle))) {
        window = window.position(f.x, f.y);
    }
    window
        .build()
        .map(drop)
        .map_err(|e| rejected(format!("Widget window: {e}")))
}

/// As its red button does: the main window puts the widget back.
#[tauri::command]
pub fn widget_window_close(handle: AppHandle, id: String) -> Result<(), ErrorDto> {
    match handle.get_webview_window(&label_of(&id)?) {
        Some(w) => w.close().map_err(|e| rejected(e.to_string())),
        None => Ok(()),
    }
}

#[derive(Clone, Serialize)]
struct Said {
    from: String,
    text: String,
}

/// Passes a message between Desk's windows (lib/windowSync.ts). A command and not the event
/// permission, which would let a page send any event, "session-locked" among them.
#[tauri::command]
pub fn windows_say(window: WebviewWindow, text: String) -> Result<(), ErrorDto> {
    let from = window.label().to_owned();
    window
        .emit("window-said", Said { from, text })
        .map_err(|e| rejected(e.to_string()))
}

pub fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    let label = window.label();
    match event {
        // only a close by the user or by the widget's own button: quitting keeps it popped out
        tauri::WindowEvent::CloseRequested { .. } if is_widget_window(label) => {
            if let Err(e) = window.emit("widget-closed", &label[PREFIX.len()..]) {
                tracing::warn!(error = %e, "widget-closed event not sent");
            }
        }
        tauri::WindowEvent::Destroyed if is_widget_window(label) => {
            if let Some(app) = window.try_state::<std::sync::Arc<App>>() {
                app.stream_close(label);
            }
        }
        // without its main window a widget has nobody to put it back
        tauri::WindowEvent::Destroyed if label == "main" => {
            for (label, w) in window.webview_windows() {
                if is_widget_window(&label) {
                    let _ = w.destroy();
                }
            }
        }
        _ => {}
    }
}

impl App {
    /// The window's stream; replaces its previous one (page reload). Sends the current desk first.
    pub fn stream_open(&self, window: &str, sink: Sink) {
        sink(crate::dto::StreamEvent::Desk(self.desk()));
        self.sinks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(window.to_owned(), sink);
    }

    /// Full desired subscription set of one window; the venues get every window's together.
    pub fn stream_set(&self, window: &str, subs: Vec<Sub>) {
        let all = {
            let mut by_window = lock(&self.window_subs);
            by_window.insert(window.to_owned(), subs);
            by_window.values().flatten().cloned().collect()
        };
        self.subscribe(all);
    }

    pub(crate) fn stream_close(&self, window: &str) {
        self.sinks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(window);
        self.stream_set(window, vec![]);
        lock(&self.window_subs).remove(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_off_every_screen_is_not_reachable() {
        let screens = [(0.0, 0.0, 1512.0, 982.0), (1512.0, -200.0, 2560.0, 1440.0)];
        let at = |x, y| Frame {
            x,
            y,
            w: 700.0,
            h: 500.0,
        };
        assert!(is_reachable(&at(100.0, 100.0), &screens));
        assert!(is_reachable(&at(2000.0, -150.0), &screens));
        assert!(!is_reachable(&at(2000.0, -150.0), &screens[..1]));
        assert!(!is_reachable(&at(100.0, 1000.0), &screens));
    }

    #[test]
    fn widget_ids_make_safe_labels() {
        assert_eq!(label_of("chart-1a2b").unwrap(), "widget-chart-1a2b");
        assert!(is_widget_window("widget-chart-1a2b") && !is_widget_window("main"));
        for bad in ["", "a&window=backtest", "../x", "a b"] {
            assert!(label_of(bad).is_err(), "{bad}");
        }
    }
}
