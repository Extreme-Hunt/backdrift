//! Saves the settings on a thread of its own, because a busy disk can take seconds to do so.

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread::JoinHandle,
};

use anyhow::Result;

use crate::config::Config;

/// Waits for the last save when dropped.
pub struct Saver<T = Config> {
    sender: Option<Sender<T>>,
    problems: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Clone + Send + 'static> Saver<T> {
    pub fn new(save: impl Fn(&T) -> Result<()> + Send + 'static) -> Self {
        let (sender, configs) = channel::<T>();
        let (report, problems) = channel();
        let thread = std::thread::spawn(move || {
            while let Ok(config) = configs.recv() {
                // Only the newest settings matter.
                let config = configs.try_iter().last().unwrap_or(config);
                if let Err(error) = save(&config) {
                    let _ = report.send(format!("{error:#}"));
                }
            }
        });
        Self { sender: Some(sender), problems, thread: Some(thread) }
    }

    pub fn save(&self, config: &T) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(config.clone());
        }
    }

    /// What went wrong since the last call.
    pub fn problems(&self) -> Vec<String> {
        self.problems.try_iter().collect()
    }
}

impl<T> Drop for Saver<T> {
    fn drop(&mut self) {
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn a_slow_disk_holds_nobody_up_and_loses_nothing() {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let saver = Saver::new({
            let saved = saved.clone();
            move |config: &Config| {
                std::thread::sleep(Duration::from_millis(100));
                saved.lock().unwrap().push(config.shader_fps);
                Ok(())
            }
        });
        let start = Instant::now();
        for shader_fps in 1..=50 {
            saver.save(&Config { shader_fps, ..Config::default() });
        }
        assert!(start.elapsed() < Duration::from_millis(80));
        drop(saver);
        let saved = saved.lock().unwrap();
        assert_eq!(saved.last(), Some(&50));
        assert!(saved.len() < 5, "in-between settings are skipped: {saved:?}");
    }

    #[test]
    fn problems_are_reported() {
        let saver = Saver::new(|_| anyhow::bail!("the disk is full"));
        saver.save(&Config::default());
        let start = Instant::now();
        let mut problems = Vec::new();
        while problems.is_empty() && start.elapsed() < Duration::from_secs(5) {
            problems = saver.problems();
        }
        assert_eq!(problems, ["the disk is full"]);
    }
}
