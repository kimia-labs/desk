//! An exported secret key goes to the macOS clipboard from here, so the page never gets it.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

use desk_model::{Error, Result};
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardTypeString};
use objc2_foundation::{NSString, ns_string};

/// SecretDialog tells the user one minute.
pub const CLEAR_AFTER: Duration = Duration::from_secs(60);
/// The clipboard's change count at our last copy.
static COPIED: AtomicIsize = AtomicIsize::new(-1);

/// Tests must not touch the clipboard of the person running them.
pub fn board() -> objc2::rc::Retained<NSPasteboard> {
    if cfg!(test) {
        let name = format!("kimia-desk-test-{}", std::process::id());
        return NSPasteboard::pasteboardWithName(&NSString::from_str(&name));
    }
    NSPasteboard::generalPasteboard()
}

/// Returns the change count to clear it with.
pub fn copy_secret(secret: &str) -> Result<isize> {
    let board = board();
    // Not sent to the user's other devices over Universal Clipboard.
    let count =
        board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    COPIED.store(count, Ordering::Relaxed);
    // nspasteboard.org: clipboard managers don't keep these. Set first, so none sees it unmarked.
    let empty = ns_string!("");
    board.setString_forType(empty, ns_string!("org.nspasteboard.ConcealedType"));
    board.setString_forType(empty, ns_string!("org.nspasteboard.TransientType"));
    // SAFETY: AppKit's exported type constant.
    let text = unsafe { NSPasteboardTypeString };
    if board.setString_forType(&NSString::from_str(secret), text) {
        Ok(count)
    } else {
        Err(Error::Other(
            "couldn't copy the key: export it again".into(),
        ))
    }
}

/// Empties the clipboard unless something else was copied since `count`.
pub fn clear(count: isize) {
    let board = board();
    if board.changeCount() == count {
        board.clearContents();
    }
}

/// Quitting ends the timer that would have cleared it.
pub fn clear_on_exit() {
    clear(COPIED.load(Ordering::Relaxed));
}
