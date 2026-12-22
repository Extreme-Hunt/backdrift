//! What the command line, the library window and the tray menu can ask of the running app.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*,
};

use crate::config::{Look, shared_name};

/// Class of the hidden window that receives requests.
pub const CLASS: &str = "BackdriftTray";
/// Marks `WM_COPYDATA` messages that contain a request.
pub const MARK: usize = 0x4261_636B;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Nothing, except that the app has to be running.
    Start,
    OpenLibrary,
    Quit,
    Pause(bool),
    /// Skips to the next wallpaper of playlists.
    Next,
    /// A wallpaper or playlist, on one monitor or on all of them.
    Show {
        monitor: Option<String>,
        path: Option<PathBuf>,
    },
    /// What monitors show that have no wallpaper of their own.
    Default(Option<PathBuf>),
    Look {
        path: PathBuf,
        look: Look,
    },
    Sound(bool),
    PauseWhenCovered(bool),
    PauseOnBattery(bool),
    HoldSlideshow(bool),
    /// Program file names, such as `game.exe`.
    PauseFor(Vec<String>),
    ShaderQuality {
        fps: u32,
        divisor: u32,
    },
    Autostart(bool),
}

/// Hands a request to the running app. Problems also appear there as a notification.
pub fn send(request: &Request) -> Result<()> {
    let text = serde_json::to_vec(request)?;
    let data =
        COPYDATASTRUCT { dwData: MARK, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
    // The app may still be starting.
    let deadline = Instant::now() + Duration::from_secs(3);
    let window = loop {
        match unsafe { FindWindowW(&shared_name(CLASS), None) } {
            Ok(window) => break window,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => bail!("Backdrift is running but does not respond"),
        }
    };
    let mut accepted = 0;
    let sent = unsafe {
        // Lets the app put a window in front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let data = LPARAM(&data as *const _ as isize);
        let flags = SMTO_ABORTIFHUNG;
        SendMessageTimeoutW(window, WM_COPYDATA, WPARAM(0), data, flags, 5000, Some(&mut accepted))
    };
    if sent.0 == 0 {
        bail!("Backdrift is running but does not respond");
    }
    if accepted == 0 {
        bail!("the command failed; Backdrift shows the reason in a notification");
    }
    Ok(())
}

/// Reads the request out of a `WM_COPYDATA` message.
///
/// # Safety
/// `lparam` has to come from such a message.
pub unsafe fn receive(lparam: LPARAM) -> Option<Request> {
    unsafe {
        let data = (lparam.0 as *const COPYDATASTRUCT).as_ref()?;
        if data.dwData != MARK || data.lpData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
        serde_json::from_slice(bytes).ok()
    }
}
