//! One wallpaper on one monitor, running on its own thread.

use std::{
    cell::Cell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::INFINITE},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

use crate::{
    config::Look,
    desktop::{self, Monitor},
    fit::layout,
    gpu::{Gpu, Surface},
    picture::{self, Animation},
    shader::Shader,
    sound::Sound,
    video::{Next, Painter, Video},
    wait::{Timer, Wake, wait},
    web,
};

/// Shaders with deeply nested code need far more stack than the usual 2 MB to translate.
/// This only reserves addresses; memory is used as needed.
const STACK_SIZE: usize = 64 * 1024 * 1024;
/// A video paused for longer than this is closed, to give its memory back.
const CLOSE_AFTER: Duration = Duration::from_secs(30);

/// An error that trying again will not fix.
#[derive(Debug)]
struct Permanent(String);

impl std::fmt::Display for Permanent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Permanent {}

pub fn permanent(message: impl Into<String>) -> anyhow::Error {
    Permanent(message.into()).into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Shader,
    Video,
    Image,
    Gif,
    Web,
}

pub const VIDEO_EXTENSIONS: [&str; 7] = ["mp4", "m4v", "mov", "mkv", "webm", "wmv", "avi"];
pub const SHADER_EXTENSIONS: [&str; 2] = ["glsl", "frag"];
pub const IMAGE_EXTENSIONS: [&str; 8] = ["jpg", "jpeg", "png", "bmp", "webp", "tif", "tiff", "gif"];
pub const WEB_EXTENSIONS: [&str; 2] = ["html", "htm"];

impl Kind {
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        if SHADER_EXTENSIONS.contains(&extension.as_str()) {
            Some(Self::Shader)
        } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
            Some(Self::Video)
        } else if extension == "gif" {
            Some(Self::Gif)
        } else if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            Some(Self::Image)
        } else if WEB_EXTENSIONS.contains(&extension.as_str()) {
            Some(Self::Web)
        } else {
            None
        }
    }
}

#[derive(Clone)]
pub struct Options {
    pub path: PathBuf,
    pub monitor: Monitor,
    pub look: Look,
    /// Whether the sound may be heard.
    pub audible: bool,
    pub shader_fps: u32,
    pub shader_divisor: u32,
}

pub enum Command {
    Play(bool),
    Audible(bool),
    /// Between 0 and 100.
    Volume(u8),
    /// Values of a shader that the user changed.
    Controls(BTreeMap<String, [f32; 4]>),
}

pub enum Event {
    /// The first frame is on screen, in this window.
    Ready(isize),
    Failed {
        message: String,
        permanent: bool,
    },
}

/// Dropping a player stops it; its window disappears shortly after.
pub struct Player {
    commands: Option<Sender<Command>>,
    wake: Arc<Wake>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// `report` is called from the player's thread.
    pub fn start(
        id: u64,
        options: Options,
        report: impl Fn(u64, Event) + Send + 'static,
    ) -> Result<Self> {
        let wake = Arc::new(Wake::new()?);
        let (commands, receiver) = channel();
        let builder =
            std::thread::Builder::new().name(format!("player {id}")).stack_size(STACK_SIZE);
        let thread = builder.spawn({
            let wake = wake.clone();
            move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let run = || run(&options, &receiver, &wake, &|event| report(id, event));
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                    .unwrap_or_else(|_| Err(permanent("internal error, see the log file")));
                if let Err(error) = result {
                    let permanent = error.is::<Permanent>();
                    report(id, Event::Failed { message: format!("{error:#}"), permanent });
                }
            }
        })?;
        Ok(Self { commands: Some(commands), wake, thread: Some(thread) })
    }

    pub fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
            self.wake.signal();
        }
    }

    /// Stops the player and hands back its thread, for a clean exit.
    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        self.thread.take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.commands = None;
        self.wake.signal();
    }
}

struct Window(HWND);

