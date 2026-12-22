//! Colours from the app icon, and the Windows interface font.

use anyhow::Result;
use backdrift::config;
use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style,
    TextStyle, Theme, ThemePreference, Visuals, vec2,
};
use serde::{Deserialize, Serialize};

/// What a theme consists of. All other colours follow from these.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    pub back: [u8; 3],
    pub accent: [u8; 3],
    pub text: [u8; 3],
    pub corners: u8,
}

/// The least contrast of normal text, as defined by WCAG. Black or white always reaches it.
const READABLE: f32 = 4.5;
pub const MAX_CORNERS: u8 = 14;

const fn palette(back: u32, accent: u32, text: u32, corners: u8) -> Palette {
    const fn rgb(value: u32) -> [u8; 3] {
        [(value >> 16) as u8, (value >> 8) as u8, value as u8]
    }
    Palette { back: rgb(back), accent: rgb(accent), text: rgb(text), corners }
}

pub const PRESETS: [(&str, Palette); 7] = [
    ("Night", palette(0x121A30, 0x5FD0AC, 0xE8EEF6, 8)),
    ("Day", palette(0xF7FAF9, 0x1C6980, 0x16223C, 8)),
    ("Black", palette(0x000000, 0x8AB4F8, 0xEDEDED, 8)),
    ("Ember", palette(0x1F1413, 0xFF8A4C, 0xF8EAE2, 12)),
    ("Forest", palette(0x131D16, 0xA9CF5C, 0xEBF3E4, 12)),
    ("Adventure", palette(0x3A3127, 0xFF9F2E, 0xFFF1CC, 0)),
    ("Parchment", palette(0xEBDDBD, 0x7A3413, 0x2C2013, 2)),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Choice {
    /// Night or Day, whichever Windows uses.
    #[default]
    Windows,
    Preset(String),
    /// One that the user made and gave a name.
    Saved(String),
    /// One that the user is still making.
    New,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    #[serde(flatten)]
    pub palette: Palette,
}

const MAX_NAME: usize = 40;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub choice: Choice,
    /// Nothing until the user starts to make a theme.
    pub new: Option<Palette>,
    pub saved: Vec<Saved>,
}

impl Look {
    /// Also returns something to tell the user, if there was a problem.
    pub fn load() -> Result<(Self, Option<String>)> {
        config::read_settings(&config::data_dir().join("theme.json"))
    }

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        config::write_safely(&config::data_dir().join("theme.json"), text.as_bytes())
    }

    /// The colours to use, unless Windows decides.
    pub fn palette(&self) -> Option<Palette> {
        match &self.choice {
            Choice::Windows => None,
            Choice::New => self.new,
            Choice::Saved(name) => {
                self.saved.iter().find(|saved| saved.name == *name).map(|saved| saved.palette)
            }
            Choice::Preset(name) => {
                PRESETS.iter().find(|(known, _)| known == name).map(|(_, palette)| *palette)
            }
        }
    }

    /// The colours that the user can change, if the chosen theme is not one of ours.
    pub fn editable(&mut self) -> Option<&mut Palette> {
        match &self.choice {
            Choice::Windows | Choice::Preset(_) => None,
            Choice::New => self.new.as_mut(),
            Choice::Saved(name) => {
                self.saved.iter_mut().find(|saved| saved.name == *name).map(|s| &mut s.palette)
            }
        }
    }

    /// Gives the new theme a name, or says why that is not possible.
    pub fn keep(&mut self, name: &str) -> Result<(), String> {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
        if name.is_empty() {
            return Err("Type a name first.".into());
        }
        if name.chars().count() > MAX_NAME {
            return Err(format!("A name can have at most {MAX_NAME} characters."));
        }
        let names = PRESETS.iter().map(|(name, _)| *name);
        let mut names = names.chain(self.saved.iter().map(|saved| saved.name.as_str()));
        if names.any(|known| known.to_lowercase() == name.to_lowercase()) {
            return Err(format!("There already is a theme called {name}."));
        }
        if let Some(palette) = self.new.take() {
            self.saved.push(Saved { name: name.clone(), palette });
            self.choice = Choice::Saved(name);
        }
        Ok(())
    }

    /// Deletes the chosen theme, if the user made it.
    pub fn delete(&mut self) {
        if let Choice::Saved(name) = &self.choice {
            self.saved.retain(|saved| saved.name != *name);
            self.choice = Choice::Windows;
        }
    }

    pub fn apply(&self, context: &Context) {
        let (dark, light) = match self.palette() {
            Some(palette) => (palette, palette),
            None => (PRESETS[0].1, PRESETS[1].1),
        };
        context.set_visuals_of(Theme::Dark, visuals(dark));
        context.set_visuals_of(Theme::Light, visuals(light));
        // The title bar follows this too.
        context.set_theme(match self.palette() {
            None => ThemePreference::System,
            Some(palette) if palette.is_dark() => ThemePreference::Dark,
            Some(_) => ThemePreference::Light,
        });
    }
}

