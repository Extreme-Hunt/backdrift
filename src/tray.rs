//! The tray icon, its menu, and the hidden window that receives system messages.

use std::cell::{Cell, RefCell};

use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::*, Power::*, RemoteDesktop::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCSTR, PCWSTR, w},
};

use crate::{
    app::App,
    config::{Config, shared_name},
    log,
    request::{self, CLASS, Request},
    watch::{self, Watcher},
};

/// A player has news.
pub const WM_PLAYER: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
/// The regular check. Windows events cover nearly everything, so it is slow unless a wallpaper
/// is starting or waiting for another attempt.
const TIMER: usize = 1;
/// Something changed just now.
const SOON: usize = 2;
const SLOW: u32 = 5000;
const FAST: u32 = 500;
const ICON: u32 = 1;
/// The icon was chosen with the keyboard. Missing from the `windows` crate.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const GUID_CONSOLE_DISPLAY_STATE: windows::core::GUID =
    windows::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

thread_local! {
    // Menus and dialogs run their own message loops, so never keep this borrowed while one is open.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    // Kept outside the app so that a change is never missed while the app is borrowed.
    static LOCKED: Cell<bool> = const { Cell::new(false) };
    static DISCONNECTED: Cell<bool> = const { Cell::new(false) };
    static DISPLAY_OFF: Cell<bool> = const { Cell::new(false) };
    static PACE: Cell<u32> = const { Cell::new(0) };
    static TOOLTIP: RefCell<String> = const { RefCell::new(String::new()) };
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

fn with_app<T>(action: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(action))
}

fn is_away() -> bool {
    LOCKED.get() || DISCONNECTED.get() || DISPLAY_OFF.get()
}

/// Brings playback, tooltip and notifications up to date.
fn refresh(window: HWND) {
    let notices = with_app(|app| {
        app.update(is_away());
        app.take_notices()
    });
    for notice in notices.unwrap_or_default() {
        notify(window, &notice);
    }
    update_tooltip(window);
    let pace = if with_app(|app| app.is_busy()).unwrap_or(true) { FAST } else { SLOW };
    if PACE.replace(pace) != pace {
        unsafe { SetTimer(Some(window), TIMER, pace, None) };
    }
}

/// Shows the tray icon and runs until the user quits.
pub fn run(config: Config, notice: Option<String>, request: Request) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        follow_system_theme();
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let name = shared_name(CLASS);
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &name,
            w!("Backdrift"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let app = App::new(config, window);
        APP.with(|slot| *slot.borrow_mut() = Some(app));
        add_icon(window);

        let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(
            HANDLE(window.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        let _watcher = Watcher::new(window, SOON);
        if let Some(notice) = notice {
            notify(window, &notice);
        }
        report(window, execute(window, request));
        refresh(window);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

fn execute(window: HWND, request: Request) -> Result<()> {
    match request {
        Request::Quit => unsafe { Ok(DestroyWindow(window)?) },
        Request::OpenLibrary => open_library(),
        // Fails if the app is in the middle of something else.
        other => with_app(|app| app.apply(other))
            .unwrap_or_else(|| bail!("Backdrift is busy, please try again")),
    }
}

/// A separate program, so that none of it stays in memory after closing the window.
fn open_library() -> Result<()> {
    let program = std::env::current_exe()?.with_file_name("backdrift-library.exe");
    std::process::Command::new(&program)
        .spawn()
        .with_context(|| format!("{} could not be opened", program.display()))?;
    Ok(())
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER if wparam.0 == SOON => {
            unsafe {
                let _ = KillTimer(Some(window), SOON);
            }
            refresh(window);
        }
        WM_TIMER | WM_PLAYER => refresh(window),
        // Monitors, the static wallpaper or the taskbar changed.
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => watch::soon(),
        WM_TRAY => match (lparam.0 & 0xFFFF) as u32 {
            NIN_SELECT | NIN_KEYSELECT => report(window, open_library()),
            WM_CONTEXTMENU => {
                let x = (wparam.0 & 0xFFFF) as i16 as i32;
                let y = (wparam.0 >> 16 & 0xFFFF) as i16 as i32;
                report(window, show_menu(window, x, y));
                refresh(window);
            }
            _ => {}
        },
        WM_COPYDATA => {
            let Some(request) = (unsafe { request::receive(lparam) }) else { return LRESULT(0) };
            let result = execute(window, request);
            let success = result.is_ok();
            report(window, result);
            refresh(window);
            return LRESULT(success as isize);
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK => LOCKED.set(true),
                WTS_SESSION_UNLOCK => LOCKED.set(false),
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => DISCONNECTED.set(true),
                WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => DISCONNECTED.set(false),
                _ => {}
            }
            refresh(window);
        }
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMPOWERSTATUSCHANGE => {
            watch::soon();
            return LRESULT(1);
        }
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let setting = unsafe { (lparam.0 as *const POWERBROADCAST_SETTING).as_ref() };
            if let Some(setting) = setting
                && setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE
            {
                DISPLAY_OFF.set(setting.Data[0] == 0);
                refresh(window);
            }
            return LRESULT(1);
        }
        // Windows shuts down or the user signs out: the process ends without further messages.
        WM_ENDSESSION if wparam.0 != 0 => unsafe {
            let _ = DestroyWindow(window);
        },
        WM_DESTROY => {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
            }
            // Taken out, so that nothing starts the players again.
            let app = APP.with(|app| app.try_borrow_mut().ok()?.take());
            if let Some(mut app) = app {
                app.shut_down();
            }
            unsafe { PostQuitMessage(0) };
        }
        _ if message == TASKBAR_CREATED.with(|id| *id) => {
            // Explorer restarted and took our windows with it.
            add_icon(window);
            with_app(App::restart);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON,
        ..Default::default()
    }
}

