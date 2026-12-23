//! Keeps the Mac from sleeping on its own while algos or live strategies run. The display may still sleep, and
//! closing the lid still sleeps the Mac: no app can hold that off with an assertion.

use std::sync::{Mutex, PoisonError};

use objc2_foundation::{NSString, ns_string};

/// kIOPMAssertionLevelOn
const LEVEL_ON: u32 = 255;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    // NSString is toll-free bridged to the CFStringRef these take.
    fn IOPMAssertionCreateWithName(
        kind: &NSString,
        level: u32,
        name: &NSString,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// The assertion while held. macOS drops it itself when the process ends.
#[derive(Default)]
pub struct Awake(Mutex<Option<u32>>);

impl Awake {
    pub fn set(&self, on: bool) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match (*held, on) {
            (None, true) => {
                let mut id = 0;
                // SAFETY: both strings outlive the call and `id` is writable.
                let code = unsafe {
                    IOPMAssertionCreateWithName(
                        ns_string!("PreventUserIdleSystemSleep"),
                        LEVEL_ON,
                        ns_string!("Desk algos or strategies are running"),
                        &mut id,
                    )
                };
                if code == 0 {
                    *held = Some(id);
                } else {
                    tracing::warn!(code, "can't keep the Mac awake; retried on the next change");
                }
            }
            (Some(id), false) => {
                // SAFETY: `id` came from a successful create and is released once.
                unsafe { IOPMAssertionRelease(id) };
                *held = None;
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.set(false);
    }
}
