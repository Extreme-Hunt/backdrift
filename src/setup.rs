//! What the installer needs, because it cannot replace or remove programs that are running.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use windows::Win32::{
    Foundation::*,
    System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    UI::WindowsAndMessaging::*,
};

use crate::{
    autostart,
    config::shared_name,
    request::{self, Request},
};

/// Held by the app and by the library window for as long as they run.
pub const APP_LOCK: &str = "Local\\Backdrift";
pub const LIBRARY_LOCK: &str = "Local\\BackdriftLibrary";
pub const LIBRARY_TITLE: &str = "Backdrift Library";

/// Closes the app and the library window, and waits until both are gone.
pub fn close() -> Result<()> {
    unsafe {
        if let Ok(window) = FindWindowW(None, &shared_name(LIBRARY_TITLE)) {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    if is_held(APP_LOCK) {
        request::send(&Request::Quit)?;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while is_held(APP_LOCK) || is_held(LIBRARY_LOCK) {
        if Instant::now() > deadline {
            bail!("Backdrift does not close");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Before the app is removed. "Start with Windows" may belong to another copy, which keeps it.
pub fn remove() -> Result<()> {
    if autostart::is_enabled() {
        autostart::set_enabled(false)?;
    }
    close()
}

fn is_held(lock: &str) -> bool {
    unsafe {
        let Ok(mutex) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &shared_name(lock)) else {
            return false;
        };
        let _ = CloseHandle(mutex);
        true
    }
}
