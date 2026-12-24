//! Finds the layer between the desktop icons and the static wallpaper, and watches what covers it.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::Diagnostics::ToolHelp::*,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, PCWSTR, w},
};

use crate::coverage::Rect;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    /// Stays the same when Windows renumbers its displays.
    pub id: String,
    pub number: u32,
    pub rect: Rect,
    pub work: Rect,
    pub refresh: u32,
}

impl Monitor {
    /// Same monitor, place and mode, so a running wallpaper still fits.
    pub fn is_same_screen(&self, other: &Self) -> bool {
        (&self.id, self.rect, self.refresh) == (&other.id, other.rect, other.refresh)
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
            let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
            let device = PCWSTR(info.szDevice.as_ptr());
            let known =
                unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool();
            // 0 and 1 both mean "hardware default".
            let refresh =
                if known && mode.dmDisplayFrequency > 1 { mode.dmDisplayFrequency } else { 60 };
            let name = text(&info.szDevice);
            out.push(Monitor {
                id: device_path(device).unwrap_or_else(|| name.clone()),
                number: display_number(&name),
                rect: info.monitorInfo.rcMonitor.into(),
                work: info.monitorInfo.rcWork.into(),
                refresh,
            });
        }
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut found as *mut _ as isize));
    }
    found.sort_by_key(|monitor| monitor.number);
    found
}

fn text(buffer: &[u16]) -> String {
    let length = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

/// The path of the monitor connected to a display such as `\\.\DISPLAY1`.
fn device_path(display: PCWSTR) -> Option<String> {
    let mut device =
        DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let found =
        unsafe { EnumDisplayDevicesW(display, 0, &mut device, EDD_GET_DEVICE_INTERFACE_NAME) };
    let path = text(&device.DeviceID);
    (found.as_bool() && !path.is_empty()).then_some(path)
}

/// 12 for `\\.\DISPLAY12`.
fn display_number(name: &str) -> u32 {
    let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
    digits.parse().unwrap_or(0)
}

enum Layer {
    /// Windows 11 24H2 and later: icons and wallpaper are both children of Progman.
    Raised { progman: HWND, icons: HWND },
    /// Earlier versions: a separate WorkerW window sits behind the icons.
    Worker(HWND),
}

fn find_layer() -> Result<Layer> {
    unsafe {
        let progman =
            FindWindowW(w!("Progman"), None).context("the Windows desktop is not running")?;
        // Undocumented, but what every wallpaper app relies on: asks Explorer to split off the layer.
        SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);

        if let Some(icons) = raised_icons(progman) {
            return Ok(Layer::Raised { progman, icons });
        }

        unsafe extern "system" fn find(window: HWND, out: LPARAM) -> BOOL {
            unsafe {
                if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None).is_ok()
                    && let Ok(worker) = FindWindowExW(None, Some(window), w!("WorkerW"), None)
                {
                    *(out.0 as *mut HWND) = worker;
                    return false.into();
                }
            }
            true.into()
        }
        let mut worker = HWND::default();
        let _ = EnumWindows(Some(find), LPARAM(&mut worker as *mut _ as isize));
        if worker.is_invalid() {
            bail!("could not find the layer behind the desktop icons");
        }
        Ok(Layer::Worker(worker))
    }
}

fn raised_icons(progman: HWND) -> Option<HWND> {
    unsafe {
        let raised =
            GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
        raised
            .then(|| FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok())
            .flatten()
    }
}

/// `attach` for programs that use another version of the `windows` crate.
pub fn attach_handle(window: isize, area: Rect) -> Result<()> {
    attach(HWND(window as _), area)
}

/// Moves `window` behind the desktop icons, covering `area` of the screen.
pub fn attach(window: HWND, area: Rect) -> Result<()> {
    let layer = find_layer()?;
    unsafe {
        SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
        let (parent, above) = match layer {
            Layer::Raised { progman, icons } => {
                // Progman has no surface of its own, so its children have to be layered.
                let style = GetWindowLongPtrW(window, GWL_EXSTYLE) | WS_EX_LAYERED.0 as isize;
                SetWindowLongPtrW(window, GWL_EXSTYLE, style);
                SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
                (progman, icons)
            }
            Layer::Worker(worker) => (worker, HWND_TOP),
        };
        SetParent(window, Some(parent)).context("could not attach to the desktop")?;
        let mut origin = [POINT { x: area.left, y: area.top }];
        MapWindowPoints(None, Some(parent), &mut origin);
        SetWindowPos(
            window,
            Some(above),
            origin[0].x,
            origin[0].y,
            area.width(),
            area.height(),
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    }
    Ok(())
}

/// Explorer can put its static wallpaper back on top, for example when the user changes it.
pub fn keep_above_static_wallpaper(window: HWND) {
    unsafe {
        let Ok(progman) = FindWindowW(w!("Progman"), None) else { return };
        let Some(icons) = raised_icons(progman) else { return };
        let mut next = GetWindow(icons, GW_HWNDNEXT);
        while let Ok(sibling) = next {
            if sibling == window {
                return;
            }
            if class_name(sibling) == "WorkerW" {
                // Asynchronous: the window belongs to a player thread, which may be busy.
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                let _ = SetWindowPos(window, Some(icons), 0, 0, 0, 0, flags);
                return;
            }
            next = GetWindow(sibling, GW_HWNDNEXT);
        }
    }
}

/// Makes Explorer repaint the normal wallpaper (older layouts keep our last frame otherwise).
pub fn restore_static_wallpaper() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE);
    }
}

/// Whether this is a window in which Explorer shows its own picture.
pub fn is_static_wallpaper(window: HWND) -> bool {
    class_name(window) == "WorkerW"
        && unsafe { GetParent(window) }.is_ok_and(|parent| class_name(parent) == "Progman")
}

/// Under everything else on the desktop.
pub fn move_to_back(window: HWND) {
    // Asynchronous: Explorer may be busy.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    unsafe {
        let _ = SetWindowPos(window, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
    }
}

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

/// Screen rectangles of open windows that hide what is behind them.
pub fn covering_windows() -> Vec<Rect> {
    unsafe extern "system" fn add(window: HWND, out: LPARAM) -> BOOL {
        if let Some(rect) = unsafe { covering_rect(window) } {
            unsafe { &mut *(out.0 as *mut Vec<Rect>) }.push(rect);
        }
        true.into()
    }
    let mut found: Vec<Rect> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

unsafe fn covering_rect(window: HWND) -> Option<Rect> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        // Layered and click-through windows are usually see-through overlays.
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        if style & (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 != 0 {
            return None;
        }
        // Cloaked: on another virtual desktop, or a suspended store app.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 || matches!(class_name(window).as_str(), "Progman" | "WorkerW") {
            return None;
        }
        // Excludes the invisible resize border that GetWindowRect includes.
        let mut rect = RECT::default();
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as _,
            size_of::<RECT>() as u32,
        )
        .ok()?;
        Some(rect.into())
    }
}

/// Whether a program with one of these file names runs.
pub fn is_running(names: &[String]) -> bool {
    if names.is_empty() {
        return false;
    }
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut entry =
            PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        let mut found = false;
        while more && !found {
            let program = text(&entry.szExeFile).to_lowercase();
            found = names.iter().any(|name| name.to_lowercase() == program);
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_numbers_sort_as_numbers() {
        assert_eq!(display_number(r"\\.\DISPLAY2"), 2);
        assert_eq!(display_number(r"\\.\DISPLAY10"), 10);
        assert_eq!(display_number("odd"), 0);
    }
}
