//! What Backdrift does in each situation: what plays, what is heard, and what happens to the
//! pictures of Windows underneath. All rules are here, so that none of them forgets a situation.
//! Plain logic: the caller finds out what is going on and carries out the plan.

use std::{collections::BTreeSet, path::Path};

use crate::app::file_name;

/// Below this, only slivers between windows are left and nobody is looking at the wallpaper.
const BARELY_VISIBLE: f64 = 0.03;

/// Why nothing plays on any monitor. The first one that applies is what the user gets to see.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stopped {
    /// By the user.
    Paused,
    Battery,
    /// A program is running that the user chose.
    Program,
    /// The PC is locked or its screens are off.
    Away,
}

/// One monitor.
#[derive(Clone, Copy)]
pub struct Screen<'a> {
    /// The wallpaper that is up.
    pub shown: Option<&'a Path>,
    /// A wallpaper is on its way.
    pub starting: bool,
    /// The part, from 0 to 1, that no window covers.
    pub visible: f64,
}

pub struct Situation<'a> {
    pub stopped: Option<Stopped>,
    /// The user wants to hear wallpapers.
    pub sound: bool,
    /// The user wants the slideshow of Windows to wait for us.
    pub hold_slideshow: bool,
    pub screens: Vec<Screen<'a>>,
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    /// For each monitor.
    pub playing: Vec<bool>,
    pub audible: Vec<bool>,
    /// The slideshow of Windows waits.
    pub hold_slideshow: bool,
    /// New pictures of Windows go behind ours. Without one of ours they must be left alone,
    /// because they fade in.
    pub cover_new_pictures: bool,
    pub status: String,
}

impl Situation<'_> {
    pub fn plan(&self) -> Plan {
        let playing: Vec<_> = self
            .screens
            .iter()
            .map(|screen| self.stopped.is_none() && screen.visible > BARELY_VISIBLE)
            .collect();
        // A video on several monitors would otherwise be heard several times.
        let mut heard = BTreeSet::new();
        let audible = self.screens.iter().zip(&playing).map(|(screen, playing)| {
            self.sound && *playing && screen.shown.is_some_and(|path| heard.insert(path))
        });
        let audible = audible.collect();
        let has_ours = |screen: &Screen| screen.shown.is_some() || screen.starting;
        Plan {
            audible,
            // It only waits when it is not visible on any monitor.
            hold_slideshow: self.hold_slideshow
                && !self.screens.is_empty()
                && self.screens.iter().all(has_ours),
            cover_new_pictures: self.screens.iter().any(has_ours),
            status: self.status(&playing),
            playing,
        }
    }

    fn status(&self, playing: &[bool]) -> String {
        match self.stopped {
            Some(Stopped::Paused | Stopped::Away) => return "Backdrift: paused".into(),
            Some(Stopped::Battery) => return "Backdrift: paused on battery power".into(),
            Some(Stopped::Program) => return "Backdrift: paused for a program".into(),
            None => {}
        }
        let shown = self.screens.iter().zip(playing);
        let shown: Vec<_> = shown.filter_map(|(s, playing)| Some((s.shown?, *playing))).collect();
        let mut names: Vec<_> =
            shown.iter().filter(|(_, playing)| *playing).map(|(path, _)| file_name(path)).collect();
        names.dedup();
        if !names.is_empty() {
            format!("Backdrift: {}", names.join(", "))
        } else if !shown.is_empty() {
            "Backdrift: paused while windows cover the desktop".into()
        } else {
            "Backdrift".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Screen = Screen { shown: None, starting: false, visible: 1.0 };

    fn up(name: &str) -> Screen<'_> {
        Screen { shown: Some(Path::new(name)), ..NOTHING }
    }

    fn plan(screens: &[Screen]) -> Plan {
        with(None, screens)
    }

    fn with(stopped: Option<Stopped>, screens: &[Screen]) -> Plan {
        let screens = screens.to_vec();
        Situation { stopped, sound: true, hold_slideshow: true, screens }.plan()
    }

    #[test]
    fn pictures_of_windows() {
        let starting = Screen { starting: true, ..NOTHING };
        let covered = Screen { visible: 0.0, ..up("a.mp4") };
        let cases: [(&str, &[Screen], bool, bool); 8] = [
            ("no monitors", &[], false, false),
            ("no wallpaper", &[NOTHING], false, false),
            ("a wallpaper", &[up("a.mp4")], true, true),
            ("the first one starts", &[starting], true, true),
            ("one is replaced", &[Screen { starting: true, ..up("a.mp4") }], true, true),
            ("behind windows", &[covered], true, true),
            ("on one of two", &[up("a.mp4"), NOTHING], false, true),
            ("on both", &[up("a.mp4"), up("b.mp4")], true, true),
        ];
        let reasons = [Stopped::Paused, Stopped::Battery, Stopped::Program, Stopped::Away];
        for (name, screens, hold, cover) in cases {
            // Pausing changes nothing about this: a wallpaper that stands still also covers.
            for stopped in reasons.map(Some).into_iter().chain([None]) {
                let plan = with(stopped, screens);
                let found = (plan.hold_slideshow, plan.cover_new_pictures);
                assert_eq!(found, (hold, cover), "{name}, {stopped:?}");
            }
        }
    }

    #[test]
    fn the_slideshow_goes_on_if_the_user_wants_that() {
        let screens = vec![up("a.mp4")];
        let plan = Situation { stopped: None, sound: true, hold_slideshow: false, screens }.plan();
        assert!(!plan.hold_slideshow && plan.cover_new_pictures);
    }

    #[test]
    fn nothing_plays_or_sounds_while_stopped() {
        let cases = [
            (Stopped::Paused, "Backdrift: paused"),
            (Stopped::Battery, "Backdrift: paused on battery power"),
            (Stopped::Program, "Backdrift: paused for a program"),
            (Stopped::Away, "Backdrift: paused"),
        ];
        for (stopped, status) in cases {
            let plan = with(Some(stopped), &[up("a.mp4"), NOTHING]);
            assert_eq!(plan.playing, [false, false], "{stopped:?}");
            assert_eq!(plan.audible, [false, false], "{stopped:?}");
            assert_eq!(plan.status, status);
        }
    }

    #[test]
    fn only_what_can_be_seen_plays() {
        let seen = |visible| Screen { visible, ..up("a.mp4") };
        assert_eq!(plan(&[seen(1.0), seen(0.04), seen(0.02)]).playing, [true, true, false]);
        let hidden = plan(&[seen(0.0)]);
        assert_eq!(hidden.status, "Backdrift: paused while windows cover the desktop");
        // The next wallpaper has to know whether it may play.
        assert_eq!(plan(&[NOTHING]).playing, [true]);
        assert_eq!(plan(&[NOTHING]).status, "Backdrift");
    }

    #[test]
    fn the_same_video_is_heard_once() {
        let hidden = Screen { visible: 0.0, ..up("a.mp4") };
        let plan = plan(&[hidden, up("a.mp4"), up("a.mp4"), up("b.mp4")]);
        assert_eq!(plan.audible, [false, true, false, true]);
        assert_eq!(plan.status, "Backdrift: a, b");
    }

    #[test]
    fn silence_when_the_sound_is_off() {
        let screens = vec![up("a.mp4")];
        let plan = Situation { stopped: None, sound: false, hold_slideshow: true, screens }.plan();
        assert_eq!((plan.playing, plan.audible), (vec![true], vec![false]));
    }
}
