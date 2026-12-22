//! Reports when windows move, open or close, so that nobody has to keep checking.

use std::cell::{Cell, RefCell};

use crate::desktop;
use windows::Win32::{
    Foundation::HWND,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

/// Many changes come in bursts, such as while dragging, and are handled together after this time.
const DELAY: u32 = 100;

thread_local! {
    static TARGET: Cell<(HWND, usize)> = const { Cell::new((HWND(std::ptr::null_mut()), 0)) };
    /// One of our wallpapers is on the desktop.
    static COVERED: Cell<bool> = const { Cell::new(false) };
    /// Movements are only followed for the window in use. Following all of them would wake this
    /// app up for every little change in every program.
    static MOVES: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn new(first: u32, last: u32, thread: u32) -> Self {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        Self(unsafe { SetWinEventHook(first, last, None, Some(changed), 0, thread, flags) })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

pub struct Watcher(#[allow(dead_code)] [Hook; 4]);

impl Watcher {
    /// Starts `timer` on `window` after changes. The timer has to be stopped when it fires.
    pub fn new(window: HWND, timer: usize) -> Self {
        TARGET.set((window, timer));
        follow(unsafe { GetForegroundWindow() });
        Self([
            Hook::new(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
            Hook::new(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MINIMIZEEND, 0),
            Hook::new(EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE, 0),
            Hook::new(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, 0),
        ])
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        MOVES.take();
    }
}

/// Tells whether one of our wallpapers is on the desktop.
pub fn set_covered(covered: bool) {
    COVERED.set(covered);
}

fn follow(window: HWND) {
    let thread = unsafe { GetWindowThreadProcessId(window, None) };
    if thread != 0 {
        let change = EVENT_OBJECT_LOCATIONCHANGE;
        MOVES.replace(Some(Hook::new(change, change, thread)));
    }
}

unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        follow(window);
    }
    // The slideshow of Windows puts its next picture on top of ours. Without one of ours, that
    // picture has to stay there, because it fades in.
    if event == EVENT_OBJECT_SHOW && COVERED.get() && desktop::is_static_wallpaper(window) {
        desktop::move_to_back(window);
        return;
    }
    // Buttons, menus and the pointer send the same events as real windows.
    let is_window = object == OBJID_WINDOW.0 && child == 0;
    if is_window && unsafe { GetAncestor(window, GA_ROOT) } == window {
        soon();
    }
}

/// Starts the timer, unless it is running already.
pub fn soon() {
    thread_local!(static WAITING: Cell<u64> = const { Cell::new(0) });
    let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    if now >= WAITING.get() {
        WAITING.set(now + DELAY as u64);
        let (window, timer) = TARGET.get();
        unsafe { SetTimer(Some(window), timer, DELAY, None) };
    }
}
