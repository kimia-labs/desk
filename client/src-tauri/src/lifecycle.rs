//! macOS: run `on_lock` when the Mac sleeps, the screens sleep, the user session is switched
//! away, or the screen is locked. Observers live for the whole process.

use std::ptr::NonNull;
use std::sync::Arc;

use block2::RcBlock;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceScreensDidSleepNotification,
    NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSString,
};

pub fn on_lock(f: impl Fn(&'static str) + Send + Sync + 'static) {
    let f = Arc::new(f);
    let observe = |center: &NSNotificationCenter, name: &NSString, label: &'static str| {
        let f = f.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| f(label));
        // SAFETY: no object filter; queue None = block runs on the posting thread, and the
        // closure is Send + Sync.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        std::mem::forget(token); // never removed
    };
    let ws = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: AppKit's exported notification name constants.
    unsafe {
        observe(&ws, NSWorkspaceWillSleepNotification, "system sleep");
        observe(&ws, NSWorkspaceScreensDidSleepNotification, "screens sleep");
        observe(
            &ws,
            NSWorkspaceSessionDidResignActiveNotification,
            "session resigned",
        );
    }
    observe(
        &NSDistributedNotificationCenter::defaultCenter(),
        &NSString::from_str("com.apple.screenIsLocked"),
        "screen locked",
    );
}