fn copy_text(text: &str, target: &mut [u16]) {
    let limit = target.len() - 1;
    let mut length = 0;
    for character in text.chars() {
        if length + character.len_utf16() > limit {
            break;
        }
        length += character.encode_utf16(&mut target[length..]).len();
    }
    target[length] = 0;
}

fn add_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = WM_TRAY;
    copy_text("Backdrift", &mut data.szTip);
    TOOLTIP.with_borrow_mut(String::clear);
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        data.hIcon = load_small_icon(instance.into(), PCWSTR(1 as _)).unwrap_or_default();
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        let _ = DestroyIcon(data.hIcon);
    }
}

unsafe fn load_small_icon(instance: HINSTANCE, name: PCWSTR) -> windows::core::Result<HICON> {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON);
        let icon = LoadImageW(Some(instance), name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR)?;
        Ok(HICON(icon.0))
    }
}

fn update_tooltip(window: HWND) {
    let Some(status) = with_app(|app| app.status()) else { return };
    if TOOLTIP.with_borrow(|shown| *shown == status) {
        return;
    }
    let mut data = icon_data(window);
    data.uFlags = NIF_TIP | NIF_SHOWTIP;
    copy_text(&status, &mut data.szTip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
    TOOLTIP.set(status);
}

fn notify(window: HWND, text: &str) {
    let mut data = icon_data(window);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_WARNING;
    copy_text("Backdrift", &mut data.szInfoTitle);
    copy_text(text, &mut data.szInfo);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

fn report(window: HWND, result: Result<()>) {
    if let Err(error) = result {
        let text = format!("{error:#}");
        log::write(&text);
        notify(window, &text);
    }
}

/// Lets the menu follow the dark or light theme. There is no public function for this.
fn follow_system_theme() {
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        if let Some(function) = GetProcAddress(library, PCSTR(135 as _)) {
            let set_preferred_app_mode: extern "system" fn(i32) -> i32 =
                std::mem::transmute(function);
            set_preferred_app_mode(1); // 1: allow dark
        }
    }
}

/// Only what is needed often. Everything else is in the library window.
fn show_menu(window: HWND, x: i32, y: i32) -> Result<()> {
    let state = with_app(|app| (app.config.paused, app.config.sound, app.has_playlist()));
    let Some((paused, sound, has_playlist)) = state else { return Ok(()) };
    let mut items = vec![
        ("&Open Backdrift", false, Request::OpenLibrary),
        ("&Pause", paused, Request::Pause(!paused)),
        ("&Sound", sound, Request::Sound(!sound)),
        ("&Quit", false, Request::Quit),
    ];
    if has_playlist {
        items.insert(1, ("&Next wallpaper", false, Request::Next));
    }
    let picked = unsafe {
        let menu = CreatePopupMenu()?;
        for (index, (text, checked, request)) in items.iter().enumerate() {
            if *request == Request::Quit {
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            }
            let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            AppendMenuW(menu, flags, index + 1, &HSTRING::from(*text))?;
        }
        SetMenuDefaultItem(menu, 0, 1)?;
        // Without this the menu would stay open when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let picked = TrackPopupMenu(menu, flags, x, y, None, window, None).0;
        let _ = DestroyMenu(menu);
        picked as usize
    };
    match picked.checked_sub(1) {
        Some(index) => execute(window, items.swap_remove(index).2),
        None => Ok(()),
    }
}