fn color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    from.lerp_to_gamma(to, amount)
}

/// Between 1 (the same) and 21 (black on white), as defined by WCAG.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |color: Color32| {
        let part = |value: u8| {
            let value = value as f32 / 255.0;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b())
    };
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    a.max(b) / a.min(b)
}

/// Moves `from` towards `to` until it stands out enough from everything in `on`. If even that is
/// not enough, because the user chose such colours, it becomes black or white.
fn visible(from: Color32, to: Color32, on: &[Color32], least: f32) -> Color32 {
    (0..=20)
        .map(|step| mix(from, to, step as f32 / 20.0))
        .find(|color| on.iter().all(|on| contrast(*color, *on) >= least))
        .unwrap_or(black_or_white(on[0]))
}

fn black_or_white(on: Color32) -> Color32 {
    let is_dark = contrast(on, Color32::WHITE) >= contrast(on, Color32::BLACK);
    if is_dark { Color32::WHITE } else { Color32::BLACK }
}

impl Palette {
    pub fn is_dark(&self) -> bool {
        black_or_white(color(self.back)) == Color32::WHITE
    }

    /// Whether the text can be read well on the background.
    pub fn is_readable(&self) -> bool {
        contrast(color(self.text), color(self.back)) >= READABLE
    }

    pub fn fix_text(&mut self) {
        let [r, g, b, _] = black_or_white(color(self.back)).to_array();
        self.text = [r, g, b];
    }

    /// Background, side, accent and text, for a small picture of the theme.
    pub fn sample(&self) -> [Color32; 4] {
        let visuals = visuals(*self);
        [
            visuals.panel_fill,
            visuals.faint_bg_color,
            visuals.selection.bg_fill,
            visuals.text_color(),
        ]
    }
}

/// Fill and text colour of the main action.
pub fn accent(visuals: &Visuals) -> (Color32, Color32) {
    (visuals.selection.bg_fill, visuals.selection.stroke.color)
}

/// For pictures, which are a little rounder than buttons.
pub fn corners(visuals: &Visuals) -> u8 {
    visuals.menu_corner_radius.nw
}

pub fn strong() -> FontFamily {
    FontFamily::Name("strong".into())
}

pub fn prepare(context: &Context) {
    context.set_fonts(fonts(false));
    context.all_styles_mut(sizes);
}

