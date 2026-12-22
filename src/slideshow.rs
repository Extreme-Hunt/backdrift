//! Keeps the slideshow of Windows from changing pictures behind our wallpaper: Explorer puts every
//! new picture on top for a moment. The slideshow itself stays as it is, only its interval becomes
//! very long. The interval of the user is kept in a file, in case the app stops unexpectedly.

use std::{fs, path::Path};

use anyhow::Result;
use windows::Win32::{System::Com::*, UI::Shell::*};

use crate::{config, log};

/// In milliseconds, almost 25 days. Windows accepts no more than this, and does not offer it to
/// people, so it can only come from us.
const HELD: u32 = i32::MAX as u32;
/// What Windows starts with.
const USUAL: u32 = 30 * 60 * 1000;

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    /// Remember this interval, and stop the slideshow.
    Hold(u32),
    /// Go on with this interval.
    Release(u32),
}

fn step(hold: bool, is_slideshow: bool, interval: u32, saved: Option<u32>) -> Step {
    match (hold, interval == HELD) {
        // Also when the user chose another interval meanwhile.
        (true, false) if is_slideshow => Step::Hold(interval),
        (false, true) => Step::Release(saved.unwrap_or(USUAL)),
        _ => Step::Nothing,
    }
}

/// Stops the slideshow of Windows, or lets it go on. Can take a while when Explorer is busy.
pub fn hold(hold: bool) -> Result<()> {
    // There is only one slideshow, and it belongs to the app that the user runs.
    if std::env::var_os("BACKDRIFT_DIR").is_some() {
        return Ok(());
    }
    let file = config::data_dir().join("slideshow.json");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let (mut options, mut interval) = (DESKTOP_SLIDESHOW_OPTIONS(0), 0);
        desktop.GetSlideshowOptions(&mut options, &mut interval)?;
        let is_slideshow = desktop.GetStatus()?.0 & DSS_SLIDESHOW.0 != 0;
        match step(hold, is_slideshow, interval, load(&file)) {
            Step::Nothing => {}
            Step::Hold(interval) => {
                config::write_safely(&file, &serde_json::to_vec(&interval)?)?;
                desktop.SetSlideshowOptions(options, HELD)?;
                log::write("the slideshow of Windows waits");
            }
            Step::Release(interval) => {
                desktop.SetSlideshowOptions(options, interval)?;
                let _ = fs::remove_file(&file);
                log::write("the slideshow of Windows goes on");
            }
        }
    }
    Ok(())
}

fn load(file: &Path) -> Option<u32> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interval_of_the_user_comes_back() {
        assert_eq!(step(true, true, 60_000, None), Step::Hold(60_000));
        assert_eq!(step(true, true, HELD, Some(60_000)), Step::Nothing);
        assert_eq!(step(false, true, HELD, Some(60_000)), Step::Release(60_000));
        // Also when the user switched to a single picture meanwhile.
        assert_eq!(step(false, false, HELD, Some(60_000)), Step::Release(60_000));
        assert_eq!(step(false, true, HELD, None), Step::Release(USUAL));
    }

    #[test]
    fn choices_of_the_user_are_respected() {
        assert_eq!(step(true, true, 600_000, Some(60_000)), Step::Hold(600_000));
        assert_eq!(step(false, true, 600_000, Some(60_000)), Step::Nothing);
        assert_eq!(step(true, false, 60_000, None), Step::Nothing);
    }
}
