//! The optional part of Backdrift that shows web pages, with the WebView2 of Windows.
//! Backdrift starts it for each web wallpaper:
//!
//!   backdrift-web <page> <left> <top> <width> <height> <data folder> [<picture>]
//!
//! It writes `ready <window>` or `error <text>` lines, and reads `play`, `pause`,
//! `sound` and `silence` lines. It ends when its input does, so it never outlives the app.
//! With a picture, it only saves what the page looks like.

#![windows_subsystem = "windows"]

use std::{
    cell::{Cell, RefCell},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::channel,
};

use anyhow::{Context, Result, anyhow};
use backdrift::{coverage::Rect, desktop, net, picture};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, STREAM_SEEK_END, STREAM_SEEK_SET},
            LibraryLoader::GetModuleHandleW,
            Threading::GetCurrentThreadId,
        },
        UI::{HiDpi::*, Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w},
};

/// Tells the message loop which line was read: the index in `COMMANDS`.
const COMMAND: u32 = WM_APP;
const COMMANDS: [&str; 4] = ["play", "pause", "sound", "silence"];
/// Gives a page time to draw something before its picture is taken.
const PICTURE_DELAY: u32 = 2000;
/// How long the browser may take to close, in milliseconds.
const CLOSE_LIMIT: u32 = 1500;

struct Options {
    page: PathBuf,
    /// Where the wallpaper goes on the screen.
    area: Rect,
    data: PathBuf,
    picture: Option<PathBuf>,
}

fn main() {
    if let Err(error) = parse().and_then(|options| run(&options)) {
        say(&format!("error {error:#}").replace(['\r', '\n'], " "));
        std::process::exit(1);
    }
}

fn say(line: &str) {
    let mut output = std::io::stdout();
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
}

fn parse() -> Result<Options> {
    let mut arguments = std::env::args_os().skip(1);
    let mut next = || arguments.next().context("Backdrift starts this program by itself");
    let page = PathBuf::from(next()?);
    let mut length = || -> Result<i32> { Ok(next()?.to_string_lossy().parse()?) };
    let (left, top, width, height) = (length()?, length()?, length()?, length()?);
    let area = Rect { left, top, right: left + width, bottom: top + height };
    let data = PathBuf::from(next()?);
    Ok(Options { page, area, data, picture: arguments.next().map(PathBuf::from) })
}

/// The page's folder appears as this site. `.example` never exists on the internet. Every page has
/// its own, so that pages cannot read what others saved.
fn site(page: &Path) -> Result<String> {
    let mut sum = net::Checksum::new()?;
    sum.add(page.to_string_lossy().to_lowercase().as_bytes())?;
    Ok(format!("page-{}.example", &sum.finish()?[..20]))
}

fn run(options: &Options) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let window = create_window(options)?;
        let thread = GetCurrentThreadId();
        if options.picture.is_none() {
            desktop::attach_handle(window.0 as isize, options.area)?;
            std::thread::spawn(move || read_commands(thread));
        }
        let page = Page::open(window, options)?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.hwnd.is_invalid() && message.message == COMMAND {
                if let Some(command) = COMMANDS.get(message.wParam.0) {
                    page.command(command)?;
                }
            } else {
                DispatchMessageW(&message);
            }
        }
        let _ = ShowWindow(window, SW_HIDE);
        page.close()?;
        Ok(())
    }
}

/// The end of the input also ends the program.
fn read_commands(thread: u32) {
    let post = |message, index| unsafe {
        let _ = PostThreadMessageW(thread, message, WPARAM(index), LPARAM(0));
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(index) = COMMANDS.iter().position(|command| *command == line.trim()) {
            post(COMMAND, index);
        }
    }
    post(WM_QUIT, 0);
}

unsafe fn create_window(options: &Options) -> Result<HWND> {
    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            match message {
                WM_DESTROY => PostQuitMessage(0),
                WM_PAINT => {
                    paint(window);
                    return LRESULT(0);
                }
                _ => {}
            }
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("BackdriftWeb"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&class);
        // Pages only draw in a visible window, so for a picture it is far outside the screen.
        // A wallpaper gets its size from `attach`: behind the desktop icons, Windows only shows
        // windows whose size changes after they got there.
        let (style, place, width, height) = if options.picture.is_some() {
            (WS_POPUP | WS_VISIBLE, -32000, options.area.width(), options.area.height())
        } else {
            (WS_POPUP, 0, 1, 1)
        };
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Backdrift web wallpaper"),
            style,
            place,
            place,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        Ok(window)
    }
}

thread_local! {
    /// What a paused page looks like: width, height, and pixels in blue, green, red, alpha order.
    static STILL: RefCell<Option<(i32, i32, Vec<u8>)>> = const { RefCell::new(None) };
}

unsafe fn paint(window: HWND) {
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        let screen = BeginPaint(window, &mut paint);
        STILL.with_borrow(|still| {
            let Some((width, height, pixels)) = still else { return };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: *width,
                    // Negative, because the top row comes first.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let (width, height, data) = (*width, *height, pixels.as_ptr() as _);
            StretchDIBits(
                screen,
                0,
                0,
                width,
                height,
                0,
                0,
                width,
                height,
                Some(data),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        });
        let _ = EndPaint(window, &paint);
    }
}

