//! Where a picture goes on a monitor of another shape.

use serde::{Deserialize, Serialize};

use crate::coverage::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Covers the monitor and cuts off what sticks out.
    #[default]
    Fill,
    /// Shows everything, with black bars where needed.
    Fit,
    /// Shows everything on the whole monitor, out of shape.
    Stretch,
}

#[derive(Debug, PartialEq)]
pub struct Layout {
    /// The part of the picture to show.
    pub source: Rect,
    /// Size of the drawing surface. The compositor stretches it over the monitor.
    pub surface: (u32, u32),
    /// Where `source` goes on the surface.
    pub target: Rect,
}

fn centered(outer: (f64, f64), inner: (f64, f64)) -> Rect {
    let left = ((outer.0 - inner.0) / 2.0).round() as i32;
    let top = ((outer.1 - inner.1) / 2.0).round() as i32;
    let (width, height) = (inner.0.round().max(1.0) as i32, inner.1.round().max(1.0) as i32);
    Rect { left, top, right: left + width, bottom: top + height }
}

/// The surface has as few pixels as possible, at most those of the picture or the monitor.
pub fn layout(picture: (u32, u32), monitor: (u32, u32), fit: Fit) -> Layout {
    let size = (picture.0.max(1) as f64, picture.1.max(1) as f64);
    let screen = (monitor.0.max(1) as f64, monitor.1.max(1) as f64);
    let whole = centered(size, size);
    let shape = screen.0 / screen.1;
    match fit {
        Fit::Fill => {
            let shown = (size.0.min(size.1 * shape), size.1.min(size.0 / shape));
            let surface = if shown.0 > screen.0 { screen } else { shown };
            let target = centered(surface, surface);
            Layout { source: centered(size, shown), surface: pixels(target), target }
        }
        Fit::Stretch => {
            let surface = (size.0.min(screen.0), size.1.min(screen.1));
            let target = centered(surface, surface);
            Layout { source: whole, surface: pixels(target), target }
        }
        Fit::Fit => {
            let around = (size.0.max(size.1 * shape), size.1.max(size.0 / shape));
            let scale = (screen.0 / around.0).min(1.0);
            let surface = (around.0 * scale, around.1 * scale);
            Layout {
                source: whole,
                surface: pixels(centered(surface, surface)),
                target: centered(surface, (size.0 * scale, size.1 * scale)),
            }
        }
    }
}

fn pixels(area: Rect) -> (u32, u32) {
    (area.width() as u32, area.height() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    #[test]
    fn fill_crops_top_and_bottom_on_a_wide_monitor() {
        let result = layout((1920, 1080), (5120, 1440), Fit::Fill);
        assert_eq!(result.source, rect(0, 270, 1920, 810));
        assert_eq!((result.surface, result.target), ((1920, 540), rect(0, 0, 1920, 540)));
    }

    #[test]
    fn fill_crops_the_sides_on_a_portrait_monitor() {
        let result = layout((1000, 1000), (500, 1000), Fit::Fill);
        assert_eq!((result.source, result.surface), (rect(250, 0, 750, 1000), (500, 1000)));
    }

    #[test]
    fn surface_is_never_larger_than_the_monitor() {
        for fit in [Fit::Fill, Fit::Fit, Fit::Stretch] {
            assert_eq!(layout((3840, 2160), (1920, 1080), fit).surface, (1920, 1080));
        }
    }

    #[test]
    fn fit_shows_everything_between_bars() {
        let result = layout((1920, 1080), (5120, 1440), Fit::Fit);
        assert_eq!(result.source, rect(0, 0, 1920, 1080));
        assert_eq!((result.surface, result.target), ((3840, 1080), rect(960, 0, 2880, 1080)));
        let tall = layout((1000, 1000), (500, 1000), Fit::Fit);
        assert_eq!((tall.surface, tall.target), ((500, 1000), rect(0, 250, 500, 750)));
    }

    #[test]
    fn stretch_uses_everything() {
        let result = layout((1920, 1080), (5120, 1440), Fit::Stretch);
        assert_eq!(result.source, rect(0, 0, 1920, 1080));
        assert_eq!((result.surface, result.target), ((1920, 1080), rect(0, 0, 1920, 1080)));
    }

    #[test]
    fn odd_sizes_never_become_empty() {
        for fit in [Fit::Fill, Fit::Fit, Fit::Stretch] {
            let result = layout((1, 5000), (5120, 1440), fit);
            assert!(result.surface.0 > 0 && result.surface.1 > 0 && result.source.height() > 0);
        }
    }
}
