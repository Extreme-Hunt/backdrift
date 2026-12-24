//! Web wallpapers. The browser engine lives in a program of its own, `backdrift-web.exe`, which is
//! optional and only runs while a web wallpaper is shown. See there for what the two say to each
//! other.

use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, Command as Program, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::System::Threading::INFINITE;

use crate::{
    config,
    coverage::Rect,
    host::end_with_app,
    player::{Command, Event, Options, permanent},
    wait::{Wake, wait},
};

/// How long it may take to end by itself.
const PATIENCE: Duration = Duration::from_secs(3);

struct Browser {
    process: Child,
    input: Option<ChildStdin>,
}

impl Browser {
    fn start(page: &Path, area: Rect, picture: Option<&Path>) -> Result<Self> {
        let program = std::env::current_exe()?.with_file_name("backdrift-web.exe");
        // Without the second file, Windows would show an error of its own.
        if !program.is_file() || !program.with_file_name("WebView2Loader.dll").is_file() {
            return Err(permanent(
                "web wallpapers need the optional files backdrift-web.exe and WebView2Loader.dll, \
                 next to backdrift.exe",
            ));
        }
        let mut process = Program::new(program)
            .arg(page)
            .args([area.left, area.top, area.width(), area.height()].map(|part| part.to_string()))
            .arg(config::data_dir().join("web"))
            .args(picture)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .spawn()
            .context("backdrift-web.exe could not be started")?;
        end_with_app(&process);
        let input = process.stdin.take();
        Ok(Self { process, input })
    }

    fn say(&mut self, line: &str) {
        // If this fails, the program has ended, which shows up as the end of its output.
        if let Some(input) = &mut self.input {
            let _ = writeln!(input, "{line}");
        }
    }

    /// What the program says. Ends when the program does.
    fn listen(&mut self, wake: &Arc<Wake>) -> Result<Receiver<String>> {
        let output = self.process.stdout.take().context("no output")?;
        let (sender, lines) = channel();
        let wake = wake.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let _ = sender.send(line);
                wake.signal();
            }
            drop(sender);
            wake.signal();
        });
        Ok(lines)
    }

    /// False if it had to be stopped by force.
    fn end(&mut self, patience: Duration) -> bool {
        self.input = None;
        let deadline = Instant::now() + patience;
        while Instant::now() < deadline {
            if !matches!(self.process.try_wait(), Ok(None)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
        false
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.end(PATIENCE);
    }
}

/// Returns when the app does not need the wallpaper any more.
pub fn run(
    options: &Options,
    commands: &Receiver<Command>,
    wake: &Arc<Wake>,
    report: &dyn Fn(Event),
) -> Result<()> {
    let mut browser = Browser::start(&options.path, options.monitor.rect, None)?;
    let lines = browser.listen(wake)?;
    let mut shown = false;
    let (mut playing, mut audible, mut volume) = (true, options.audible, options.look.volume);
    let mut said = (true, false);
    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Play(value)) => playing = value,
                Ok(Command::Audible(value)) => audible = value,
                Ok(Command::Volume(value)) => volume = value,
                Ok(Command::Controls(_)) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        loop {
            let line = match lines.try_recv() {
                Ok(line) => line,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => bail!("the web page has stopped"),
            };
            match line.split_once(' ').unwrap_or((&line, "")) {
                ("ready", window) => {
                    shown = true;
                    report(Event::Ready(window.parse()?));
                }
                // What worked before may well work again.
                ("error", text) if shown => return Err(anyhow!("{text}")),
                ("error", text) => return Err(permanent(text)),
                _ => {}
            }
        }
        if shown {
            let wanted = (playing, playing && audible && volume > 0);
            // A suspended page does not listen, so its sound changes while it is awake.
            if wanted.0 && !said.0 {
                browser.say("play");
            }
            if wanted.1 != said.1 {
                browser.say(if wanted.1 { "sound" } else { "silence" });
            }
            if !wanted.0 && said.0 {
                browser.say("pause");
            }
            said = wanted;
        }
        wait(&[wake.0], INFINITE);
    }
}

/// Saves what a page looks like as a PNG.
pub fn picture(page: &Path, size: (u32, u32), target: &Path) -> Result<()> {
    let area = Rect { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
    let mut browser = Browser::start(page, area, Some(target))?;
    if !browser.end(Duration::from_secs(12)) {
        bail!("the page takes too long to load");
    }
    Ok(())
}
