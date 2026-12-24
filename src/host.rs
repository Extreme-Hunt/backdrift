//! Runs each wallpaper in a process of its own, `backdrift.exe --play`, so that a crash in a video
//! decoder or graphics driver only takes that wallpaper down. The two talk in lines of JSON: the
//! app sends the options and then commands, and the player answers with events and lines for the
//! log. When the app closes its end, the player stops.

use std::{
    io::{BufRead, BufReader, Write},
    os::windows::io::AsRawHandle,
    process::{Child, ChildStdin, Command as Program, Stdio},
    sync::{
        Arc, LazyLock,
        mpsc::{Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};

use crate::{
    log,
    player::{self, Command, Event, Kind, Options},
    wait::Wake,
};

/// The argument that makes this program a player.
pub const FLAG: &str = "--play";
/// How long a player may take to end by itself. Its window is gone long before.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
enum Answer {
    Event(Event),
    Log(String),
}

/// Makes Windows end a process when this app ends, however that happens.
pub fn end_with_app(process: &Child) {
    /// Stays open for as long as the app runs. Shared, also because browsers share processes with
    /// each other.
    static JOB: LazyLock<Option<usize>> = LazyLock::new(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        let kind = JobObjectExtendedLimitInformation;
        SetInformationJobObject(job, kind, &limits as *const _ as _, size).ok()?;
        Some(job.0 as usize)
    });
    if let Some(job) = *JOB {
        let _ =
            unsafe { AssignProcessToJobObject(HANDLE(job as _), HANDLE(process.as_raw_handle())) };
    }
}

/// A wallpaper that is playing. Dropping it stops it; its window disappears shortly after.
pub struct Player(Option<Link>);

enum Link {
    /// Web pages have a program of their own already, so a thread only passes on what is said.
    Thread {
        commands: Sender<Command>,
        wake: Arc<Wake>,
        thread: JoinHandle<()>,
    },
    Process {
        process: Child,
        input: ChildStdin,
    },
}

impl Player {
    /// `report` is called from another thread.
    pub fn start(
        id: u64,
        options: Options,
        report: impl Fn(u64, Event) + Send + 'static,
    ) -> Result<Self> {
        let link = if Kind::of(&options.path) == Some(Kind::Web) {
            let wake = Arc::new(Wake::new()?);
            let (commands, receiver) = channel();
            let events = move |event| report(id, event);
            let thread = player::spawn(options, receiver, wake.clone(), events)?;
            Link::Thread { commands, wake, thread }
        } else {
            start_process(id, &options, report)?
        };
        Ok(Self(Some(link)))
    }

    /// If this fails, the player has ended, which it reports itself.
    pub fn send(&self, command: Command) {
        match &self.0 {
            Some(Link::Thread { commands, wake, .. }) => {
                let _ = commands.send(command);
                wake.signal();
            }
            Some(Link::Process { input, .. }) => {
                let _ = say(input, &command);
            }
            None => {}
        }
    }

    /// Stops the player. The thread ends when the player has.
    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        self.end()
    }

    fn end(&mut self) -> Option<JoinHandle<()>> {
        match self.0.take()? {
            Link::Thread { commands, wake, thread } => {
                drop(commands);
                wake.signal();
                Some(thread)
            }
            Link::Process { process, input } => {
                drop(input);
                Some(std::thread::spawn(move || wait_for(process)))
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.end();
    }
}

fn start_process(
    id: u64,
    options: &Options,
    report: impl Fn(u64, Event) + Send + 'static,
) -> Result<Link> {
    let mut process = Program::new(std::env::current_exe()?)
        .arg(FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("the player could not be started")?;
    end_with_app(&process);
    let input = process.stdin.take().context("no input")?;
    let output = process.stdout.take().context("no output")?;
    let _ = say(&input, options);
    std::thread::spawn(move || {
        let mut has_failed = false;
        for answer in listen::<Answer>(output) {
            match answer {
                Answer::Log(text) => log::write(&text),
                Answer::Event(event) => {
                    has_failed |= matches!(event, Event::Failed { .. });
                    report(id, event);
                }
            }
        }
        // Nobody listens to this any more if the app stopped the player itself.
        if !has_failed {
            report(id, Event::Crashed);
        }
    });
    Ok(Link::Process { process, input })
}

fn wait_for(mut process: Child) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        match process.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Ok(Some(status)) if !status.success() => {
                return log::write(&format!("a player ended with {status}"));
            }
            _ => return,
        }
    }
    log::write("a player did not stop, so it was ended");
    let _ = process.kill();
    let _ = process.wait();
}

fn say(mut to: impl Write, message: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    // In one go, so that lines of several threads do not get mixed up.
    to.write_all(&line)?;
    Ok(to.flush()?)
}

/// Ends when the other side does, or says something that makes no sense.
fn listen<T: DeserializeOwned>(from: impl std::io::Read) -> impl Iterator<Item = T> {
    let lines = BufReader::new(from).lines().map_while(Result::ok);
    lines.map_while(|line| serde_json::from_str(&line).ok())
}

/// The other side: plays one wallpaper until the app stops it.
pub fn play() -> Result<()> {
    log::forward(|text| {
        let _ = say(std::io::stdout().lock(), &Answer::Log(text.into()));
    });
    let mut input = BufReader::new(std::io::stdin());
    let mut first = String::new();
    input.read_line(&mut first)?;
    let options = serde_json::from_str(&first)?;
    let wake = Arc::new(Wake::new()?);
    let (commands, receiver) = channel();
    let thread = player::spawn(options, receiver, wake.clone(), |event| {
        let _ = say(std::io::stdout().lock(), &Answer::Event(event));
    })?;
    std::thread::spawn(move || {
        for command in listen::<Command>(input) {
            let _ = commands.send(command);
            wake.signal();
        }
        drop(commands);
        wake.signal();
    });
    let _ = thread.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Look, coverage::Rect, desktop::Monitor};

    #[test]
    fn everything_survives_the_trip() {
        let rect = Rect { left: -1920, top: 0, right: 0, bottom: 1080 };
        let monitor = Monitor { id: "m\u{e9}".into(), number: 2, rect, work: rect, refresh: 144 };
        let look =
            Look { controls: [("Speed".into(), [0.1, 2.0, 0.0, 1.0])].into(), ..Look::default() };
        let options = Options {
            path: "C:\\M\u{fc}sik\\a \"b\"\u{1f3b5}.mp4".into(),
            monitor,
            look: look.clone(),
            audible: true,
            shader_fps: 30,
            shader_divisor: 2,
        };
        let mut sent = Vec::new();
        say(&mut sent, &options).unwrap();
        let back: Options = listen(&sent[..]).next().unwrap();
        assert_eq!((back.path, back.monitor), (options.path, options.monitor));
        assert_eq!((back.look, back.audible), (options.look, true));

        let mut sent = Vec::new();
        for command in [Command::Play(false), Command::Volume(40), Command::Controls(look.controls)]
        {
            say(&mut sent, &command).unwrap();
        }
        let back: Vec<Command> = listen(&sent[..]).collect();
        assert!(matches!(
            &back[..],
            [Command::Play(false), Command::Volume(40), Command::Controls(_)]
        ));
    }

    #[test]
    fn half_a_line_of_a_player_that_crashed_is_ignored() {
        let mut sent = Vec::new();
        say(&mut sent, &Answer::Event(Event::Ready(7))).unwrap();
        sent.extend(b"{\"Event\":{\"Fai");
        let answers: Vec<Answer> = listen(&sent[..]).collect();
        assert!(matches!(answers[..], [Answer::Event(Event::Ready(7))]));
    }
}