impl Window {
    fn new() -> Result<Self> {
        unsafe extern "system" fn procedure(
            window: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            match message {
                WM_ERASEBKGND => LRESULT(1),
                _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
            }
        }
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: w!("BackdriftWallpaper"),
                ..Default::default()
            };
            RegisterClassW(&class); // Fails harmlessly after the first time.
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("Backdrift wallpaper"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;
            Ok(Self(window))
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// How to limit the frame rate: refreshes to hold each frame, or the time between frames when that
/// is more than the four refreshes Direct3D supports.
fn pace(refresh: u32, fps: u32) -> (u32, Option<Duration>) {
    let refresh = refresh.max(1);
    let hold = (refresh as f32 / fps.max(1) as f32).round().max(1.0) as u32;
    if hold <= 4 { (hold, None) } else { (1, Some(Duration::from_secs(1) * hold / refresh)) }
}

fn run(
    options: &Options,
    commands: &Receiver<Command>,
    wake: &Arc<Wake>,
    report: &dyn Fn(Event),
) -> Result<()> {
    let Some(kind) = Kind::of(&options.path) else {
        return Err(permanent("this type of file is not supported"));
    };
    if !options.path.is_file() {
        bail!("the file does not exist");
    }
    if kind == Kind::Web {
        return web::run(options, commands, wake, report);
    }
    let gpu = Gpu::new(kind == Kind::Video)?;
    let shown = Cell::new(false);
    let mut stage = Stage {
        options,
        gpu: &gpu,
        commands,
        wake,
        timer: Timer::new()?,
        report: &|event| {
            shown.set(true);
            report(event);
        },
        playing: true,
        audible: options.audible,
        volume: options.look.volume,
        controls: None,
        view: None,
    };
    let result = match kind {
        Kind::Shader => stage.shader(),
        Kind::Video => stage.video(),
        Kind::Image => stage.image(),
        Kind::Gif => stage.gif(),
        Kind::Web => unreachable!("handled above"),
    };
    match result {
        Err(_) if kind == Kind::Shader && gpu.is_hung() => {
            Err(permanent("this shader is too heavy for the graphics card and was stopped"))
        }
        // It has worked before, so the cause may well go away, such as a missing drive.
        Err(error) if kind == Kind::Video && shown.get() => Err(anyhow!("{error:#}")),
        Err(error) => Err(error),
        Ok(Stopped) => Ok(()),
    }
}

/// The app does not need this player any more.
struct Stopped;

/// Drops the surface before the window it belongs to.
struct View {
    surface: Surface,
    window: Window,
    shown: bool,
}

/// What every kind of wallpaper needs: its window, and news from the app.
struct Stage<'a> {
    options: &'a Options,
    gpu: &'a Gpu,
    commands: &'a Receiver<Command>,
    wake: &'a Arc<Wake>,
    timer: Timer,
    report: &'a dyn Fn(Event),
    playing: bool,
    audible: bool,
    volume: u8,
    /// New values that still have to be applied.
    controls: Option<BTreeMap<String, [f32; 4]>>,
    view: Option<View>,
}

impl Stage<'_> {
    fn monitor_size(&self) -> (u32, u32) {
        let screen = self.options.monitor.rect;
        (screen.width().max(1) as u32, screen.height().max(1) as u32)
    }

    /// Creates the window, which stays hidden until the first frame.
    fn set_up(&mut self, size: (u32, u32)) -> Result<()> {
        let window = Window::new()?;
        desktop::attach(window.0, self.options.monitor.rect)?;
        let surface = Surface::new(self.gpu, window.0, size)?;
        self.view = Some(View { surface, window, shown: false });
        Ok(())
    }

    fn surface(&self) -> Result<&Surface> {
        self.view.as_ref().map(|view| &view.surface).ok_or_else(|| anyhow!("no window"))
    }

    /// Shows what was drawn, and waits until there is room for another frame.
    /// False if the player has to stop.
    fn present(&mut self, interval: u32) -> Result<bool> {
        let Some(view) = &mut self.view else { bail!("no window") };
        view.surface.present(interval)?;
        if !view.shown {
            view.shown = true;
            unsafe {
                let _ = ShowWindow(view.window.0, SW_SHOWNOACTIVATE);
            }
            (self.report)(Event::Ready(view.window.0.0 as isize));
        }
        let ready = view.surface.ready;
        loop {
            // The timeout covers displays that stop refreshing without telling anyone.
            match wait(&[ready, self.wake.0], 1000) {
                Some(0) | None => return Ok(self.listen()),
                _ if !self.listen() => return Ok(false),
                _ => {}
            }
        }
    }

