//! Quitting with algos, live strategies or pairs at work asks first: they stop with the app.
//! Dock > Quit, a logout and a shutdown ask macOS's way (`ask_on_terminate`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Emitter, Manager};

use crate::app::App;
use crate::strategies::Strategies;

pub const QUIT_ID: &str = "quit-desk";
/// Asking again this soon quits anyway, so a frozen window can't trap the user.
const INSIST: Duration = Duration::from_secs(10);

static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
/// The user already said yes.
static LEAVING: AtomicBool = AtomicBool::new(false);

pub fn exit(handle: &AppHandle) {
    LEAVING.store(true, Ordering::Relaxed);
    handle.exit(0);
}

/// True to quit now. Otherwise the UI was told to ask.
pub fn may_quit(handle: &AppHandle) -> bool {
    let algos = handle.try_state::<Arc<App>>().map_or(0, |a| {
        a.running_algos() + a.busy_pairs().len() + a.auto_running()
    });
    let strategies = handle
        .try_state::<Arc<Strategies>>()
        .map_or(0, |s| s.running_live());
    let running = algos + strategies;
    // what the venue goes on with alone is worth a word too
    let has_loose_ends = || {
        let app = handle.try_state::<Arc<App>>().map(|a| a.inner().clone());
        app.is_some_and(|a| a.venue_twaps() > 0 || !end_dead_man(a))
    };
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.is_some_and(|t| t.elapsed() < INSIST) || (running == 0 && !has_loose_ends()) {
        return true;
    }
    *asked = Some(Instant::now());
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
    // Nobody to ask: don't hold the app open.
    handle.emit("quit-requested", running).is_err()
}

/// Quitting can't wait for an answer any other way. False: it is still set.
fn end_dead_man(app: Arc<App>) -> bool {
    if !app.is_dead_man_set() {
        return true;
    }
    let (done, wait) = std::sync::mpsc::channel();
    tauri::async_runtime::spawn(async move {
        let _ = done.send(app.end_dead_man().await.is_none());
    });
    (wait.recv_timeout(crate::dead_man::CLEAR_WITHIN + Duration::from_secs(1))).unwrap_or(false)
}

/// The stock menu's Quit ends the process without any event: swap in our own item.
pub fn own_quit_item(handle: &AppHandle) -> tauri::Result<()> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let menu = Menu::default(handle)?;
    if let Some(app_menu) = menu.items()?.first().and_then(|m| m.as_submenu().cloned()) {
        let last = app_menu.items()?.len().saturating_sub(1);
        app_menu.remove_at(last)?;
        app_menu.append(&MenuItem::with_id(
            handle,
            QUIT_ID,
            "Quit Desk",
            true,
            Some("CmdOrCtrl+Q"),
        )?)?;
    }
    handle.set_menu(menu)?;
    Ok(())
}

/// Tauri has no hook for Dock > Quit, logout and shutdown, so its app delegate gets the method
/// macOS asks. Declining holds a logout up and macOS names Desk as the reason.
#[cfg(target_os = "macos")]
pub fn ask_on_terminate(handle: &AppHandle) {
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::OnceLock;

    static HANDLE: OnceLock<AppHandle> = OnceLock::new();
    /// NSTerminateCancel, NSTerminateNow
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    type Method = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> usize;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn class_addMethod(
            class: *mut c_void,
            name: *mut c_void,
            imp: Method,
            types: *const c_char,
        ) -> bool;
    }

    extern "C" fn should_terminate(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> usize {
        let is_ok = LEAVING.load(Ordering::Relaxed) || HANDLE.get().is_none_or(may_quit);
        if is_ok { NOW } else { CANCEL }
    }

    let _ = HANDLE.set(handle.clone());
    const DELEGATE: &CStr = c"TaoAppDelegateParent";
    // SAFETY: the names are C strings, and the method has the signature its type string states:
    // an NSUInteger from (self, _cmd, NSApplication).
    let is_added = unsafe {
        let class = objc_getClass(DELEGATE.as_ptr());
        !class.is_null()
            && class_addMethod(
                class,
                sel_registerName(c"applicationShouldTerminate:".as_ptr()),
                should_terminate,
                c"Q@:@".as_ptr(),
            )
    };
    if !is_added {
        tracing::warn!("Dock > Quit and logout won't ask before quitting");
    }
}
