#![windows_subsystem = "windows"]

use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use backdrift::{
    app, config, desktop, host, log, market,
    request::{self, Request},
    setup, tray,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            Console::*,
            Threading::CreateMutexW,
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, w},
};

const HELP: &str = "Backdrift: live wallpapers for Windows

  backdrift                              start and open the library
  backdrift start                        start in the background
  backdrift <file>                       show a video, image, shader or playlist on every monitor
  backdrift set <file> [--monitor <n>]   same, or on one monitor
  backdrift next                         skip to the next wallpaper of a playlist
  backdrift sound on | off
  backdrift pause | resume | quit        control the running app
  backdrift pack <folder>                make a marketplace of the wallpapers in a folder";

fn main() -> ExitCode {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [command, folder] = &arguments[..]
        && command == "pack"
    {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let result = market::pack(Path::new(folder));
        print(&result.as_ref().map_or_else(|e| format!("{e:#}"), String::clone), result.is_err());
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if let [flag] = &arguments[..]
        && flag == host::FLAG
    {
        return if host::play().is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if let [flag] = &arguments[..]
        && flag == "--version"
    {
        print(concat!("Backdrift ", env!("CARGO_PKG_VERSION")), false);
        return ExitCode::SUCCESS;
    }
    // Only for the installer, so the help does not mention it.
    if let [command, step] = &arguments[..]
        && command == "setup"
    {
        let result = match step.to_str() {
            Some("close") => setup::close(),
            Some("remove") => setup::remove(),
            _ => Err(anyhow::anyhow!("{HELP}")),
        };
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                print(&format!("{error:#}"), true);
                ExitCode::FAILURE
            }
        };
    }
    let request = match parse(arguments) {
        Ok(Some(request)) => request,
        Ok(None) => {
            print(HELP, false);
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            print(&format!("{error:#}"), true);
            return ExitCode::from(2);
        }
    };
    // Held until the process ends.
    let (_mutex, running) = unsafe {
        let mutex = CreateMutexW(None, false, &config::shared_name(setup::APP_LOCK));
        (mutex, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    let starts = matches!(request, Request::Start | Request::OpenLibrary | Request::Show { .. });
    let result = if running {
        request::send(&request)
    } else if starts {
        start(request)
    } else {
        Err(anyhow::anyhow!("Backdrift is not running"))
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            print(&format!("{error:#}"), true);
            ExitCode::FAILURE
        }
    }
}

/// Attaches to the console only now: staying attached would let Ctrl+C there close the app.
fn print(text: &str, is_error: bool) {
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    if is_error { eprintln!("{text}") } else { println!("{text}") }
}

fn start(request: Request) -> Result<()> {
    log::open(&config::data_dir().join("backdrift.log"));
    log::write(&format!("started version {}", env!("CARGO_PKG_VERSION")));
    let result =
        config::Config::load().and_then(|(config, notice)| tray::run(config, notice, request));
    if let Err(error) = &result {
        log::write(&format!("could not start: {error:#}"));
        let text = HSTRING::from(format!("{error:#}"));
        unsafe { MessageBoxW(None, &text, w!("Backdrift"), MB_ICONERROR) };
    }
    result
}

/// `None` asks for help. Paths become absolute, because the running app has another folder.
fn parse(arguments: Vec<OsString>) -> Result<Option<Request>> {
    let words: Vec<&OsStr> = arguments.iter().map(OsString::as_os_str).collect();
    let text: Vec<&str> = words.iter().map(|word| word.to_str().unwrap_or_default()).collect();
    let (file, number) = match text[..] {
        [] => return Ok(Some(Request::OpenLibrary)),
        ["help" | "--help" | "-h" | "/?"] => return Ok(None),
        ["start"] => return Ok(Some(Request::Start)),
        ["pause"] => return Ok(Some(Request::Pause(true))),
        ["resume"] => return Ok(Some(Request::Pause(false))),
        ["next"] => return Ok(Some(Request::Next)),
        ["quit"] => return Ok(Some(Request::Quit)),
        ["sound", "on"] => return Ok(Some(Request::Sound(true))),
        ["sound", "off"] => return Ok(Some(Request::Sound(false))),
        ["set", _] => (words[1], None),
        ["set", _, "--monitor", number] => (words[1], Some(number)),
        [_] if Path::new(words[0]).is_file() => (words[0], None),
        _ => bail!("{HELP}"),
    };
    let monitor = match number {
        Some(number) => {
            let monitors = desktop::monitors();
            let known: Vec<_> = monitors.iter().map(|m| m.number.to_string()).collect();
            let index = known.iter().position(|known| known == number).with_context(|| {
                format!("there is no monitor {number}, only {}", known.join(", "))
            })?;
            Some(monitors[index].id.clone())
        }
        None => None,
    };
    let path = std::path::absolute(file)?;
    app::check(&path)?;
    Ok(Some(Request::Show { monitor, path: Some(path) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Option<Request>> {
        super::parse(arguments.iter().map(OsString::from).collect())
    }

    #[test]
    fn commands_are_accepted() {
        assert_eq!(parse(&[]).unwrap(), Some(Request::OpenLibrary));
        assert_eq!(parse(&["pause"]).unwrap(), Some(Request::Pause(true)));
        assert_eq!(parse(&["sound", "off"]).unwrap(), Some(Request::Sound(false)));
        assert_eq!(parse(&["--help"]).unwrap(), None);
    }

    #[test]
    fn files_become_absolute() {
        let set = parse(&["set", "assets/wallpapers/Silk.glsl"]).unwrap();
        let Some(Request::Show { monitor: None, path: Some(path) }) = &set else { panic!() };
        assert!(path.is_absolute());
        assert_eq!(parse(&["assets/wallpapers/Silk.glsl"]).unwrap(), set);
    }

    #[test]
    fn mistakes_are_explained() {
        let error = |arguments: &[&str]| parse(arguments).unwrap_err().to_string();
        assert!(error(&["set", "gone.mp4"]).contains("does not exist"));
        assert!(error(&["set", "Cargo.toml"]).contains("not a supported"));
        assert!(error(&["set", "x.mp4", "--monitor", "99"]).contains("no monitor 99"));
        assert!(error(&["bogus"]).contains("pause | resume | quit"));
    }
}
