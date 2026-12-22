use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Error, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use windows::{
    Win32::{
        Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW},
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::HSTRING,
};

use crate::{builtin, fit::Fit};

/// Settings of a single wallpaper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub fit: Fit,
    /// Between 0 and 100. Only heard when `Config::sound` is on.
    pub volume: u8,
    /// In percent.
    pub speed: u16,
    /// Instead of the general shader settings.
    pub shader_fps: Option<u32>,
    pub shader_divisor: Option<u32>,
    /// Changed `#iUniform` values, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub controls: BTreeMap<String, [f32; 4]>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            fit: Fit::Fill,
            volume: 100,
            speed: 100,
            shader_fps: None,
            shader_divisor: None,
            controls: BTreeMap::new(),
        }
    }
}

impl Look {
    pub fn speed(&self) -> f64 {
        self.speed.clamp(10, 400) as f64 / 100.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Wallpaper per monitor, keyed by `Monitor::id`. `None` means "no wallpaper".
    pub monitors: BTreeMap<String, Option<PathBuf>>,
    /// Used by monitors that have no entry of their own.
    pub default: Option<PathBuf>,
    /// Settings of wallpapers that differ from the usual ones.
    pub looks: BTreeMap<PathBuf, Look>,
    /// Crashed the app. Not started again until the user picks them.
    pub blocked: BTreeSet<PathBuf>,
    pub sound: bool,
    pub paused: bool,
    pub pause_when_covered: bool,
    pub pause_on_battery: bool,
    /// Stops the slideshow of Windows while a wallpaper covers it.
    pub hold_slideshow: bool,
    /// Pauses while one of these programs runs, such as `game.exe`.
    pub pause_for: Vec<String>,
    pub shader_fps: u32,
    /// Shaders render at the monitor resolution divided by this.
    pub shader_divisor: u32,
    /// Built-in wallpapers that were put in the library before. Those that are gone now were
    /// deleted by the user.
    pub given: BTreeSet<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            monitors: BTreeMap::new(),
            default: None,
            looks: BTreeMap::new(),
            blocked: BTreeSet::new(),
            sound: false,
            paused: false,
            pause_when_covered: true,
            pause_on_battery: false,
            hold_slideshow: true,
            pause_for: Vec::new(),
            shader_fps: 30,
            shader_divisor: 2,
            given: builtin::first_given(),
        }
    }
}

/// `BACKDRIFT_DIR` overrides the location, for testing.
pub fn data_dir() -> PathBuf {
    std::env::var_os("BACKDRIFT_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("backdrift")
    })
}

/// The name of a window or lock. A copy that is being tested has its own, so that it does not
/// talk to the app that the user runs.
pub fn shared_name(name: &str) -> HSTRING {
    let suffix = if std::env::var_os("BACKDRIFT_DIR").is_some() { " test" } else { "" };
    HSTRING::from(format!("{name}{suffix}"))
}

/// `Videos\Backdrift`: easy to find, and unlike Documents and Pictures it is usually not copied to
/// OneDrive, where large videos would fill up the storage.
pub fn library_dir() -> PathBuf {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    let choose = || {
        let hidden = data_dir().join("wallpapers");
        if std::env::var_os("BACKDRIFT_DIR").is_some() {
            return hidden;
        }
        // Windows can be set to keep unknown programs out of the folders of the user.
        videos().map(|videos| videos.join("Backdrift")).filter(|f| can_write(f)).unwrap_or(hidden)
    };
    FOLDER.get_or_init(choose).clone()
}

fn videos() -> Option<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).ok()?;
        let path = text.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(text.0 as _));
        path
    }
}

fn can_write(folder: &Path) -> bool {
    let test = folder.join(format!(".test-{}", std::process::id()));
    let result = fs::create_dir_all(folder).and_then(|()| fs::write(&test, ""));
    let _ = fs::remove_file(test);
    result.is_ok()
}

/// Only shaders consist of several files. `Trip.2024.mp4` has nothing to do with `Trip.mp4`.
fn has_parts(path: &Path) -> bool {
    crate::player::Kind::of(path) == Some(crate::player::Kind::Shader)
}

/// Whether this file is a part of a wallpaper, such as `Rain.water.glsl` next to `Rain.glsl`.
pub fn is_part(path: &Path) -> bool {
    if !has_parts(path) {
        return false;
    }
    let stem = path.file_stem().map(Path::new);
    let owner = stem.and_then(|stem| Some((stem.file_stem()?, stem.extension()?)));
    owner.is_some_and(|(owner, _)| {
        let extension = path.extension().unwrap_or_default();
        path.with_file_name(owner).with_added_extension(extension).is_file()
    })
}

