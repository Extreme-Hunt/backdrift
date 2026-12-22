//! Looks for wallpapers in the background, because folders can be large or on a slow drive.

use std::{
    collections::{BTreeMap, HashSet},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use backdrift::{config, player::Kind};
use eframe::egui::Context;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

use crate::files::{self, Added, Entry};

/// More than anyone can look through. Somebody may add a whole drive by accident.
const MOST_FILES: usize = 5000;
const MOST_LEVELS: usize = 8;

#[derive(Default)]
pub struct Found {
    pub entries: Vec<Entry>,
    /// How many wallpapers are in each folder that the user added.
    pub folders: BTreeMap<PathBuf, usize>,
    /// Those that are not there now.
    pub gone: HashSet<PathBuf>,
    pub too_many: bool,
}

pub struct Scanner {
    jobs: Sender<(Added, Vec<PathBuf>)>,
    done: Receiver<(Found, Duration)>,
    busy: bool,
    /// Something changed while it was busy.
    outdated: bool,
    /// Rests much longer than it works, so that big folders do not keep the PC busy.
    rest_until: Instant,
}

impl Scanner {
    pub fn new(context: &Context) -> Self {
        let (jobs, queue) = channel::<(Added, Vec<PathBuf>)>();
        let (finished, done) = channel();
        let context = context.clone();
        std::thread::spawn(move || {
            for (added, showing) in queue {
                let start = Instant::now();
                let found = find(&added, &showing, MOST_FILES);
                if finished.send((found, start.elapsed())).is_err() {
                    break;
                }
                context.request_repaint();
            }
        });
        Self { jobs, done, busy: false, outdated: false, rest_until: Instant::now() }
    }

    /// `changed`: look right away, instead of when it is time again.
    pub fn look(&mut self, added: &Added, showing: Vec<PathBuf>, changed: bool) {
        if self.busy {
            self.outdated |= changed;
        } else if changed || self.outdated || Instant::now() >= self.rest_until {
            self.busy = self.jobs.send((added.clone(), showing)).is_ok();
            self.outdated = false;
        }
    }

    pub fn take(&mut self) -> Option<Found> {
        let (found, time) = self.done.try_recv().ok()?;
        self.busy = false;
        self.rest_until = Instant::now() + time * 60;
        Some(found)
    }

    /// Look again soon.
    pub fn outdate(&mut self) {
        self.outdated = true;
    }

    pub fn is_outdated(&self) -> bool {
        self.outdated && !self.busy
    }
}

fn find(added: &Added, showing: &[PathBuf], limit: usize) -> Found {
    let mut found = Found::default();
    let mut files = config::library();
    for folder in &added.folders {
        let before = files.len();
        if !folder.is_dir() {
            found.gone.insert(folder.clone());
        }
        found.too_many |= !search(folder, 0, limit, &mut files);
        found.folders.insert(folder.clone(), files.len() - before);
    }
    files.extend(added.files.iter().chain(showing).cloned());
    let mut known = HashSet::new();
    files.retain(|file| known.insert(file.clone()));
    found.entries = files::entries(files);
    found
}

/// Adds the wallpapers in a folder and the folders inside it. False if there are too many.
fn search(folder: &Path, level: usize, limit: usize, files: &mut Vec<PathBuf>) -> bool {
    // Our own previews are pictures too.
    if folder.starts_with(config::data_dir()) && !folder.starts_with(config::library_dir()) {
        return true;
    }
    // A web wallpaper: everything else in its folder belongs to it.
    let page = folder.join("index.html");
    if level > 0 && page.is_file() {
        files.push(page);
        return true;
    }
    let Ok(contents) = std::fs::read_dir(folder) else { return true };
    let mut folders = Vec::new();
    for item in contents.flatten() {
        let Ok(details) = item.metadata() else { continue };
        let hidden = FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0;
        // Links could lead back to where we came from.
        let name = item.file_name();
        if name.as_encoded_bytes().starts_with(b".")
            || details.file_attributes() & hidden != 0
            || details.is_symlink()
        {
            continue;
        }
        let path = item.path();
        if details.is_dir() {
            folders.push(path);
        } else if Kind::of(&path).is_some() && !config::is_part(&path) {
            if files.len() >= limit {
                return false;
            }
            files.push(path);
        }
    }
    level >= MOST_LEVELS || folders.iter().all(|folder| search(folder, level + 1, limit, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("backdrift-scan-{}-{name}", std::process::id()));
        for file in files {
            let file = folder.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        folder
    }

    fn names(folder: &Path, limit: usize) -> (Vec<String>, bool) {
        let mut files = Vec::new();
        let complete = search(folder, 0, limit, &mut files);
        let name = |file: &PathBuf| {
            file.strip_prefix(folder).unwrap().to_string_lossy().replace('\\', "/")
        };
        let mut names: Vec<_> = files.iter().map(name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(folder);
        (names, complete)
    }

    #[test]
    fn folders_inside_are_searched_and_pages_count_once() {
        let folder = folder(
            "inside",
            &[
                "a.mp4",
                "notes.txt",
                "deep/er/b.png",
                "page/index.html",
                "page/img/c.png",
                "Rain.glsl",
                "Rain.water.glsl",
            ],
        );
        let (names, complete) = names(&folder, 100);
        assert_eq!(names, ["Rain.glsl", "a.mp4", "deep/er/b.png", "page/index.html"]);
        assert!(complete);
    }

    #[test]
    fn huge_folders_are_cut_off() {
        let folder = folder("huge", &["1.png", "2.png", "3.png", "x/4.png"]);
        let (names, complete) = names(&folder, 3);
        assert_eq!((names.len(), complete), (3, false));
    }
}
