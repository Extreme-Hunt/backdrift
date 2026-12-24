//! Works out how much of a monitor is still visible behind open windows.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn area(&self) -> i64 {
        self.width() as i64 * self.height() as i64
    }

    /// Pushes the parts of `self` that `cut` does not cover.
    fn subtract(self, cut: Rect, out: &mut Vec<Rect>) {
        let overlap = Rect {
            left: self.left.max(cut.left),
            top: self.top.max(cut.top),
            right: self.right.min(cut.right),
            bottom: self.bottom.min(cut.bottom),
        };
        if overlap.left >= overlap.right || overlap.top >= overlap.bottom {
            out.push(self);
            return;
        }
        let pieces = [
            Rect { bottom: overlap.top, ..self },
            Rect { top: overlap.bottom, ..self },
            Rect { right: overlap.left, ..overlap_rows(self, overlap) },
            Rect { left: overlap.right, ..overlap_rows(self, overlap) },
        ];
        out.extend(pieces.into_iter().filter(|p| p.width() > 0 && p.height() > 0));
    }
}

fn overlap_rows(whole: Rect, overlap: Rect) -> Rect {
    Rect { top: overlap.top, bottom: overlap.bottom, ..whole }
}

/// Fraction of `area` (0 to 1) that no window covers. Overlapping windows count once.
pub fn visible_fraction(area: Rect, windows: &[Rect]) -> f64 {
    if area.width() <= 0 || area.height() <= 0 {
        return 0.0;
    }
    let mut visible = vec![area];
    let mut next = Vec::new();
    for window in windows {
        for rect in visible.drain(..) {
            rect.subtract(*window, &mut next);
        }
        std::mem::swap(&mut visible, &mut next);
        if visible.is_empty() {
            return 0.0;
        }
    }
    visible.iter().map(Rect::area).sum::<i64>() as f64 / area.area() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    const SCREEN: Rect = rect(0, 0, 100, 100);

    #[test]
    fn empty_desktop_is_fully_visible() {
        assert_eq!(visible_fraction(SCREEN, &[]), 1.0);
    }

    #[test]
    fn oversized_window_hides_everything() {
        assert_eq!(visible_fraction(SCREEN, &[rect(-8, -8, 108, 108)]), 0.0);
    }

    #[test]
    fn tiled_windows_hide_everything_together() {
        assert_eq!(visible_fraction(SCREEN, &[rect(0, 0, 40, 100), rect(40, 0, 100, 100)]), 0.0);
    }

    #[test]
    fn overlapping_windows_count_once() {
        let windows = [rect(0, 0, 50, 50), rect(25, 0, 50, 50)];
        assert_eq!(visible_fraction(SCREEN, &windows), 0.75);
    }

    #[test]
    fn window_in_the_middle_leaves_a_border() {
        assert_eq!(visible_fraction(SCREEN, &[rect(10, 10, 90, 90)]), 0.36);
    }

    #[test]
    fn windows_on_another_monitor_are_ignored() {
        assert_eq!(visible_fraction(SCREEN, &[rect(100, 0, 200, 100)]), 1.0);
    }
}
