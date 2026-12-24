//! A small log file in the data folder, for finding out what went wrong.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use windows::Win32::System::SystemInformation::GetLocalTime;

const LIMIT: u64 = 256 * 1024;

struct Log {
    path: PathBuf,
    file: File,
    size: u64,
}

enum Target {
    File(Log),
    /// A player passes its lines on to the app, which writes them down.
    Forward(fn(&str)),
}

static LOG: Mutex<Option<Target>> = Mutex::new(None);

impl Log {
    fn open(path: PathBuf) -> Option<Self> {
        let file = File::options().create(true).append(true).open(&path).ok()?;
        let size = file.metadata().map_or(0, |data| data.len());
        Some(Self { path, file, size })
    }

    /// A full log becomes `backdrift.old.log`, and a new one starts.
    fn write(&mut self, line: &str) {
        if self.size + line.len() as u64 > LIMIT {
            let _ = fs::rename(&self.path, self.path.with_extension("old.log"));
            // Without a new file, the old one goes on for a while.
            if let Some(new) = Self::open(self.path.clone()) {
                *self = new;
            }
        }
        if self.size < 2 * LIMIT && self.file.write_all(line.as_bytes()).is_ok() {
            self.size += line.len() as u64;
        }
    }
}

/// Starts logging to a file. Every program has its own.
pub fn open(path: &Path) {
    let _ = path.parent().map(fs::create_dir_all);
    set(Log::open(path.into()).map(Target::File));
}

/// Hands every line to someone else.
pub fn forward(to: fn(&str)) {
    set(Some(Target::Forward(to)));
}

fn set(target: Option<Target>) {
    if let Ok(mut log) = LOG.lock() {
        *log = target;
    }
    std::panic::set_hook(Box::new(|info| write(&format!("internal error: {info}"))));
}

pub fn write(text: &str) {
    let Ok(mut log) = LOG.lock() else { return };
    let log = match log.as_mut() {
        Some(Target::File(log)) => log,
        Some(Target::Forward(to)) => return to(text),
        None => return,
    };
    let time = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}\n",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        text.trim_end()
    );
    log.write(&line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_log_makes_room_for_what_happens_now() {
        let folder = std::env::temp_dir().join(format!("backdrift-log-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("test.log");
        let mut log = Log::open(path.clone()).unwrap();
        for number in 0..LIMIT / 50 {
            log.write(&format!("{number:0100}\n"));
        }
        log.write("the last line\n");
        assert!(fs::read_to_string(&path).unwrap().ends_with("the last line\n"));
        assert!(fs::metadata(&path).unwrap().len() <= LIMIT);
        assert!(folder.join("test.old.log").is_file());
        drop(log);
        let _ = fs::remove_dir_all(folder);
    }
}