    /// Handles commands. False if the player has to stop.
    fn listen(&mut self) -> bool {
        loop {
            match self.commands.try_recv() {
                Ok(Command::Play(playing)) => self.playing = playing,
                Ok(Command::Audible(audible)) => self.audible = audible,
                Ok(Command::Volume(volume)) => self.volume = volume,
                Ok(Command::Controls(values)) => self.controls = Some(values),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    /// Waits for news, at most this long. False if the player has to stop.
    fn sleep(&mut self, time: Option<Duration>) -> Result<bool> {
        match time {
            Some(time) => {
                self.timer.set(time)?;
                wait(&[self.wake.0, self.timer.0], INFINITE);
            }
            None => {
                wait(&[self.wake.0], INFINITE);
            }
        }
        Ok(self.listen())
    }

    /// Waits until the wallpaper can be seen again. False if the player has to stop.
    fn stay_paused(&mut self) -> Result<bool> {
        self.gpu.trim();
        while !self.playing {
            if !self.sleep(None)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn shader(&mut self) -> Result<Stopped> {
        let (width, height) = self.monitor_size();
        let divisor = self.options.shader_divisor.max(1);
        let size = ((width / divisor).max(1), (height / divisor).max(1));
        let (path, screen) = (&self.options.path, self.options.monitor.rect);
        let values = &self.options.look.controls;
        let mut shader = Shader::open(self.gpu, path, size, screen, values)?;
        let (interval, spacing) = pace(self.options.monitor.refresh, self.options.shader_fps);
        let speed = self.options.look.speed();
        self.set_up(size)?;
        let mut next = Instant::now();
        loop {
            if let Some(values) = self.controls.take() {
                shader.set_values(&values);
            }
            shader.draw(self.gpu, &self.surface()?.target, speed)?;
            if !self.present(interval)? {
                return Ok(Stopped);
            }
            if !self.playing {
                shader.pause();
                if !self.stay_paused()? {
                    return Ok(Stopped);
                }
            }
            if let Some(spacing) = spacing {
                // Keeps a steady rhythm, but does not try to catch up after a pause.
                next = (next + spacing).max(Instant::now());
                if !self.sleep_until(next)? {
                    return Ok(Stopped);
                }
            }
        }
    }

    /// False if the player has to stop. Returns early when paused.
    fn sleep_until(&mut self, moment: Instant) -> Result<bool> {
        while self.playing {
            let left = moment.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if !self.sleep(Some(left))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// For wallpapers that do not move. Now and then checks if the picture may be gone, because
    /// the driver of the graphics card was updated.
    fn rest(&mut self) -> Result<bool> {
        let go_on = self.sleep(Some(Duration::from_secs(15)))?;
        self.gpu.check()?;
        Ok(go_on)
    }

    fn image(&mut self) -> Result<Stopped> {
        let options = self.options;
        let pixels = picture::still(&options.path, self.monitor_size(), options.look.fit)?;
        self.set_up(pixels.layout.surface)?;
        pixels.draw(self.gpu, &self.surface()?.target)?;
        drop(pixels);
        let mut go_on = self.present(1)?;
        self.gpu.trim();
        while go_on {
            go_on = self.rest()?;
        }
        Ok(Stopped)
    }

    fn gif(&mut self) -> Result<Stopped> {
        let options = self.options;
        let mut gif = Animation::open(&options.path, self.monitor_size(), options.look.fit)?;
        self.set_up(gif.layout.surface)?;
        let mut next = Instant::now();
        loop {
            let delay = gif.draw(self.gpu, &self.surface()?.target)?;
            if !self.present(1)? {
                return Ok(Stopped);
            }
            if !gif.is_animated() {
                while self.rest()? {}
                return Ok(Stopped);
            }
            next = (next + delay.div_f64(options.look.speed())).max(Instant::now());
            if !self.sleep_until(next)? || (!self.playing && !self.stay_paused()?) {
                return Ok(Stopped);
            }
        }
    }

    fn video(&mut self) -> Result<Stopped> {
        let path = &self.options.path;
        let speed = self.options.look.speed();
        // Frames may be this much early, or they would often miss the refresh they are meant for.
        let tolerance = Duration::from_secs(1) / self.options.monitor.refresh.max(1) / 2;
        let mut video = Video::open(self.gpu, path, 0.0, speed, self.wake)?;
        let mut painter: Option<Painter> = None;
        let mut sound: Option<Sound> = None;
        loop {
            if !self.playing && self.view.as_ref().is_some_and(|view| view.shown) {
                sound = None;
                video.pause();
                self.gpu.trim();
                if !self.sleep(Some(CLOSE_AFTER))? {
                    return Ok(Stopped);
                }
                if !self.playing {
                    let position = video.position;
                    drop(video);
                    if !self.stay_closed()? {
                        return Ok(Stopped);
                    }
                    video = Video::open(self.gpu, path, position, speed, self.wake)?;
                }
                continue;
            }
            match video.next(Instant::now(), tolerance)? {
                Next::Draw(frame) => {
                    if painter.as_ref().is_none_or(|painter| painter.format != frame.format) {
                        let fit = self.options.look.fit;
                        let layout = layout(frame.format.upright_size(), self.monitor_size(), fit);
                        if self.view.is_none() {
                            self.set_up(layout.surface)?;
                        }
                        let target = &self.surface()?.target;
                        let format = frame.format.clone();
                        painter = Some(Painter::new(self.gpu, format, &layout, target)?);
                    }
                    if let Some(painter) = &painter {
                        painter.paint(&frame)?;
                    }
                    drop(frame);
                    if !self.present(1)? {
                        return Ok(Stopped);
                    }
                }
                Next::In(time) => {
                    if !self.sleep(Some(time))? {
                        return Ok(Stopped);
                    }
                }
                Next::NotReady => {
                    if !self.sleep(None)? {
                        return Ok(Stopped);
                    }
                }
            }
            if !self.audible || self.volume == 0 {
                sound = None;
            } else if self.playing {
                let volume = self.volume.min(100) as f64 / 100.0;
                match &mut sound {
                    Some(sound) => {
                        sound.set_volume(volume);
                        sound.follow(video.position);
                    }
                    None => sound = Some(Sound::open(path, volume, speed)?),
                }
            }
        }
    }

    /// Gives back the memory of a closed video, and waits until it is needed again.
    fn stay_closed(&mut self) -> Result<bool> {
        // Closing takes a moment, and only then does the driver let go of the memory.
        for _ in 0..5 {
            if !self.sleep(Some(Duration::from_secs(1)))? {
                return Ok(false);
            }
            if self.playing {
                return Ok(true);
            }
            self.gpu.trim();
        }
        self.stay_paused()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_limit_holds_on_every_screen() {
        assert_eq!(pace(60, 60), (1, None));
        assert_eq!(pace(60, 30), (2, None));
        assert_eq!(pace(120, 30), (4, None));
        for refresh in [144, 165, 240, 360] {
            let (interval, spacing) = pace(refresh, 30);
            let fps = 1.0 / spacing.unwrap().as_secs_f64();
            assert!(interval == 1 && (27.0..=33.5).contains(&fps), "{refresh} Hz: {fps} fps");
        }
    }

    #[test]
    fn unknown_settings_do_not_break_the_limit() {
        assert_eq!(pace(0, 0), (1, None));
        assert_eq!(pace(30, 60), (1, None));
    }

    #[test]
    fn file_types_are_recognised() {
        assert_eq!(Kind::of(Path::new("a.MP4")), Some(Kind::Video));
        assert_eq!(Kind::of(Path::new("a.glsl")), Some(Kind::Shader));
        assert_eq!(Kind::of(Path::new("a.jpeg")), Some(Kind::Image));
        assert_eq!(Kind::of(Path::new("a.gif")), Some(Kind::Gif));
        assert_eq!(Kind::of(Path::new("a/index.html")), Some(Kind::Web));
        assert_eq!(Kind::of(Path::new("mp4")), None);
    }
}