/// The files that belong to a wallpaper, such as `Rain.water.glsl` for `Rain.glsl`.
pub fn parts(path: &Path) -> Vec<PathBuf> {
    if !has_parts(path) {
        return Vec::new();
    }
    let (Some(folder), Some(name)) = (path.parent(), path.file_stem()) else { return Vec::new() };
    let belongs = |file: &PathBuf| {
        let stem = file.file_stem().map(Path::new);
        file.extension() == path.extension()
            && stem.is_some_and(|stem| stem.extension().is_some() && stem.file_stem() == Some(name))
    };
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    files.filter(belongs).collect()
}

/// Playable files and playlists in the library folder, sorted by name.
pub fn library() -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(library_dir())
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            crate::player::Kind::of(path).is_some() || crate::playlist::is_playlist(path)
        })
        .filter(|path| !is_part(path))
        .collect();
    files.sort_by_key(|path| path.file_name().map(|name| name.to_ascii_lowercase()));
    files
}

/// Replaces a file in one step, so that a crash never leaves half of it behind.
pub fn write_safely(path: &Path, content: &[u8]) -> Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(content)?;
    // Without this, a power cut could leave an empty file behind.
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)?;
    Ok(())
}

/// Moves a file, unless there already is one with the new name.
pub fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let (from, to) = (HSTRING::from(from), HSTRING::from(to));
    unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }.map_err(|_| Error::last_os_error())
}

/// Reads settings. The second part is something to tell the user: a damaged file is set aside, so
/// that saving does not replace it.
pub fn read_settings<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Option<String>)> {
    let start = Instant::now();
    let bytes = loop {
        match fs::read(path) {
            Ok(bytes) => break bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok((T::default(), None)),
            // Another program may be looking at it for a moment.
            Err(_) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("could not read {}", path.display()));
            }
        }
    };
    match serde_json::from_slice(without_mark(&bytes)) {
        Ok(settings) => Ok((settings, None)),
        Err(error) => {
            crate::log::write(&format!("{} is damaged: {error}", path.display()));
            let aside = set_aside(path)?;
            let name = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
            let text = format!(
                "{} was damaged, so Backdrift starts without it. The old file is now {}.",
                name(path),
                name(&aside)
            );
            Ok((T::default(), Some(text)))
        }
    }
}

/// Some editors put a mark at the start of a file.
pub fn without_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Renames a damaged file, without replacing one that was damaged earlier.
fn set_aside(path: &Path) -> Result<PathBuf> {
    for number in 1..1000 {
        let end = if number == 1 { "damaged.json".into() } else { format!("damaged{number}.json") };
        let aside = path.with_extension(end);
        match move_new(path, &aside) {
            Ok(()) => return Ok(aside),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("could not set the damaged file aside"),
        }
    }
    anyhow::bail!("there are too many damaged files")
}

