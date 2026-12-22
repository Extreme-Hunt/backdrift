//! Keeps one player per monitor in line with the settings and with what the user can see.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use windows::Win32::{
    Foundation::*,
    System::{
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::GetLocalTime,
        Time::SystemTimeToFileTime,
    },
    UI::WindowsAndMessaging::PostMessageW,
};

use crate::{
    autostart,
    config::{self, Config, Look},
    coverage::visible_fraction,
    desktop::{self, Monitor},
    guard::CrashGuard,
    log,
    player::{Command, Event, Kind, Options, Player},
    playlist::{Playlist, is_playlist},
    request::Request,
    saver::Saver,
    slideshow,
    slot::{Failure, Slot},
    tray::WM_PLAYER,
    watch,
};

/// What could not be shown, in the data folder.
pub const PROBLEMS: &str = "problems.json";
const TELL_AGAIN_AFTER: Duration = Duration::from_secs(60);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(60);
/// Below this, only slivers between windows are left and nobody is looking at the wallpaper.
const BARELY_VISIBLE: f64 = 0.03;
/// Looking through all running programs takes about a millisecond.
const CHECK_PROGRAMS_EVERY: Duration = Duration::from_secs(2);

/// A wallpaper that a playlist could not show.
#[derive(Clone, Copy)]
struct Broken {
    permanent: bool,
    since: Instant,
}

impl Broken {
    /// A drive that was not there yet, for example, may be there later.
    fn is_skipped(self, now: Instant) -> bool {
        self.permanent || now.duration_since(self.since) < TRY_AGAIN_AFTER
    }
}

fn save_problems(problems: &BTreeMap<PathBuf, String>) -> Result<()> {
    let text = serde_json::to_vec(problems)?;
    config::write_safely(&config::data_dir().join(PROBLEMS), &text)
}

struct Screen {
    monitor: Monitor,
    slot: Slot<Player>,
    /// The file that should be up: the wallpaper itself, or the current one of a playlist.
    file: Option<PathBuf>,
    window: isize,
    playing: bool,
    audible: bool,
}

pub struct App {
    pub config: Config,
    screens: Vec<Screen>,
    guard: CrashGuard,
    saver: Saver,
    next_id: u64,
    window: isize,
    sender: Sender<(u64, Event)>,
    events: Receiver<(u64, Event)>,
    /// How many wallpapers the user skipped by hand.
    skipped: u64,
    /// Wallpapers that playlists leave out because they did not work.
    broken: BTreeMap<PathBuf, Broken>,
    /// Wallpapers that could not be shown and why, for the library window.
    problems: BTreeMap<PathBuf, String>,
    problem_saver: Saver<BTreeMap<PathBuf, String>>,
    /// Tells the slideshow of Windows to wait. Asks Explorer, which can take a while.
    slideshow: Saver<bool>,
    slideshow_told: Option<(bool, Instant)>,
    program_runs: bool,
    programs_checked: Option<Instant>,
    /// Things the user should know.
    notices: Vec<String>,
}

impl App {
    pub fn new(config: Config, window: HWND) -> Self {
        let (sender, events) = channel();
        let (guard, suspects) = CrashGuard::open(config::data_dir().join("starting.json"));
        let mut app = Self {
            config,
            screens: Vec::new(),
            guard,
            saver: Saver::new(Config::save),
            next_id: 1,
            window: window.0 as isize,
            sender,
            events,
            skipped: 0,
            broken: BTreeMap::new(),
            problems: BTreeMap::new(),
            problem_saver: Saver::new(save_problems),
            slideshow: Saver::new(|hold| slideshow::hold(*hold)),
            slideshow_told: None,
            program_runs: false,
            programs_checked: None,
            notices: Vec::new(),
        };
        if !suspects.is_empty() {
            let names: Vec<_> = suspects.iter().map(|path| file_name(path)).collect();
            app.tell(format!(
                "Backdrift stopped unexpectedly while starting {}, so it is turned off. \
                 Choose it again to give it another try.",
                names.join(", ")
            ));
            app.config.blocked.extend(suspects);
            app.saver.save(&app.config);
        }
        app.problem_saver.save(&app.problems);
        app.follow_monitors(desktop::monitors());
        app
    }