struct Page {
    window: HWND,
    environment: ICoreWebView2Environment,
    paused: Rc<Cell<bool>>,
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
}

impl Page {
    unsafe fn open(window: HWND, options: &Options) -> Result<Self> {
        unsafe {
            let environment = create_environment(&options.data)?;
            let (sender, receiver) = channel();
            let creator = environment.clone();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| {
                    creator
                        .CreateCoreWebView2Controller(window, &handler)
                        .map_err(Error::WindowsError)
                }),
                Box::new(move |result, controller| {
                    result?;
                    let _ = sender.send(controller);
                    Ok(())
                }),
            )
            .map_err(|error| anyhow!("the web page could not start: {error}"))?;
            let controller = receiver.recv()?.context("the web page could not start")?;
            let background = COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 };
            controller.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(background)?;
            let (right, bottom) = (options.area.width(), options.area.height());
            controller.SetBounds(RECT { left: 0, top: 0, right, bottom })?;

            let view = controller.CoreWebView2()?;
            restrict(&view, format!("https://{}/", site(&options.page)?))?;
            let page = Self { window, environment, paused: Rc::default(), controller, view };
            page.watch(window, options)?;
            page.command("silence")?;
            page.navigate(&options.page)?;
            Ok(page)
        }
    }

    unsafe fn navigate(&self, file: &Path) -> Result<()> {
        let folder = file.parent().context("the page has no folder")?;
        let name = file.file_name().context("the page has no name")?.to_string_lossy();
        let host = site(file)?;
        unsafe {
            // The page can read its own folder and nothing else on this PC.
            self.view.cast::<ICoreWebView2_3>()?.SetVirtualHostNameToFolderMapping(
                &HSTRING::from(&host),
                &HSTRING::from(folder),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
            )?;
            self.view.Navigate(&HSTRING::from(format!("https://{host}/{}", encode(&name))))?;
        }
        Ok(())
    }

    unsafe fn watch(&self, window: HWND, options: &Options) -> Result<()> {
        let picture = options.picture.clone();
        let loaded_before = Cell::new(false);
        let mut token = 0;
        unsafe {
            let controller = self.controller.clone();
            // The browser only starts drawing if it becomes visible after its window.
            controller.SetIsVisible(picture.is_some())?;
            let loaded = NavigationCompletedEventHandler::create(Box::new(move |view, event| {
                let (Some(view), Some(event)) = (view, event) else { return Ok(()) };
                // Pages that try to leave are stopped, which also counts as a failed load.
                if loaded_before.replace(true) {
                    return Ok(());
                }
                let mut worked = BOOL(0);
                event.IsSuccess(&mut worked)?;
                if !worked.as_bool() {
                    fail("the page could not be loaded");
                }
                match &picture {
                    Some(picture) => take_picture(view, picture.clone()),
                    None => {
                        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                        controller.SetIsVisible(true)?;
                        say(&format!("ready {}", window.0 as isize));
                    }
                }
                Ok(())
            }));
            self.view.add_NavigationCompleted(&loaded, &mut token)?;
            let crashed = ProcessFailedEventHandler::create(Box::new(|_, event| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(event) = event {
                    event.ProcessFailedKind(&mut kind)?;
                }
                // The browser restarts its helper processes by itself.
                if [
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
                ]
                .contains(&kind)
                {
                    fail("the page has crashed");
                }
                Ok(())
            }));
            self.view.add_ProcessFailed(&crashed, &mut token)?;
        }
        Ok(())
    }

    /// Waits until the browser is gone. A page that starts before that would get stuck.
    unsafe fn close(self) -> Result<()> {
        unsafe {
            let gone = BrowserProcessExitedEventHandler::create(Box::new(|_, _| {
                PostQuitMessage(0);
                Ok(())
            }));
            let environment = self.environment.cast::<ICoreWebView2Environment5>()?;
            environment.add_BrowserProcessExited(&gone, &mut 0)?;
            self.controller.Close()?;
            drop(self);
            // The browser stays if it also shows a wallpaper on another monitor.
            SetTimer(None, 0, CLOSE_LIMIT, None);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool()
                && !(message.message == WM_TIMER && message.hwnd.is_invalid())
            {
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    unsafe fn command(&self, command: &str) -> Result<()> {
        unsafe {
            match command {
                "play" => {
                    self.paused.set(false);
                    self.controller.SetIsVisible(true)?;
                    STILL.take();
                }
                "pause" => self.pause()?,
                "sound" | "silence" => {
                    self.view.cast::<ICoreWebView2_8>()?.SetIsMuted(command == "silence")?
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Suspends the page, while a picture of it stays on screen.
    unsafe fn pause(&self) -> Result<()> {
        self.paused.set(true);
        let (paused, window) = (self.paused.clone(), self.window);
        let (controller, view) = (self.controller.clone(), self.view.clone());
        let done = move |file: Vec<u8>| unsafe {
            // The wallpaper may have been resumed meanwhile.
            if !paused.get() {
                return Ok(());
            }
            if let Ok(((width, height), pixels)) = picture::decode_bgra(&file) {
                STILL.set(Some((width as i32, height as i32, pixels)));
                let _ = InvalidateRect(Some(window), None, false);
                let _ = UpdateWindow(window);
            }
            controller.SetIsVisible(false)?;
            let ignore = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
            view.cast::<ICoreWebView2_3>()?.TrySuspend(&ignore)
        };
        unsafe { capture(&self.view, done) }
    }
}

fn fail(text: &str) -> ! {
    say(&format!("error {text}"));
    std::process::exit(1);
}

unsafe fn create_environment(data: &Path) -> Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    let (sender, receiver) = channel();
    let data = HSTRING::from(data);
    unsafe {
        // Nobody can click a wallpaper to start its sound.
        options
            .set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required".into());
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                let options = ICoreWebView2EnvironmentOptions::from(options);
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data, &options, &handler)
                    .map_err(Error::WindowsError)
            }),
            Box::new(move |result, environment| {
                result?;
                let _ = sender.send(environment);
                Ok(())
            }),
        )
        .map_err(|error| anyhow!("Microsoft Edge WebView2 is missing or does not work: {error}"))?;
    }
    receiver.recv()?.context("Microsoft Edge WebView2 does not work")
}

/// A wallpaper is somebody else's program. It may draw and use the internet, but nothing more.
unsafe fn restrict(view: &ICoreWebView2, site: String) -> Result<()> {
    unsafe {
        let settings = view.Settings()?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;

        let mut token = 0;
        let leaving = NavigationStartingEventHandler::create(Box::new(move |_, event| {
            if let Some(event) = event {
                let mut address = PWSTR::null();
                event.Uri(&mut address)?;
                if !take_pwstr(address).starts_with(&site) {
                    event.SetCancel(true)?;
                }
            }
            Ok(())
        }));
        view.add_NavigationStarting(&leaving, &mut token)?;
        let popup = NewWindowRequestedEventHandler::create(Box::new(|_, event| {
            event.map_or(Ok(()), |event| event.SetHandled(true))
        }));
        view.add_NewWindowRequested(&popup, &mut token)?;
        let permission = PermissionRequestedEventHandler::create(Box::new(|_, event| {
            event.map_or(Ok(()), |event| event.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY))
        }));
        view.add_PermissionRequested(&permission, &mut token)?;
        let download = DownloadStartingEventHandler::create(Box::new(|_, event| {
            event.map_or(Ok(()), |event| event.SetCancel(true))
        }));
        view.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&download, &mut token)?;
        // Addresses like `mailto:` start other programs. Older versions ask the user first.
        if let Ok(view) = view.cast::<ICoreWebView2_18>() {
            let launch = LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, event| {
                event.map_or(Ok(()), |event| event.SetCancel(true))
            }));
            view.add_LaunchingExternalUriScheme(&launch, &mut token)?;
        }
    }
    Ok(())
}

