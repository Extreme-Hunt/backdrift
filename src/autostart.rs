//! "Start with Windows", through the current user's Run key.

use anyhow::{Result, ensure};
use windows::{
    Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*},
    core::{HSTRING, PCWSTR, w},
};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("Backdrift");

fn command() -> Result<HSTRING> {
    let program = std::env::current_exe()?.with_file_name("backdrift.exe");
    Ok(HSTRING::from(format!("\"{}\" start", program.display())))
}

/// False as well if the entry starts a copy of the app in another place.
pub fn is_enabled() -> bool {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as _),
            Some(&mut size),
        )
    };
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    result.is_ok() && command().is_ok_and(|command| command[..] == buffer[..length])
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    // Windows would start the test copy instead of the app of the user.
    ensure!(std::env::var_os("BACKDRIFT_DIR").is_none(), "a test copy cannot start with Windows");
    unsafe {
        if enabled {
            let command = command()?;
            let bytes = (command.len() + 1) * 2;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                REG_SZ.0,
                Some(command.as_ptr() as _),
                bytes as u32,
            )
            .ok()?;
        } else {
            let result = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME);
            if result != ERROR_FILE_NOT_FOUND {
                result.ok()?;
            }
        }
    }
    Ok(())
}