    pub fn monitors(&self) -> Vec<Monitor> {
        self.screens.iter().map(|screen| screen.monitor.clone()).collect()
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    fn tell(&mut self, text: String) {
        log::write(&text);
        self.notices.push(text);
    }

    /// Remembers what is wrong with a wallpaper, or that it works.
    fn note(&mut self, path: &Path, problem: Option<&str>) {
        let changed = match problem {
            Some(text) => self.problems.insert(path.into(), text.into()).as_deref() != Some(text),
            None => self.problems.remove(path).is_some(),
        };
        if changed {
            self.problem_saver.save(&self.problems);
        }
    }

    /// Starts over on every monitor, for when Explorer restarted and took our windows with it.
    pub fn restart(&mut self) {
        self.screens.clear();
        self.follow_monitors(desktop::monitors());
    }

    /// Adds, removes and restarts screens to match `monitors`. The others keep playing.
    fn follow_monitors(&mut self, monitors: Vec<Monitor>) {
        // Windows are placed relative to the top left corner of all monitors together.
        let corner = |monitors: &[Monitor]| {
            let left = monitors.iter().map(|m| m.rect.left).min();
            (left, monitors.iter().map(|m| m.rect.top).min())
        };
        let mut old = std::mem::take(&mut self.screens);
        if corner(&old.iter().map(|s| s.monitor.clone()).collect::<Vec<_>>()) != corner(&monitors) {
            old.clear();
        }
        for monitor in monitors {
            log::write(&format!(
                "display {}: {}x{} at {} Hz",
                monitor.number,
                monitor.rect.width(),
                monitor.rect.height(),
                monitor.refresh
            ));
            match old.iter().position(|screen| screen.monitor.is_same_screen(&monitor)) {
                Some(index) => self.screens.push(Screen { monitor, ..old.swap_remove(index) }),
                None => {
                    let slot = Slot::default();
                    let screen = Screen {
                        monitor,
                        slot,
                        file: None,
                        window: 0,
                        playing: true,
                        audible: false,
                    };
                    self.screens.push(screen);
                    self.start(self.screens.len() - 1);
                }
            }
        }
    }

    fn is_playlist(&self, index: usize) -> bool {
        self.config
            .wallpaper(&self.screens[index].monitor.id)
            .is_some_and(|path| is_playlist(&path))
    }

    /// The file to show on a monitor right now.
    fn wanted(&self, index: usize) -> Option<PathBuf> {
        let path = self.config.wallpaper(&self.screens[index].monitor.id)?;
        if !is_playlist(&path) {
            return Some(path);
        }
        match Playlist::load(&path) {
            Ok(playlist) => {
                let now = Instant::now();
                let broken = self.broken.iter().filter(|(_, broken)| broken.is_skipped(now));
                let broken = broken.map(|(path, _)| path);
                let broken = broken.chain(&self.config.blocked).cloned().collect();
                playlist.pick(local_minute(), self.skipped, &broken).map(Path::to_path_buf)
            }
            // Most likely being saved right now, or on a drive that comes back.
            Err(_) => self.screens[index].file.clone(),
        }
    }

    fn start(&mut self, index: usize) {
        let file = self.wanted(index);
        let screen = &mut self.screens[index];
        screen.file = file.clone();
        let Some(path) = file.filter(|path| !self.config.blocked.contains(path)) else {
            screen.slot.clear();
            return;
        };
        // Before the player starts, because it might take the app down at once.
        let mut unproven = self.guard.paths().clone();
        unproven.insert(path.clone());
        self.guard.set(unproven);

        let look = self.config.look(&path);
        let options = Options {
            path: path.clone(),
            monitor: screen.monitor.clone(),
            audible: false,
            shader_fps: look.shader_fps.unwrap_or(self.config.shader_fps),
            shader_divisor: look.shader_divisor.unwrap_or(self.config.shader_divisor),
            look,
        };
        let id = self.next_id;
        self.next_id += 1;
        let (sender, window) = (self.sender.clone(), self.window);
        let report = move |id, event| {
            let _ = sender.send((id, event));
            unsafe {
                let _ = PostMessageW(Some(HWND(window as _)), WM_PLAYER, WPARAM(0), LPARAM(0));
            }
        };
        match Player::start(id, options, report) {
            Ok(player) => {
                player.send(Command::Play(screen.playing));
                screen.slot.started(id, path, player, Instant::now());
            }
            Err(error) => {
                let text = format!("could not start {}: {error:#}", file_name(&path));
                self.note(&path, Some(&format!("{error:#}")));
                let screen = &mut self.screens[index];
                if screen.slot.retry_later(path, Instant::now()) {
                    self.tell(text);
                }
            }
        }
    }

    /// Sets the wallpaper of one monitor, or of all of them.
    pub fn set_wallpaper(&mut self, monitor: Option<&str>, path: Option<PathBuf>) -> Result<()> {
        let mut unblocked = None;
        if let Some(path) = &path {
            check(path)?;
            self.note(path, None);
            unblocked = self.config.blocked.take(path);
            self.broken.clear();
        }
        match monitor {
            Some(id) => {
                self.config.monitors.insert(id.to_string(), path);
            }
            None => {
                self.config.monitors.clear();
                self.config.default = path;
            }
        }
        for index in 0..self.screens.len() {
            let screen = &self.screens[index];
            let chosen = monitor.is_none_or(|id| id == screen.monitor.id);
            // Other monitors may have been waiting for the same wallpaper to be allowed again.
            let waiting = unblocked.is_some()
                && screen.slot.is_empty()
                && self.config.wallpaper(&screen.monitor.id) == unblocked;
            if chosen || waiting {
                self.screens[index].slot.forgive();
                self.start(index);
            }
        }
        self.saver.save(&self.config);
        Ok(())
    }

    /// Starts wallpapers again whose settings changed.
    fn restart_where(&mut self, affected: impl Fn(&Path) -> bool) {
        for index in 0..self.screens.len() {
            if self.screens[index].file.as_deref().is_some_and(&affected) {
                self.start(index);
            }
        }
    }

    fn set_look(&mut self, path: PathBuf, look: Look) {
        let old = self.config.look(&path);
        self.config.set_look(&path, look.clone());
        // These two can change while the wallpaper is running.
        let live = Look { volume: look.volume, controls: look.controls.clone(), ..old };
        if live != look {
            self.restart_where(|file| file == path);
            return;
        }
        for screen in self.screens.iter().filter(|s| s.file.as_ref() == Some(&path)) {
            for player in screen.slot.players() {
                player.send(Command::Volume(look.volume));
                player.send(Command::Controls(look.controls.clone()));
            }
        }
    }

    /// Carries out a request, apart from those that are about the app itself.
    pub fn apply(&mut self, request: Request) -> Result<()> {
        match request {
            Request::Show { monitor, path } => {
                return self.set_wallpaper(monitor.as_deref(), path);
            }
            Request::Default(path) => {
                self.config.default = path;
                for index in 0..self.screens.len() {
                    if !self.config.monitors.contains_key(&self.screens[index].monitor.id) {
                        self.screens[index].slot.forgive();
                        self.start(index);
                    }
                }
            }
            Request::Next => {
                self.skipped += 1;
                return Ok(());
            }
            Request::Look { path, look } => self.set_look(path, look),
            Request::Pause(paused) => self.config.paused = paused,
            Request::Sound(on) => self.config.sound = on,
            Request::PauseWhenCovered(on) => self.config.pause_when_covered = on,
            Request::PauseOnBattery(on) => self.config.pause_on_battery = on,
            Request::HoldSlideshow(on) => self.config.hold_slideshow = on,
            Request::PauseFor(programs) => {
                self.config.pause_for = programs;
                self.programs_checked = None;
            }
            Request::ShaderQuality { fps, divisor } => {
                (self.config.shader_fps, self.config.shader_divisor) = (fps, divisor);
                self.restart_where(|file| Kind::of(file) == Some(Kind::Shader));
            }
            Request::Autostart(on) => return autostart::set_enabled(on),
            Request::Start | Request::OpenLibrary | Request::Quit => return Ok(()),
        }
        self.saver.save(&self.config);
        Ok(())
    }

    pub fn has_playlist(&self) -> bool {
        (0..self.screens.len()).any(|index| self.is_playlist(index))
    }

    /// Whether the next regular check should come soon.
    pub fn is_busy(&self) -> bool {
        let now = Instant::now();
        self.screens.iter().any(|screen| screen.slot.is_busy(now))
    }

    /// Handles news from the players.
    pub fn handle_events(&mut self) {
        let now = Instant::now();
        while let Ok((id, event)) = self.events.try_recv() {
            match event {
                Event::Ready(window) => {
                    if let Some(screen) = self
                        .screens
                        .iter_mut()
                        .find_map(|screen| screen.slot.ready(id, now).then_some(screen))
                    {
                        screen.window = window;
                        // New players start silent; the next check decides who is heard.
                        screen.audible = false;
                        let path = screen.slot.current.as_ref().map(|c| c.path.clone());
                        if let Some(path) = path {
                            log::write(&format!(
                                "display {}: playing {}",
                                screen.monitor.number,
                                path.display()
                            ));
                            self.note(&path, None);
                        }
                    }
                }
                Event::Failed { message, permanent } => self.fail(id, &message, permanent),
            }
        }
    }

    fn fail(&mut self, id: u64, message: &str, permanent: bool) {
        let now = Instant::now();
        let failures = self.screens.iter_mut().map(|screen| screen.slot.failed(id, permanent, now));
        let found = failures.enumerate().find(|(_, failure)| *failure != Failure::Ignored);
        let Some((index, failure)) = found else { return };
        if let Failure::KeptCurrent { failed, .. }
        | Failure::Retrying { failed, .. }
        | Failure::GaveUp { failed } = &failure
        {
            self.note(failed, Some(message));
        }
        if self.is_playlist(index) {
            // The next check starts another one.
            if let Failure::KeptCurrent { failed, .. }
            | Failure::Retrying { failed, .. }
            | Failure::GaveUp { failed } = failure
            {
                let broken = Broken { permanent, since: now };
                // The user only has to hear this once.
                if self.broken.insert(failed.clone(), broken).is_none() {
                    let name = file_name(&failed);
                    self.tell(format!("{name}: {message}. The playlist skips it."));
                }
                self.screens[index].slot.forgive();
            }
            return;
        }
        match failure {
            Failure::Ignored => {}
            Failure::KeptCurrent { failed, current } => {
                self.tell(format!("{}: {message}", file_name(&failed)));
                keep_current(
                    &mut self.config,
                    &self.screens[index].monitor.id,
                    &failed,
                    current,
                    self.screens.iter().any(|screen| screen.slot.uses(&failed)),
                );
                self.saver.save(&self.config);
            }
            Failure::Retrying { failed, first } => {
                let text = format!("{}: {message}. Backdrift keeps trying.", file_name(&failed));
                if first {
                    self.tell(text);
                }
            }
            Failure::GaveUp { failed } => self.tell(format!("{}: {message}", file_name(&failed))),
        }
    }

    /// Regular check: follows monitor changes, retries, and pauses whatever cannot be seen.
    /// `away`: the PC is locked or its screens are off.
    pub fn update(&mut self, away: bool) {
        self.handle_events();
        for problem in self.saver.problems() {
            self.tell(problem);
        }
        let monitors = desktop::monitors();
        // Remote sessions and sleeping docks can briefly report no monitors at all.
        if monitors.is_empty() {
            return;
        }
        let same = monitors.len() == self.screens.len()
            && monitors.iter().zip(&self.screens).all(|(m, s)| m.is_same_screen(&s.monitor));
        if !same {
            self.follow_monitors(monitors);
        } else {
            for (screen, monitor) in self.screens.iter_mut().zip(monitors) {
                screen.monitor = monitor;
            }
        }

        let now = Instant::now();
        for index in 0..self.screens.len() {
            let slot = &mut self.screens[index].slot;
            slot.check_health(now);
            if let Some(id) = slot.stuck(now) {
                self.fail(id, "it did not show anything for a minute", true);
            } else if slot.take_retry(now) {
                self.start(index);
            }
            if self.is_playlist(index) && self.wanted(index) != self.screens[index].file {
                self.start(index);
            }
        }
        self.update_playback(away);
        self.update_slideshow();
        let unproven = self.screens.iter().flat_map(|screen| screen.slot.unproven(now));
        let unproven: BTreeSet<_> = unproven.map(Path::to_path_buf).collect();
        self.guard.set(unproven);
    }

    /// The slideshow only waits when it is not visible on any monitor.
    fn update_slideshow(&mut self) {
        let is_covered = |s: &Screen| s.slot.current.is_some() || s.slot.pending.is_some();
        watch::set_covered(self.screens.iter().any(is_covered));
        let hold = self.config.hold_slideshow && self.screens.iter().all(is_covered);
        // Now and then again, because the user can choose another slideshow.
        let is_told = |(told, at): (bool, Instant)| told == hold && at.elapsed() < TELL_AGAIN_AFTER;
        if !self.slideshow_told.is_some_and(is_told) {
            self.slideshow_told = Some((hold, Instant::now()));
            self.slideshow.save(&hold);
        }
        for problem in self.slideshow.problems() {
            log::write(&format!("the slideshow of Windows cannot be changed: {problem}"));
        }
    }

    fn update_playback(&mut self, away: bool) {
        if self.programs_checked.is_none_or(|last| last.elapsed() >= CHECK_PROGRAMS_EVERY) {
            self.programs_checked = Some(Instant::now());
            self.program_runs = desktop::is_running(&self.config.pause_for);
        }
        let stopped = away
            || self.config.paused
            || self.program_runs
            || (self.config.pause_on_battery && on_battery());
        let windows = if stopped || !self.config.pause_when_covered {
            Vec::new()
        } else {
            desktop::covering_windows()
        };
        let mut heard = BTreeSet::new();
        for screen in &mut self.screens {
            let visible = visible_fraction(screen.monitor.work, &windows) > BARELY_VISIBLE;
            let playing = !stopped && visible;
            if playing != screen.playing {
                screen.playing = playing;
                screen.slot.players().for_each(|player| player.send(Command::Play(playing)));
            }
            // A video on several monitors would otherwise be heard several times.
            let current = screen.slot.current.as_ref();
            let audible = self.config.sound
                && playing
                && current.is_some_and(|current| heard.insert(current.path.clone()));
            if audible != screen.audible {
                screen.audible = audible;
                if let Some(current) = current {
                    current.player.send(Command::Audible(audible));
                }
            }
            if current.is_some() {
                desktop::keep_above_static_wallpaper(HWND(screen.window as _));
            }
        }
    }

    pub fn status(&self) -> String {
        if self.config.paused {
            return "Backdrift: paused".into();
        }
        if self.config.pause_on_battery && on_battery() {
            return "Backdrift: paused on battery power".into();
        }
        if self.program_runs {
            return "Backdrift: paused for a program".into();
        }
        let shown = self.screens.iter().filter(|screen| screen.slot.current.is_some());
        let (playing, covered): (Vec<_>, Vec<_>) = shown.partition(|screen| screen.playing);
        if playing.is_empty() && !covered.is_empty() {
            return "Backdrift: paused while windows cover the desktop".into();
        }
        let current = playing.iter().filter_map(|screen| screen.slot.current.as_ref());
        let mut names: Vec<_> = current.map(|current| file_name(&current.path)).collect();
        names.dedup();
        if names.is_empty() {
            "Backdrift".into()
        } else {
            format!("Backdrift: {}", names.join(", "))
        }
    }

    /// Stops all players and gives them a moment to clean up.
    /// The media engine can take seconds, but by then its window is already gone.
    pub fn shut_down(&mut self) {
        let threads: Vec<_> = self
            .screens
            .drain(..)
            .flat_map(|screen| [screen.slot.current, screen.slot.pending])
            .flatten()
            .filter_map(|entry| entry.player.stop())
            .collect();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && threads.iter().any(|thread| !thread.is_finished()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.guard.set(BTreeSet::new());
        self.slideshow.save(&false);
        desktop::restore_static_wallpaper();
        log::write("stopped");
    }
}

/// Changes the settings back after `failed` did not start on one monitor. Other monitors may show
/// it without trouble, so the shared default only changes when it is not `used_elsewhere`.
fn keep_current(
    config: &mut Config,
    monitor: &str,
    failed: &Path,
    current: PathBuf,
    used_elsewhere: bool,
) {
    if config.default.as_deref() == Some(failed) && !used_elsewhere {
        config.default = Some(current.clone());
    }
    config.monitors.insert(monitor.to_string(), Some(current));
}

/// Fails with an explanation if `path` can never be a wallpaper.
pub fn check(path: &Path) -> Result<()> {
    path.to_str().context("this file name contains characters that Backdrift cannot store")?;
    if !path.is_file() {
        bail!("{} does not exist", path.display());
    }
    if is_playlist(path) {
        return Playlist::load(path).map(drop);
    }
    if Kind::of(path).is_none() {
        let name = path.file_name().unwrap_or_default().display();
        bail!("{name} is not a supported video, image or .glsl shader");
    }
    Ok(())
}

pub fn file_name(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default();
    // Web wallpapers are usually a folder with an `index.html` inside.
    let folder = path.parent().and_then(Path::file_name);
    let name = if name == "index" && Kind::of(path) == Some(Kind::Web) {
        folder.unwrap_or(name)
    } else {
        name
    };
    name.to_string_lossy().into_owned()
}

/// Minutes since some midnight long ago, in local time.
fn local_minute() -> u64 {
    let mut time = FILETIME::default();
    let _ = unsafe { SystemTimeToFileTime(&GetLocalTime(), &mut time) };
    ((time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64) / 600_000_000
}

fn on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_on_one_monitor_leaves_the_others_alone() {
        let mut config = Config { default: Some("new".into()), ..Config::default() };
        keep_current(&mut config, "one", Path::new("new"), "old".into(), true);
        assert_eq!(config.wallpaper("one"), Some("old".into()));
        assert_eq!(config.wallpaper("two"), Some("new".into()));
    }

    #[test]
    fn failure_everywhere_does_not_leave_a_broken_default() {
        let mut config = Config { default: Some("new".into()), ..Config::default() };
        keep_current(&mut config, "one", Path::new("new"), "old".into(), false);
        assert_eq!(config.wallpaper("later"), Some("old".into()));
    }

    #[test]
    fn playlists_try_again_unless_the_file_itself_is_wrong() {
        let since = Instant::now();
        let later = since + TRY_AGAIN_AFTER;
        assert!(Broken { permanent: false, since }.is_skipped(since));
        assert!(!Broken { permanent: false, since }.is_skipped(later));
        assert!(Broken { permanent: true, since }.is_skipped(later));
    }

    #[test]
    fn impossible_files_are_refused() {
        let folder = config::test_dir("check");
        assert!(
            check(&folder.join("gone.mp4")).unwrap_err().to_string().contains("does not exist")
        );
        std::fs::write(folder.join("a.txt"), "x").unwrap();
        assert!(check(&folder.join("a.txt")).unwrap_err().to_string().contains("not a supported"));
    }
}
