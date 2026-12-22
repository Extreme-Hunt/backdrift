//! Remembers which wallpapers are being tried out, so one that crashes the app is not loaded again.

use std::{collections::BTreeSet, fs, path::PathBuf};

pub struct CrashGuard {
    file: PathBuf,
    paths: BTreeSet<PathBuf>,
}

impl CrashGuard {
    /// Also returns the wallpapers that were being tried out when the app last ended unexpectedly.
    pub fn open(file: PathBuf) -> (Self, BTreeSet<PathBuf>) {
        let suspects = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let _ = fs::remove_file(&file);
        (Self { file, paths: BTreeSet::new() }, suspects)
    }

    pub fn set(&mut self, paths: BTreeSet<PathBuf>) {
        if paths == self.paths {
            return;
        }
        let result = if paths.is_empty() {
            fs::remove_file(&self.file)
        } else {
            serde_json::to_vec(&paths)
                .map_err(Into::into)
                .and_then(|bytes| fs::write(&self.file, bytes))
        };
        if let Err(error) = result {
            crate::log::write(&format!("could not update {}: {error}", self.file.display()));
        }
        self.paths = paths;
    }

    pub fn paths(&self) -> &BTreeSet<PathBuf> {
        &self.paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unexpected_end_leaves_suspects() {
        let file = crate::config::test_dir("guard").join("starting.json");
        let paths = BTreeSet::from([PathBuf::from("a.glsl")]);

        let (mut guard, suspects) = CrashGuard::open(file.clone());
        assert!(suspects.is_empty());
        guard.set(paths.clone());

        // Crash: the marker is still there. It counts once.
        let (mut guard, suspects) = CrashGuard::open(file.clone());
        assert_eq!(suspects, paths);
        guard.set(paths);
        guard.set(BTreeSet::new());

        let (_, suspects) = CrashGuard::open(file);
        assert!(suspects.is_empty());
    }
}
