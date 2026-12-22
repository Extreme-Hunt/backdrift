//! Lists of wallpapers that take turns. A playlist is a small file next to the wallpapers.
//! Which one is up follows from the clock alone, so nothing has to be remembered.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const EXTENSION: &str = "playlist";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub items: Vec<Item>,
    /// Time per wallpaper. Not used when items have their own time of day.
    pub minutes: u32,
    pub shuffle: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    /// Minutes after midnight at which this wallpaper takes over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
}

impl Default for Playlist {
    fn default() -> Self {
        Self { items: Vec::new(), minutes: 30, shuffle: false }
    }
}

pub fn is_playlist(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

impl Playlist {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read(path)
            .with_context(|| format!("the playlist {} cannot be read", path.display()))?;
        serde_json::from_slice(text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text))
            .with_context(|| format!("the playlist {} is damaged", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::config::write_safely(path, serde_json::to_string_pretty(self)?.as_bytes())
            .context("could not save the playlist")
    }

    pub fn follows_the_day(&self) -> bool {
        self.items.iter().any(|item| item.from.is_some())
    }

    /// The wallpaper to show `minute` minutes after some midnight long ago, in local time.
    /// `skipped`: how many the user skipped by hand. `broken`: files that do not work.
    pub fn pick(&self, minute: u64, skipped: u64, broken: &BTreeSet<PathBuf>) -> Option<&Path> {
        let working = || self.items.iter().filter(|item| !broken.contains(&item.path));
        if self.follows_the_day() {
            let mut timed: Vec<_> =
                working().filter_map(|item| Some((item.from?, item.path.as_path()))).collect();
            timed.sort_by_key(|(from, _)| *from);
            let now = (minute % (24 * 60)) as u32;
            // Before the first one of the day, the last one of yesterday is still up.
            let started = timed.iter().filter(|(from, _)| *from <= now).count();
            let index = (started + timed.len()).checked_sub(1)? as u64 + skipped;
            return Some(timed.get((index % timed.len().max(1) as u64) as usize)?.1);
        }
        let paths: Vec<_> = working().map(|item| item.path.as_path()).collect();
        let count = paths.len() as u64;
        let turn = minute / self.minutes.max(1) as u64 + skipped;
        let place = turn.checked_rem(count)? as usize;
        Some(paths[if self.shuffle { order(paths.len(), turn / count)[place] } else { place }])
    }
}

/// A different order each round, without showing the same wallpaper twice in a row.
fn order(count: usize, round: u64) -> Vec<usize> {
    let shuffled = |round: u64| {
        let mut state = round.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut order: Vec<_> = (0..count).collect();
        for last in (1..count).rev() {
            state ^= state >> 30;
            state = state.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            state ^= state >> 27;
            order.swap(last, (state % (last as u64 + 1)) as usize);
        }
        order
    };
    let mut order = shuffled(round);
    // Only the first two ever change places, so with three or more the last one is known.
    if count > 2 && round > 0 && shuffled(round - 1).last() == order.first() {
        order.swap(0, 1);
    }
    if count == 2 { vec![0, 1] } else { order }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(count: usize) -> Playlist {
        let item = |i| Item { path: format!("{i}").into(), from: None };
        Playlist { items: (0..count).map(item).collect(), minutes: 10, shuffle: false }
    }

    fn pick(list: &Playlist, minute: u64, skipped: u64) -> String {
        list.pick(minute, skipped, &BTreeSet::new()).unwrap().display().to_string()
    }

    #[test]
    fn takes_turns() {
        let list = list(3);
        let shown: Vec<_> = [0, 9, 10, 20, 30].map(|minute| pick(&list, minute, 0)).into();
        assert_eq!(shown, ["0", "0", "1", "2", "0"]);
        assert_eq!(pick(&list, 0, 1), "1");
    }

    #[test]
    fn shuffle_shows_everything_and_never_repeats() {
        let list = Playlist { shuffle: true, ..list(5) };
        let shown: Vec<_> = (0..500).map(|turn| pick(&list, turn * 10, 0)).collect();
        assert!(shown.windows(2).all(|pair| pair[0] != pair[1]));
        for round in shown.chunks(5) {
            assert_eq!(round.iter().collect::<BTreeSet<_>>().len(), 5);
        }
        assert_ne!(shown[..5], shown[5..10]);
    }

    #[test]
    fn follows_the_time_of_day() {
        let item = |path: &str, hour: u32| Item { path: path.into(), from: Some(hour * 60) };
        let items = vec![item("night", 20), item("morning", 6)];
        let list = Playlist { items, ..Playlist::default() };
        let day = 24 * 60;
        assert_eq!(pick(&list, day + 5 * 60, 0), "night");
        assert_eq!(pick(&list, day + 6 * 60, 0), "morning");
        assert_eq!(pick(&list, day + 23 * 60, 0), "night");
    }

    #[test]
    fn broken_wallpapers_are_left_out() {
        let broken: BTreeSet<_> = ["0".into(), "1".into()].into();
        assert_eq!(list(3).pick(0, 0, &broken), Some(Path::new("2")));
        assert_eq!(list(2).pick(0, 0, &broken), None);
        assert_eq!(Playlist::default().pick(0, 0, &broken), None);
    }
}
