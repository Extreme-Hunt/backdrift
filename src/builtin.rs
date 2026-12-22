//! The wallpapers that come with Backdrift. They are copied into the library, where people can
//! change and delete them like any other.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::config;

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("../assets/wallpapers/", $name)))),*]
    };
}

/// The first one is what people see when they start Backdrift for the first time.
const FILES: [(&str, &str); 17] = files![
    "Aurora.glsl",
    "Dunes.glsl",
    "Pulse.glsl",
    "Ripples.glsl",
    "Ripples.water.glsl",
    "Silk.glsl",
    "Castle Meadow.glsl",
    "Contours.glsl",
    "Deep Field.glsl",
    "Molten Halls.glsl",
    "Night Drive.glsl",
    "Rune Circle.glsl",
    "Slow Lamp.glsl",
    "Woodland Camp.glsl",
    "Pixel Keep.glsl",
    "Summer Kingdom.glsl",
    "Wizard's Isle.glsl",
];

/// How many of them already existed before settings kept track.
const FIRST: usize = 6;

pub fn first_given() -> BTreeSet<String> {
    FILES[..FIRST].iter().map(|(name, _)| name.to_string()).collect()
}

pub fn first(library: &Path) -> PathBuf {
    library.join(FILES[0].0)
}

pub fn is_builtin(path: &Path) -> bool {
    path.parent() == Some(&config::library_dir())
        && FILES.iter().any(|(name, _)| path.file_name() == Some(name.as_ref()))
}

/// Copies those that were never in the library before. Returns whether there were any.
pub fn add_new(library: &Path, given: &mut BTreeSet<String>) -> Result<bool> {
    let before = given.len();
    for (name, source) in FILES {
        if !given.contains(name) {
            write(library, name, source)?;
            given.insert(name.into());
        }
    }
    Ok(given.len() != before)
}

/// The files that the user deleted.
fn missing(library: &Path) -> impl Iterator<Item = (&'static str, &'static str)> {
    FILES.into_iter().filter(move |(name, _)| !library.join(name).exists())
}

/// How many wallpapers `restore` would bring back.
pub fn count_missing(library: &Path) -> usize {
    // A wallpaper of which only a part is gone counts too.
    missing(library).map(|(name, _)| owner(name)).collect::<BTreeSet<_>>().len()
}

/// `Ripples` for `Ripples.water.glsl`.
fn owner(name: &str) -> &str {
    name.split('.').next().unwrap_or_default()
}

/// Brings back what was deleted: everything, or a single wallpaper. Files that are still there may
/// have been changed, so they stay.
pub fn restore(library: &Path, only: Option<&Path>) -> Result<()> {
    let only = only.and_then(Path::file_name).and_then(|name| name.to_str()).map(owner);
    missing(library)
        .filter(|(name, _)| only.is_none_or(|only| only == owner(name)))
        .try_for_each(|(name, source)| write(library, name, source))
}

fn write(library: &Path, name: &str, source: &str) -> Result<()> {
    let file = library.join(name);
    if file.exists() {
        return Ok(());
    }
    fs::create_dir_all(library)?;
    config::write_safely(&file, source.as_bytes())
        .with_context(|| format!("could not write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_listed() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/wallpapers");
        let names = fs::read_dir(folder).unwrap().map(|file| file.unwrap().file_name());
        let names: BTreeSet<_> = names.map(|name| name.into_string().unwrap()).collect();
        assert_eq!(names, FILES.iter().map(|(name, _)| name.to_string()).collect());
    }

    #[test]
    fn new_ones_come_once_and_deleted_ones_only_on_request() {
        let library = config::test_dir("builtin");
        let mut given = first_given();
        assert!(add_new(&library, &mut given).unwrap());
        assert!(library.join("Contours.glsl").is_file() && !library.join("Silk.glsl").exists());
        assert!(!add_new(&library, &mut given).unwrap());
        assert_eq!(count_missing(&library), FIRST - 1, "Ripples has two files");

        fs::write(library.join("Contours.glsl"), "changed").unwrap();
        fs::remove_file(library.join("Rune Circle.glsl")).unwrap();
        assert!(!add_new(&library, &mut given).unwrap());
        assert!(!library.join("Rune Circle.glsl").exists());
        restore(&library, Some(Path::new("Ripples.glsl"))).unwrap();
        assert!(library.join("Ripples.water.glsl").is_file());
        assert!(!library.join("Rune Circle.glsl").exists());
        restore(&library, None).unwrap();
        assert_eq!(count_missing(&library), 0);
        assert_eq!(fs::read(library.join("Contours.glsl")).unwrap(), b"changed");
    }
}
