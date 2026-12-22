//! Waiting for events and for exact moments, without polling.

use std::time::Duration;

use anyhow::Result;
use windows::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

/// Wakes up a waiting thread from any other thread.
pub struct Wake(pub HANDLE);
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

impl Wake {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateEventW(None, false, false, None)? }))
    }

    pub fn signal(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct Timer(pub HANDLE);

impl Timer {
    /// Normal waits are only accurate to about 16 ms, which makes videos stutter.
    pub fn new() -> Result<Self> {
        let flags = CREATE_WAITABLE_TIMER_HIGH_RESOLUTION;
        Ok(Self(unsafe { CreateWaitableTimerExW(None, None, flags, TIMER_ALL_ACCESS.0)? }))
    }

    pub fn set(&self, delay: Duration) -> Result<()> {
        // Negative means relative, in units of 100 ns.
        let due = -((delay.as_nanos() / 100).max(1) as i64);
        unsafe { SetWaitableTimer(self.0, &due, 0, None, None, false)? };
        Ok(())
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Waits for a handle and returns its index, handling window messages meanwhile.
/// `None` means the time ran out.
pub fn wait(handles: &[HANDLE], milliseconds: u32) -> Option<usize> {
    unsafe {
        let result = MsgWaitForMultipleObjectsEx(
            Some(handles),
            milliseconds,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
        (result != WAIT_TIMEOUT).then(|| (result.0 - WAIT_OBJECT_0.0) as usize)
    }
}