fn sizes(style: &mut Style) {
    let text = |size| FontId::new(size, FontFamily::Proportional);
    style.text_styles = [
        (TextStyle::Heading, FontId::new(20.0, strong())),
        (TextStyle::Body, text(14.0)),
        (TextStyle::Button, text(14.0)),
        (TextStyle::Small, text(12.5)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(12.0, 5.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.slider_width = 170.0;
    // Selecting text with the mouse gets in the way of clicking.
    style.interaction.selectable_labels = false;
}

fn visuals(palette: Palette) -> Visuals {
    let dark = palette.is_dark();
    let mut visuals = if dark { Visuals::dark() } else { Visuals::light() };
    let back = color(palette.back);
    // Otherwise a mistake here would hide the button that repairs it.
    let text = visible(color(palette.text), black_or_white(back), &[back], READABLE);
    // Panels and buttons lie on the background like a thin layer. That layer costs contrast, so
    // with little to spare it goes the other way.
    let layer = if contrast(back, text) >= 7.0 { text } else { black_or_white(text) };
    let side = mix(back, layer, 0.05);
    let field = mix(back, if dark { Color32::BLACK } else { Color32::WHITE }, 0.35);
    let control = mix(back, layer, 0.13);
    let hover = mix(back, layer, 0.21);
    // Edges and quiet text must stay visible whatever the user chooses.
    let border = visible(mix(back, text, 0.35), text, &[back, side], 3.0);
    let quiet = visible(mix(back, text, 0.62), text, &[back, side, control], 4.5);
    let accent = visible(color(palette.accent), text, &[back, side], 3.0);
    let on_accent = [back, text, black_or_white(accent)]
        .into_iter()
        .find(|color| contrast(*color, accent) >= 4.5)
        .unwrap_or(black_or_white(accent));
    let warn = Color32::from_rgb(0xFF, 0xC4, 0x6B);
    let warn = if dark { warn } else { Color32::from_rgb(0x8A, 0x4B, 0x00) };
    let warn = visible(warn, text, &[back, side], 4.5);
    visuals.menu_corner_radius = CornerRadius::same(palette.corners.min(MAX_CORNERS));
    visuals.window_corner_radius = visuals.menu_corner_radius;
    visuals.panel_fill = back;
    visuals.window_fill = side;
    visuals.faint_bg_color = side;
    visuals.extreme_bg_color = field;
    visuals.text_edit_bg_color = Some(field);
    visuals.weak_text_color = Some(quiet);
    visuals.hyperlink_color = accent;
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = Stroke::new(1.5, on_accent);
    visuals.warn_fg_color = warn;
    visuals.slider_trailing_fill = true;
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius =
            CornerRadius::same((palette.corners.min(MAX_CORNERS) * 3).div_ceil(4));
        widget.fg_stroke = Stroke::new(1.0, text);
        widget.expansion = 0.0;
    }
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, control);
    widgets.inactive.bg_fill = control;
    widgets.inactive.weak_bg_fill = control;
    widgets.inactive.bg_stroke = Stroke::new(1.0, border);
    for widget in [&mut widgets.hovered, &mut widgets.open] {
        widget.bg_fill = hover;
        widget.weak_bg_fill = hover;
        widget.bg_stroke = Stroke::new(1.0, text);
    }
    // Also used for whatever has the keyboard focus.
    widgets.active.bg_fill = hover;
    widgets.active.weak_bg_fill = hover;
    widgets.active.bg_stroke = Stroke::new(2.0, accent);
    visuals
}

/// Whether the usual font cannot show this text. It has Latin, Greek, Cyrillic, Hebrew and Arabic.
pub fn needs_more_fonts(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x0900..0x1E00 | 0x2190..))
}

/// These fonts take tens of megabytes, so they are only loaded when a name needs them.
pub fn add_more_fonts(context: &Context) {
    context.set_fonts(fonts(true));
}

