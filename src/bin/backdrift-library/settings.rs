//! Settings for the app as a whole.

use backdrift::{config, request::Request};
use eframe::egui::{
    Align, CornerRadius, Key, Label, Layout, Rect, RichText, Role, ScrollArea, Sense, Slider,
    Stroke, StrokeKind, TextEdit, TextStyle, Ui, WidgetInfo, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    Library, chip, files,
    panel::{resolution, row},
    text_field,
    theme::{self, Choice, Palette},
};

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(text).heading());
}

/// A small picture of a theme, with its name. Two themes share the picture.
fn swatch(ui: &mut Ui, choice: &mut Choice, value: Choice, name: &str, palettes: &[Palette]) {
    let selected = *choice == value;
    let (area, response) = ui.allocate_exact_size(vec2(100.0, 82.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
    if response.clicked() {
        *choice = value;
    }
    if !ui.is_rect_visible(area) {
        return;
    }
    let picture = Rect::from_min_size(area.min, vec2(area.width(), 56.0));
    let part = picture.width() / palettes.len() as f32;
    for (index, palette) in palettes.iter().enumerate() {
        let [back, side, accent, text] = palette.sample();
        let left = picture.min + vec2(part * index as f32, 0.0);
        let place = Rect::from_min_size(left, vec2(part, picture.height()));
        let painter = ui.painter().with_clip_rect(place.intersect(ui.clip_rect()));
        let corner = CornerRadius::same(palette.corners);
        // Drawn over the full width and cut off, so that only the outside is round.
        painter.rect_filled(picture, corner, back);
        let panel = Rect::from_min_max(pos2(place.right() - part * 0.3, place.top()), place.max);
        painter.rect_filled(panel, CornerRadius { nw: 0, sw: 0, ..corner }, side);
        let small = CornerRadius::same(palette.corners / 3);
        let bar = |top: f32, width: f32, height: f32| {
            Rect::from_min_size(place.min + vec2(9.0, top), vec2(part * width, height))
        };
        painter.rect_filled(bar(12.0, 0.42, 4.0), CornerRadius::ZERO, text);
        painter.rect_filled(bar(21.0, 0.28, 4.0), CornerRadius::ZERO, text);
        painter.rect_filled(bar(34.0, 0.34, 11.0), small, accent);
    }
    let visuals = ui.visuals().clone();
    let stroke = if selected || response.has_focus() {
        Stroke::new(3.0, theme::accent(&visuals).0)
    } else if response.hovered() {
        Stroke::new(2.0, visuals.text_color())
    } else {
        visuals.widgets.inactive.bg_stroke
    };
    let corner = CornerRadius::same(palettes[0].corners);
    ui.painter().rect_stroke(picture, corner, stroke, StrokeKind::Inside);
    let font = TextStyle::Small.resolve(ui.style());
    let mut job = LayoutJob::simple_singleline(name.into(), font, visuals.text_color());
    job.wrap = TextWrapping::truncate_at_width(area.width() - 4.0);
    let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let below = pos2(area.left() + 2.0, picture.bottom() + 5.0);
    ui.painter().galley(below, text, visuals.text_color());
    response.on_hover_text(name);
}

/// The colours and corners of a theme.
fn edit(ui: &mut Ui, palette: &mut Palette) {
    for (name, color) in [
        ("Background", &mut palette.back),
        ("Accent", &mut palette.accent),
        ("Text", &mut palette.text),
    ] {
        row(ui, name, |ui, label| {
            let button = ui.color_edit_button_srgb(color).labelled_by(label);
            // The background colour would be invisible on itself.
            let edge = ui.visuals().widgets.inactive;
            let (corner, stroke) = (edge.corner_radius, edge.bg_stroke);
            ui.painter().rect_stroke(button.rect, corner, stroke, StrokeKind::Outside);
        });
    }
    row(ui, "Corners", |ui, label| {
        let slider = Slider::new(&mut palette.corners, 0..=theme::MAX_CORNERS);
        ui.add(slider).labelled_by(label);
    });
    if !palette.is_readable() {
        ui.horizontal_wrapped(|ui| {
            let warn = ui.visuals().warn_fg_color;
            ui.colored_label(warn, "This text is hard to read on this background.");
            if ui.button("Fix the text colour").clicked() {
                palette.fix_text();
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    General,
    Performance,
    Folders,
    Theme,
}

/// A checkbox that says what it does.
fn check(ui: &mut Ui, value: &mut bool, text: &str, meaning: &str) -> bool {
    let changed = ui.scope(|ui| {
        // The box and its explanation belong together.
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.spacing_mut().interact_size.y = 24.0;
        let changed = ui.checkbox(value, text).changed();
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add(Label::new(RichText::new(meaning).small().weak()).wrap());
        });
        changed
    });
    ui.add_space(4.0);
    changed.inner
}

impl Library {
    pub fn sections(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (section, name) in [
                (Section::General, "General"),
                (Section::Performance, "Performance"),
                (Section::Folders, "Folders"),
                (Section::Theme, "Theme"),
            ] {
                chip(ui, &mut self.section, section, name);
            }
        });
    }

    pub fn settings(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().id_salt(self.section as u8).auto_shrink(false).show(ui, |ui| {
            crate::follow_focus(ui);
            ui.set_max_width(560.0);
            match self.section {
                Section::General => self.general(ui),
                Section::Performance => self.performance(ui),
                Section::Folders => self.folders(ui),
                Section::Theme => self.themes(ui),
            }
            ui.add_space(20.0);
        });
    }

    fn general(&mut self, ui: &mut Ui) {
        heading(ui, "Wallpapers");
        let text = "They stand still until you turn this off again.";
        if check(ui, &mut self.config.paused, "Pause all wallpapers", text) {
            self.ask(Request::Pause(self.config.paused));
        }
        let text = "For videos and web pages. You can set the volume of each video in the library.";
        if check(ui, &mut self.config.sound, "Play the sound of wallpapers", text) {
            self.ask(Request::Sound(self.config.sound));
        }
        let text = "Your wallpaper is there when you sign in, without opening this window.";
        if check(ui, &mut self.autostart, "Start with Windows", text) {
            self.ask(Request::Autostart(self.autostart));
        }
        let text =
            "Otherwise its next picture is visible for a moment. It goes on when Backdrift stops.";
        if check(ui, &mut self.config.hold_slideshow, "Stop the Windows slideshow", text) {
            self.ask(Request::HoldSlideshow(self.config.hold_slideshow));
        }

        heading(ui, "About");
        ui.label(concat!("Backdrift ", env!("CARGO_PKG_VERSION"), ", free and open source"));
        if ui.button("Show log file").clicked() {
            files::show_in_explorer(&config::data_dir().join("backdrift.log"));
        }
    }

    fn performance(&mut self, ui: &mut Ui) {
        heading(ui, "Pause automatically");
        let covered = &mut self.config.pause_when_covered;
        let text = "Saves power while you cannot see the wallpaper.";
        if check(ui, covered, "When windows cover the desktop", text) {
            let request = Request::PauseWhenCovered(*covered);
            self.ask(request);
        }
        let battery = &mut self.config.pause_on_battery;
        let text = "Laptops last longer when the wallpaper stands still.";
        if check(ui, battery, "On battery power", text) {
            let request = Request::PauseOnBattery(*battery);
            self.ask(request);
        }
        self.programs(ui);

        heading(ui, "Shader quality");
        ui.weak(
            "Shaders are wallpapers that the graphics card draws live, like the built-in ones. \
             Lower values use less power. You can change this for each shader in the library.",
        );
        let old = (self.config.shader_fps, self.config.shader_divisor);
        row(ui, "Frame rate", |ui, _| {
            for fps in [15, 30, 60] {
                ui.selectable_value(&mut self.config.shader_fps, fps, format!("{fps} fps"));
            }
        });
        row(ui, "Resolution", |ui, _| {
            for divisor in [4, 2, 1] {
                let value = &mut self.config.shader_divisor;
                ui.selectable_value(value, divisor, resolution(divisor));
            }
        });
        let (fps, divisor) = (self.config.shader_fps, self.config.shader_divisor);
        if (fps, divisor) != old {
            self.ask(Request::ShaderQuality { fps, divisor });
        }
    }

    fn themes(&mut self, ui: &mut Ui) {
        ui.add_space(14.0);
        let old = self.look.clone();
        let night_and_day = [theme::PRESETS[0].1, theme::PRESETS[1].1];
        let current = old.palette().unwrap_or(night_and_day[!ui.visuals().dark_mode as usize]);
        ui.horizontal_wrapped(|ui| {
            let choice = &mut self.look.choice;
            swatch(ui, choice, Choice::Windows, "Like Windows", &night_and_day);
            for (name, palette) in theme::PRESETS {
                swatch(ui, choice, Choice::Preset(name.into()), name, &[palette]);
            }
            for saved in &old.saved {
                let value = Choice::Saved(saved.name.clone());
                swatch(ui, choice, value, &saved.name, &[saved.palette]);
            }
            swatch(ui, choice, Choice::New, "New theme", &[current]);
        });
        if self.look.choice == Choice::New && old.choice != Choice::New {
            // Starts with the colours of the theme that was in use.
            self.look.new = Some(current);
        }
        if self.look.choice != old.choice {
            self.theme_problem = None;
        }
        if let Some(palette) = self.look.editable() {
            edit(ui, palette);
        }
        match self.look.choice {
            Choice::New => {
                row(ui, "Name", |ui, label| {
                    let field = TextEdit::singleline(&mut self.theme_name).desired_width(200.0);
                    let field = text_field(ui, field).labelled_by(label);
                    if field.changed() {
                        self.theme_problem = None;
                    }
                    let enter =
                        field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                    if ui.button("Save theme").clicked() || enter {
                        self.theme_problem = self.look.keep(&self.theme_name).err();
                        if self.theme_problem.is_none() {
                            self.theme_name.clear();
                        }
                    }
                });
                if let Some(problem) = &self.theme_problem {
                    ui.colored_label(ui.visuals().warn_fg_color, problem);
                }
            }
            Choice::Saved(_) => {
                ui.menu_button("Delete theme", |ui| {
                    if ui.button("Delete for good").clicked() {
                        self.look.delete();
                        ui.close();
                    }
                });
            }
            _ => {}
        }
        if self.look != old {
            self.look.apply(ui.ctx());
            self.look_changed = true;
        }
    }

    fn folders(&mut self, ui: &mut Ui) {
        heading(ui, "Backdrift's own folder");
        let own = config::library_dir();
        ui.weak(
            "For downloads, playlists and the built-in wallpapers. You can put files in it too.",
        );
        ui.add(Label::new(own.to_string_lossy()).truncate());
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open folder").clicked() {
                files::open(&own);
            }
            self.bring_back_button(ui);
        });

        heading(ui, "Your folders");
        ui.weak("Wallpapers in these folders appear in the library by themselves.");
        let mut removed = None;
        for (index, folder) in self.added.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let remove = ui.button("Remove").on_hover_text("The files themselves stay");
                    if remove.clicked() {
                        removed = Some(index);
                    }
                    let count = self.found.as_ref().and_then(|found| found.folders.get(folder));
                    if self.found.as_ref().is_some_and(|found| found.gone.contains(folder)) {
                        ui.colored_label(ui.visuals().warn_fg_color, "Not found");
                    } else if let Some(count) = count {
                        ui.weak(format!("{count} found"));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(folder.to_string_lossy()).truncate());
                    });
                });
            });
        }
        if let Some(index) = removed {
            self.added.folders.remove(index);
            self.save_added();
        }
        if ui.button("Add folder...").clicked() {
            self.choose(ui.ctx(), true);
        }
    }

    fn programs(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let label = ui.label("While one of these programs runs");
        let mut removed = None;
        for (index, program) in self.config.pause_for.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(program);
                if ui.button("Remove").clicked() {
                    removed = Some(index);
                }
            });
        }
        let mut changed = removed.map(|index| self.config.pause_for.remove(index)).is_some();
        ui.horizontal(|ui| {
            let hint = RichText::new("game.exe").color(ui.visuals().weak_text_color());
            let field =
                TextEdit::singleline(&mut self.program).hint_text(hint).desired_width(200.0);
            let field = text_field(ui, field).labelled_by(label.id);
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            let name = self.program.trim().to_string();
            let add = ui.add_enabled(!name.is_empty(), eframe::egui::Button::new("Add"));
            if (add.clicked() || enter) && !name.is_empty() {
                // Task Manager hides the ending, so people will leave it out.
                let name = if name.contains('.') { name } else { format!("{name}.exe") };
                if !self.config.pause_for.contains(&name) {
                    self.config.pause_for.push(name);
                    changed = true;
                }
                self.program.clear();
            }
        });
        if changed {
            let programs = self.config.pause_for.clone();
            self.ask(Request::PauseFor(programs));
        }
    }
}
