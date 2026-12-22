//! Makes previews in the background and keeps them on disk. Each one is drawn by a separate
//! process, so that a broken file or a runaway shader cannot take this window with it.

use std::{
    collections::{HashMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use backdrift::{config, log, picture};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use windows::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx},
        Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
    },
};

const WORKERS: usize = 2;
const TIME_LIMIT: Duration = Duration::from_secs(20);

/// Raised when previews are made in another way, so that old ones are made again.
const VERSION: u32 = 2;

pub enum Preview {
    Loading,
    Ready(TextureHandle),
    Failed,
}

/// Each takes half a megabyte, so with more than this the ones out of sight are forgotten.
const MOST_READY: usize = 300;
/// More than fit on a large screen. Anything above that was scrolled past.
const MOST_WANTED: usize = 400;

pub struct Previews {
    /// With the last time they were on screen.
    known: HashMap<PathBuf, (Preview, u64)>,
    wanted: Arc<(Mutex<VecDeque<PathBuf>>, Condvar)>,
    done: Receiver<(PathBuf, Option<ColorImage>)>,
}

impl Previews {
    pub fn new(context: &Context) -> Self {
        let wanted: Arc<(Mutex<VecDeque<PathBuf>>, Condvar)> = Arc::default();
        let (finished, done) = channel();
        for _ in 0..WORKERS {
            let (wanted, finished, context) = (wanted.clone(), finished.clone(), context.clone());
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                loop {
                    let (queue, news) = &*wanted;
                    let Ok(queue) = queue.lock() else { break };
                    let Ok(mut queue) = news.wait_while(queue, |queue| queue.is_empty()) else {
                        break;
                    };
                    // The newest is the most likely to still be on screen.
                    let Some(path) = queue.pop_back() else { continue };
                    drop(queue);
                    let image = load(&path);
                    if let Err(error) = &image {
                        log::write(&format!("no preview of {}: {error:#}", path.display()));
                    }
                    let image = image.ok();
                    if finished.send((path, image)).is_err() {
                        break;
                    }
                    context.request_repaint();
                }
            });
        }
        Self { known: HashMap::new(), wanted, done }
    }

    /// Makes a new preview next time, because the file changed.
    pub fn forget(&mut self, path: &Path) {
        self.known.remove(path);
    }

    /// Only ask for what is on screen, because the first request starts the work.
    pub fn get(&mut self, context: &Context, path: &Path) -> &Preview {
        let now = context.cumulative_pass_nr();
        for (path, image) in self.done.try_iter() {
            let preview = image.map_or(Preview::Failed, |image| {
                let name = path.to_string_lossy();
                Preview::Ready(context.load_texture(name, image, TextureOptions::LINEAR))
            });
            self.known.insert(path, (preview, now));
        }
        if self.known.len() > MOST_READY {
            let seen = |last: u64| last + 1 >= now;
            self.known
                .retain(|_, (preview, last)| !matches!(preview, Preview::Ready(_)) || seen(*last));
        }
        if !self.known.contains_key(path) {
            let (queue, news) = &*self.wanted;
            if let Ok(mut queue) = queue.lock() {
                queue.push_back(path.to_path_buf());
                if queue.len() > MOST_WANTED
                    && let Some(old) = queue.pop_front()
                {
                    self.known.remove(&old);
                }
                news.notify_one();
            }
        }
        let known = self.known.entry(path.to_path_buf()).or_insert((Preview::Loading, now));
        known.1 = now;
        &known.0
    }
}

fn load(path: &Path) -> Result<ColorImage> {
    let details = path.metadata()?;
    // Reading a file that is only in the cloud would download it.
    if details.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 != 0 {
        bail!("not on this PC");
    }
    // Changes with the file, so that an edited shader gets a new preview.
    let mut hasher = DefaultHasher::new();
    (VERSION, path, details.len(), details.modified().ok()).hash(&mut hasher);
    let folder = config::data_dir().join("previews");
    let file = folder.join(format!("{:016x}.jpg", hasher.finish()));
    config::mark_used(&file);
    if !file.is_file() {
        std::fs::create_dir_all(&folder)?;
        make(path, &file)?;
    }
    let (size, pixels) = picture::read_rgba(&file)?;
    Ok(ColorImage::from_rgba_unmultiplied([size.0 as usize, size.1 as usize], &pixels))
}

fn make(path: &Path, file: &Path) -> Result<()> {
    let unfinished = file.with_extension("tmp");
    let mut process = Command::new(std::env::current_exe()?)
        .arg("--preview")
        .args([path, &unfinished])
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0)
        .spawn()?;
    let start = Instant::now();
    while process.try_wait()?.is_none() {
        if start.elapsed() > TIME_LIMIT {
            let _ = process.kill();
            let _ = process.wait();
            bail!("took too long");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if !process.wait()?.success() {
        let _ = std::fs::remove_file(&unfinished);
        let mut reason = String::new();
        if let Some(text) = &mut process.stderr {
            let _ = text.take(1000).read_to_string(&mut reason);
        }
        bail!("{}", if reason.is_empty() { "the program stopped" } else { reason.trim() });
    }
    std::fs::rename(unfinished, file).context("could not save the preview")
}