fn fonts(all: bool) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::PathBuf::from(folder).join("Fonts");
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (family, file) in [(FontFamily::Proportional, "segoeui.ttf"), (strong(), "seguisb.ttf")] {
        let mut names = fallback.clone();
        if let Ok(data) = std::fs::read(folder.join(file)) {
            fonts.font_data.insert(file.into(), FontData::from_owned(data).into());
            names.insert(0, file.into());
        }
        fonts.families.insert(family, names);
    }
    // Symbols, Japanese, Chinese, Korean, Thai and its neighbours, India, Africa.
    let more = [
        "seguisym.ttf",
        "YuGothM.ttc",
        "msyh.ttc",
        "malgun.ttf",
        "LeelawUI.ttf",
        "Nirmala.ttc",
        "Nirmala.ttf",
        "ebrima.ttf",
    ];
    for file in more.into_iter().filter(|_| all) {
        if let Ok(data) = std::fs::read(folder.join(file)) {
            fonts.font_data.insert(file.into(), FontData::from_owned(data).into());
            fonts.families.values_mut().for_each(|names| names.push(file.into()));
        }
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, palette: Palette) {
        let visuals = visuals(palette);
        let (back, side) = (visuals.panel_fill, visuals.faint_bg_color);
        let widgets = &visuals.widgets;
        let quiet = visuals.weak_text_color();
        let (accent, on_accent) = accent(&visuals);
        for (what, front, on, least) in [
            ("text", visuals.text_color(), back, 4.5),
            ("text on side", visuals.text_color(), side, 4.5),
            ("text on button", visuals.text_color(), widgets.inactive.bg_fill, 4.0),
            ("quiet", quiet, back, 4.0),
            ("quiet on side", quiet, side, 4.0),
            ("warning", visuals.warn_fg_color, side, 4.0),
            ("edge", widgets.inactive.bg_stroke.color, back, 3.0),
            ("accent", accent, side, 2.9),
            ("on accent", on_accent, accent, 4.4),
        ] {
            let value = contrast(front, on);
            assert!(value >= least, "{name}: {what} has contrast {value:.2}");
        }
    }

    #[test]
    fn presets_are_readable() {
        for (name, palette) in PRESETS {
            assert!(palette.is_readable(), "{name}");
            check(name, palette);
        }
    }

    #[test]
    fn strange_colors_stay_usable() {
        for back in [0x000000, 0xFFFFFF, 0x808080, 0xFF0000, 0x0000FF, 0x777700] {
            for accent in [back, 0x00FF00, 0x222222, 0xEEEEEE] {
                let mut palette = palette(back, accent, 0x808080, 0);
                palette.fix_text();
                let visuals = visuals(palette);
                let (accent, on_accent) = super::accent(&visuals);
                assert!(contrast(visuals.text_color(), visuals.panel_fill) >= 4.5, "{back:x}");
                assert!(contrast(accent, visuals.panel_fill) >= 2.9, "{back:x}");
                assert!(contrast(on_accent, accent) >= 4.4, "{back:x}");
            }
        }
    }

    #[test]
    fn unreadable_themes_can_still_be_repaired() {
        for (back, text) in [(0x121A30, 0x121A30), (0xFFE066, 0xFFFFFF), (0x808080, 0x808080)] {
            let mut palette = palette(back, text, text, 0);
            assert!(!palette.is_readable());
            check("unreadable", palette);
            palette.fix_text();
            assert!(palette.is_readable());
        }
        let mut hard = palette(0x4A7FB5, 0, 0x4A7FB5, 0);
        hard.fix_text();
        assert!(hard.is_readable());
    }

    #[test]
    fn own_themes_can_be_saved_and_deleted() {
        let colors = PRESETS[3].1;
        let mut look = Look { choice: Choice::New, new: Some(colors), ..Look::default() };
        assert!(look.keep("  ").is_err());
        assert!(look.keep("night").is_err(), "one of ours has this name");
        look.keep(" Mine ").unwrap();
        assert_eq!((look.choice.clone(), look.new), (Choice::Saved("Mine".into()), None));
        let text = serde_json::to_string(&look).unwrap();
        assert_eq!(serde_json::from_str::<Look>(&text).unwrap(), look);
        assert_eq!(look.palette(), Some(colors));

        look.choice = Choice::New;
        look.new = Some(PRESETS[1].1);
        assert!(look.keep("mine").is_err());
        look.choice = Choice::Preset("Night".into());
        look.delete();
        assert_eq!((look.saved.len(), look.palette()), (1, Some(PRESETS[0].1)));
        assert!(look.editable().is_none());
        look.choice = Choice::Saved("Mine".into());
        look.delete();
        assert!(look.saved.is_empty() && look.palette().is_none());
    }

    #[test]
    fn a_theme_that_no_longer_exists_becomes_the_usual_one() {
        let look = Look { choice: Choice::Preset("Gone".into()), ..Look::default() };
        assert_eq!(look.palette(), None);
    }
}