/// Saves a PNG after a moment, and ends the program.
fn take_picture(view: ICoreWebView2, path: PathBuf) {
    thread_local! {
        static TASK: RefCell<Option<(ICoreWebView2, PathBuf)>> =
            const { RefCell::new(None) };
    }
    unsafe extern "system" fn now(_: HWND, _: u32, timer: usize, _: u32) {
        unsafe {
            let _ = KillTimer(None, timer);
        }
        let Some((view, path)) = TASK.take() else { return };
        let done = move |file: Vec<u8>| {
            if std::fs::write(&path, file).is_err() {
                fail("the picture could not be saved");
            }
            unsafe { PostQuitMessage(0) };
            Ok(())
        };
        if let Err(error) = unsafe { capture(&view, done) } {
            fail(&format!("{error:#}"));
        }
    }
    TASK.set(Some((view, path)));
    unsafe { SetTimer(None, 0, PICTURE_DELAY, Some(now)) };
}

/// Calls `done` with what the page looks like, as the contents of a PNG file.
unsafe fn capture(
    view: &ICoreWebView2,
    done: impl FnOnce(Vec<u8>) -> windows::core::Result<()> + 'static,
) -> Result<()> {
    unsafe {
        let stream = SHCreateMemStream(None).context("not enough memory")?;
        let picture = stream.clone();
        let finished = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            result?;
            let mut length = 0;
            picture.Seek(0, STREAM_SEEK_END, Some(&mut length))?;
            picture.Seek(0, STREAM_SEEK_SET, None)?;
            let mut file = vec![0; length as usize];
            picture.Read(file.as_mut_ptr() as _, length as u32, None).ok()?;
            done(file)
        }));
        let format = COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
        view.CapturePreview(format, &stream, &finished).context("the page has no picture")
    }
}

/// Makes a file name safe to use in an address.
fn encode(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_names_become_addresses() {
        assert_eq!(super::encode("my page#1.html"), "my%20page%231.html");
        assert_eq!(super::encode("é.html"), "%C3%A9.html");
    }
}