/// Marks a preview as used, so that it is not cleaned up. At most once a day.
pub fn mark_used(path: &Path) {
    let day = Duration::from_secs(24 * 3600);
    let age = path.metadata().and_then(|file| file.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_some_and(|age| age > day)
        && let Ok(file) = File::options().write(true).open(path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// The library used to be a hidden folder. Moves the files out of there, and lets the settings
/// and playlists point to their new places.
fn move_library(folder: &Path, old: &Path, new: &Path) {
    let mut moved = BTreeMap::new();
    for from in fs::read_dir(old).into_iter().flatten().flatten().map(|entry| entry.path()) {
        let to = new.join(from.file_name().unwrap_or_default());
        // Files can only be renamed on the same drive.
        let copy = || fs::copy(&from, &to).and_then(|_| fs::remove_file(&from));
        if !from.is_file() || to.exists() {
            continue;
        }
        match fs::rename(&from, &to).or_else(|_| copy()) {
            Ok(()) => {
                moved.insert(from, to);
            }
            Err(error) => crate::log::write(&format!("{} stays: {error}", from.display())),
        }
    }
    let _ = fs::remove_dir(old);
    if moved.is_empty() {
        return;
    }
    crate::log::write(&format!("moved {} files to {}", moved.len(), new.display()));
    let place = |path: &mut PathBuf| {
        if let Some(to) = moved.get(path) {
            path.clone_from(to);
        }
    };
    for file in moved.values().filter(|file| crate::playlist::is_playlist(file)) {
        if let Ok(mut playlist) = crate::playlist::Playlist::load(file) {
            playlist.items.iter_mut().for_each(|item| place(&mut item.path));
            let _ = playlist.save(file);
        }
    }
    let Ok(text) = fs::read(folder.join("config.json")) else { return };
    let Ok(mut config) = serde_json::from_slice::<Config>(&text) else { return };
    config.default.iter_mut().for_each(place);
    config.monitors.values_mut().flatten().for_each(place);
    config.looks = std::mem::take(&mut config.looks)
        .into_iter()
        .map(|(mut path, look)| {
            place(&mut path);
            (path, look)
        })
        .collect();
    let _ = config.save_to(folder);
}

impl Config {
    /// Loads the settings, and possibly something to tell the user.
    pub fn load() -> Result<(Self, Option<String>)> {
        let (folder, library) = (data_dir(), library_dir());
        let old = folder.join("wallpapers");
        if old != library && old.is_dir() {
            move_library(&folder, &old, &library);
        }
        Self::load_from(&folder, &library)
    }

    fn load_from(folder: &Path, library: &Path) -> Result<(Self, Option<String>)> {
        let path = folder.join("config.json");
        let notice = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(without_mark(&bytes)) {
                Ok(config) => {
                    return Ok((Self::with_new_wallpapers(config, folder, library), None));
                }
                Err(error) => {
                    crate::log::write(&format!("{} is damaged: {error}", path.display()));
                    let aside = set_aside(&path)?;
                    format!(
                        "The settings file was damaged, so Backdrift started with new \
                             settings. The old file is now {}.",
                        aside.file_name().unwrap_or_default().display()
                    )
                }
            },
            Err(error) if error.kind() == ErrorKind::NotFound => {
                "Backdrift is running. Click its icon next to the clock to change the wallpaper."
                    .into()
            }
            Err(error) => {
                return Err(error).with_context(|| format!("could not read {}", path.display()));
            }
        };
        fs::create_dir_all(folder)?;
        fs::create_dir_all(library)?;
        let mut given = BTreeSet::new();
        builtin::add_new(library, &mut given)?;
        let config = Self { default: Some(builtin::first(library)), given, ..Self::default() };
        config.save_to(folder)?;
        Ok((config, Some(notice)))
    }

    /// Adds the built-in wallpapers that this version of the app has for the first time.
    fn with_new_wallpapers(mut self, folder: &Path, library: &Path) -> Self {
        match builtin::add_new(library, &mut self.given) {
            Ok(false) => {}
            Ok(true) => {
                let _ = self.save_to(folder);
            }
            Err(error) => crate::log::write(&format!("new wallpapers are not added: {error:#}")),
        }
        self
    }

    /// The settings as they are now, without repairing or creating anything.
    pub fn peek() -> Option<Self> {
        let bytes = fs::read(data_dir().join("config.json")).ok()?;
        serde_json::from_slice(without_mark(&bytes)).ok()
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&data_dir()).context("could not save the settings")
    }

    fn save_to(&self, folder: &Path) -> Result<()> {
        write_safely(&folder.join("config.json"), serde_json::to_string_pretty(self)?.as_bytes())
    }

    pub fn look(&self, path: &Path) -> Look {
        self.looks.get(path).cloned().unwrap_or_default()
    }

    pub fn set_look(&mut self, path: &Path, look: Look) {
        if look == Look::default() {
            self.looks.remove(path);
        } else {
            self.looks.insert(path.into(), look);
        }
    }

    pub fn wallpaper(&self, monitor: &str) -> Option<PathBuf> {
        self.monitors.get(monitor).cloned().unwrap_or_else(|| self.default.clone())
    }
}

/// An empty folder for one test.
#[cfg(test)]
pub fn test_dir(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("backdrift-test-{name}"));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shaders_have_parts() {
        let folder = test_dir("only-shaders");
        for name in ["Trip.mp4", "Trip.2024.mp4", "Rain.glsl", "Rain.water.glsl"] {
            fs::write(folder.join(name), "").unwrap();
        }
        assert!(!is_part(&folder.join("Trip.2024.mp4")));
        assert!(parts(&folder.join("Trip.mp4")).is_empty());
        assert!(is_part(&folder.join("Rain.water.glsl")));
        assert_eq!(parts(&folder.join("Rain.glsl")), [folder.join("Rain.water.glsl")]);
    }

    #[test]
    fn damaged_settings_are_kept_aside() {
        let path = test_dir("aside").join("library.json");
        let read = || read_settings::<Vec<u32>>(&path).unwrap();
        assert_eq!(read(), (Vec::new(), None), "there is no file yet");
        fs::write(&path, b"\xEF\xBB\xBF[1, 2]").unwrap();
        assert_eq!(read(), (vec![1, 2], None), "an editor may add a mark");
        for (content, kept) in [("[1, ", "library.damaged.json"), ("[2, ", "library.damaged2.json")]
        {
            fs::write(&path, content).unwrap();
            let (value, notice) = read();
            assert!(value.is_empty() && notice.unwrap().contains(kept));
            assert_eq!(fs::read_to_string(path.with_file_name(kept)).unwrap(), content);
            assert!(!path.exists());
        }
    }

    #[test]
    fn the_library_moves_with_its_settings() {
        let folder = test_dir("moves");
        let (old, new) = (folder.join("wallpapers"), folder.join("new"));
        let (mut config, _) = Config::load_from(&folder, &old).unwrap();
        config.looks.insert(old.join("Silk.glsl"), Look { speed: 200, ..Look::default() });
        config.save_to(&folder).unwrap();
        let item = crate::playlist::Item { path: old.join("Dunes.glsl"), from: None };
        let list = crate::playlist::Playlist { items: vec![item], ..Default::default() };
        list.save(&old.join("Mine.playlist")).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("Pulse.glsl"), "mine").unwrap();

        move_library(&folder, &old, &new);
        let config = Config::load_from(&folder, &new).unwrap().0;
        assert_eq!(config.default, Some(new.join("Aurora.glsl")));
        assert_eq!(config.looks[&new.join("Silk.glsl")].speed, 200);
        let list = crate::playlist::Playlist::load(&new.join("Mine.playlist")).unwrap();
        assert_eq!(list.items[0].path, new.join("Dunes.glsl"));
        // Nothing is overwritten.
        assert_eq!(fs::read(new.join("Pulse.glsl")).unwrap(), b"mine");
        assert!(old.join("Pulse.glsl").is_file());
    }

    #[test]
    fn parts_belong_to_their_wallpaper() {
        let folder = test_dir("parts");
        for name in ["Rain.glsl", "Rain.water.glsl", "Rain.old.mp4", "Rainy.glsl", "Snow.a.glsl"] {
            fs::write(folder.join(name), "").unwrap();
        }
        assert_eq!(parts(&folder.join("Rain.glsl")), [folder.join("Rain.water.glsl")]);
        assert!(is_part(&folder.join("Rain.water.glsl")) && !is_part(&folder.join("Snow.a.glsl")));
    }

    #[test]
    fn missing_fields_use_defaults() {
        let config: Config = serde_json::from_str(r#"{"sound": true}"#).unwrap();
        assert_eq!(config, Config { sound: true, ..Config::default() });
    }

    #[test]
    fn monitor_can_opt_out_of_the_default() {
        let mut config = Config { default: Some("a.mp4".into()), ..Config::default() };
        config.monitors.insert("one".into(), None);
        assert_eq!(config.wallpaper("one"), None);
        assert_eq!(config.wallpaper("two"), Some("a.mp4".into()));
    }

    #[test]
    fn first_run_installs_examples_and_says_hello() {
        let folder = test_dir("first-run");
        let (config, notice) = Config::load_from(&folder, &folder.join("wallpapers")).unwrap();
        assert!(config.default.unwrap().is_file());
        assert!(notice.unwrap().contains("is running"));
        assert!(
            Config::load_from(&folder, &folder.join("wallpapers")).unwrap().1.is_none(),
            "only once"
        );
    }

    #[test]
    fn saved_settings_come_back() {
        let folder = test_dir("round-trip");
        let config = Config { sound: true, blocked: ["x.glsl".into()].into(), ..Config::default() };
        config.save_to(&folder).unwrap();
        let mut loaded = Config::load_from(&folder, &folder.join("wallpapers")).unwrap().0;
        loaded.given.clone_from(&config.given);
        assert_eq!(loaded, config);
    }

    #[test]
    fn byte_order_mark_is_accepted() {
        let folder = test_dir("bom");
        fs::write(folder.join("config.json"), "\u{feff}{\"sound\": true}").unwrap();
        let (config, notice) = Config::load_from(&folder, &folder.join("wallpapers")).unwrap();
        assert!(config.sound && notice.is_none());
    }

    #[test]
    fn damaged_settings_are_set_aside() {
        for (index, text) in ["", "{ \"sound\": tru", "{\"shader_fps\": -1}"].iter().enumerate() {
            let folder = test_dir(&format!("damaged-{index}"));
            fs::write(folder.join("config.json"), text).unwrap();
            let (config, notice) = Config::load_from(&folder, &folder.join("wallpapers")).unwrap();
            assert!(config.default.is_some());
            assert!(notice.unwrap().contains("damaged"));
            assert_eq!(fs::read_to_string(folder.join("config.damaged.json")).unwrap(), *text);
        }
    }

    #[test]
    fn only_unusual_looks_are_stored() {
        let mut config = Config::default();
        let quiet = Look { volume: 20, ..Look::default() };
        config.set_look(Path::new("a.mp4"), quiet.clone());
        assert_eq!(config.look(Path::new("a.mp4")), quiet);
        config.set_look(Path::new("a.mp4"), Look::default());
        assert!(config.looks.is_empty());
    }

    #[test]
    fn speed_stays_within_reason() {
        assert_eq!(Look { speed: 0, ..Look::default() }.speed(), 0.1);
        assert_eq!(Look { speed: 150, ..Look::default() }.speed(), 1.5);
    }
}
