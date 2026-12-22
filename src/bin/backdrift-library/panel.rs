//! The panel on the right: everything about the selected wallpaper or playlist.

use std::{
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

use backdrift::{
    config::{self, Look},
    fit::Fit,
    player::Kind,
    playlist::{EXTENSION, Item, Playlist, is_playlist},
    recipe::{self, Control, ControlKind},
    request::Request,
};
use eframe::{
    egui::{
        Align, Button, Checkbox, ComboBox, DragValue, Id, Label, Layout, RichText, ScrollArea,
        Sense, Slider, TextEdit, TextStyle, Ui, vec2,
    },
    emath::Numeric,
};

use crate::{Library, files, main_button, text_field};

impl Library {
    pub fn details(&mut self, ui: &mut Ui) {
        let Some(path) = self.selected.clone() else {
            ui.label("Select a wallpaper to see its settings.");
            return;
        };
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            crate::follow_focus(ui);
            let width = ui.available_width();
            let size = vec2(width, (width * 9.0 / 16.0).round());
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            self.draw_preview(ui, Ok(&path), area);
            ui.add_space(4.0);
            if is_playlist(&path) {
                self.playlist_name(ui, &path);
            } else {
                let name = RichText::new(backdrift::app::file_name(&path)).heading();
                ui.add(Label::new(name).wrap());
            }

            let missing = !path.is_file();
            if missing {
                let text = format!("{} cannot be found.", path.display());
                ui.colored_label(ui.visuals().warn_fg_color, text);
            } else {
                self.show_button(ui, &path);
            }
            if let Some(problem) = self.failed.get(&path) {
                let text = RichText::new(format!("This could not be shown: {problem}."));
                ui.add(Label::new(text.color(ui.visuals().warn_fg_color)).wrap());
            }
            self.credit(ui, &path);
            ui.add_space(8.0);
            if is_playlist(&path) {
                self.playlist_settings(ui, &path);
            } else if let Some(kind) = Kind::of(&path) {
                self.look_settings(ui, &path, kind);
                ui.add_space(8.0);
                self.add_to_playlist(ui, &path);
            }
            ui.add_space(8.0);
            self.file_actions(ui, &path, missing);
        });
    }

    /// Who made a download.
    fn credit(&self, ui: &mut Ui, path: &Path) {
        let Some(credit) = self.added.credits.get(path) else { return };
        let (author, license) = (&credit.author, &credit.license);
        let text = match (author.is_empty(), license.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!("By {author}"),
            (true, false) => format!("License: {license}"),
            (false, false) => format!("By {author}, {license}"),
        };
        if !text.is_empty() {
            ui.add(Label::new(RichText::new(text).weak()).wrap());
        }
        if let Some(page) = &credit.page
            && ui.button("Open its web page").on_hover_text(page).clicked()
        {
            crate::files::open_page(page);
        }
    }

    fn show_button(&mut self, ui: &mut Ui, path: &Path) {
        let width = ui.available_width();
        if self.is_showing(path) {
            if ui.add_sized([width, 34.0], Button::new("Remove from desktop")).clicked() {
                self.show(None);
            }
            return;
        }
        let number = self.monitors.iter().find(|m| Some(&m.id) == self.monitor.as_ref());
        let text = match number {
            Some(monitor) => format!("Show on display {}", monitor.number),
            None => "Show on desktop".into(),
        };
        if let Some(place) = self.place(path) {
            ui.label(format!("{place}."));
        }
        let button = main_button(ui, &text);
        if ui.add_sized([width, 34.0], button).clicked() {
            self.show(Some(path.into()));
        }
    }

    fn look_settings(&mut self, ui: &mut Ui, path: &Path, kind: Kind) {
        let old = self.config.look(path);
        let mut look = old.clone();
        // Only send the value a slider ends up at.
        let mut dragging = false;
        if !matches!(kind, Kind::Shader | Kind::Web) {
            row(ui, "Size", |ui, _| {
                for (fit, name) in
                    [(Fit::Fill, "Fill"), (Fit::Fit, "Fit"), (Fit::Stretch, "Stretch")]
                {
                    ui.selectable_value(&mut look.fit, fit, name);
                }
            });
        }
        if !matches!(kind, Kind::Image | Kind::Web) {
            row(ui, "Speed", |ui, label| {
                let slider = slider(ui, &mut look.speed, 25..=200).step_by(5.0);
                dragging |= ui.add(slider).labelled_by(label).dragged();
            });
        }
        if kind == Kind::Video {
            row(ui, "Volume", |ui, label| {
                let slider = slider(ui, &mut look.volume, 0..=100);
                dragging |= ui.add_enabled(self.config.sound, slider).labelled_by(label).dragged();
            });
        }
        if kind == Kind::Web {
            // Windows only lets us switch the sound of a page on and off.
            let mut on = look.volume > 0;
            if ui.add_enabled(self.config.sound, Checkbox::new(&mut on, "Play its sound")).changed()
            {
                look.volume = if on { 100 } else { 0 };
            }
        }
        if matches!(kind, Kind::Video | Kind::Web) && !self.config.sound {
            ui.horizontal(|ui| {
                ui.weak("Sound is off.");
                if ui.button("Turn on").clicked() {
                    self.config.sound = true;
                    self.ask(Request::Sound(true));
                }
            });
        }
        if kind == Kind::Shader {
            let config = &self.config;
            let usual = format!("Default ({} fps)", config.shader_fps);
            let name = |fps: Option<u32>| fps.map_or(usual.clone(), |fps| format!("{fps} fps"));
            row(ui, "Frame rate", |ui, label| {
                ComboBox::from_id_salt("fps")
                    .selected_text(name(look.shader_fps))
                    .show_ui(ui, |ui| {
                        for fps in [None, Some(15), Some(30), Some(60)] {
                            ui.selectable_value(&mut look.shader_fps, fps, name(fps));
                        }
                    })
                    .response
                    .labelled_by(label);
            });
            let usual = format!("Default ({})", resolution(config.shader_divisor).to_lowercase());
            let name = |divisor: Option<u32>| match divisor {
                Some(divisor) => resolution(divisor),
                None => usual.as_str(),
            };
            row(ui, "Resolution", |ui, label| {
                ComboBox::from_id_salt("resolution")
                    .selected_text(name(look.shader_divisor))
                    .show_ui(ui, |ui| {
                        for divisor in [None, Some(1), Some(2), Some(4)] {
                            ui.selectable_value(&mut look.shader_divisor, divisor, name(divisor));
                        }
                    })
                    .response
                    .labelled_by(label);
            });
        }
        if kind == Kind::Shader {
            dragging |= self.shader_controls(ui, path, &mut look);
        }
        let id = ui.scope_id().with("unsent");
        let unsent: Option<(PathBuf, Look)> = ui.data(|data| data.get_temp(id));
        if look != old {
            self.config.set_look(path, look.clone());
        }
        let change = (look != old).then(|| (path.to_path_buf(), look)).or(unsent);
        match change {
            Some(change) if dragging => {
                ui.data_mut(|data| data.insert_temp(id, change));
            }
            Some((path, look)) => {
                ui.data_mut(|data| data.remove::<(PathBuf, Look)>(id));
                self.ask(Request::Look { path, look });
            }
            None => {}
        }
        if self.config.look(path) != Look::default() && ui.button("Reset settings").clicked() {
            self.config.set_look(path, Look::default());
            self.ask(Request::Look { path: path.into(), look: Look::default() });
        }
    }

    /// The values that the shader itself offers. Returns whether one is being dragged.
    fn shader_controls(&mut self, ui: &mut Ui, path: &Path, look: &mut Look) -> bool {
        if self.controls.as_ref().is_none_or(|(known, _)| known != path) {
            let controls = recipe::controls(path);
            self.controls = Some((path.into(), controls.map_err(|error| format!("{error:#}"))));
        }
        let mut dragging = false;
        match &self.controls {
            Some((_, Ok(controls))) => {
                for control in controls {
                    let mut value = *look.controls.get(&control.name).unwrap_or(&control.initial);
                    dragging |= adjust(ui, control, &mut value);
                    if value == control.initial {
                        look.controls.remove(&control.name);
                    } else {
                        look.controls.insert(control.name.clone(), value);
                    }
                }
            }
            Some((_, Err(problem))) => {
                ui.colored_label(ui.visuals().warn_fg_color, problem);
            }
            None => {}
        }
        dragging
    }

    fn add_to_playlist(&mut self, ui: &mut Ui, path: &Path) {
        ui.menu_button("Add to playlist", |ui| {
            let playlists: Vec<_> = self.entries().iter().filter(|e| e.kind.is_none()).collect();
            let mut chosen = None;
            for entry in playlists {
                if ui.button(&entry.name).clicked() {
                    chosen = Some(entry.path.clone());
                }
            }
            let item = Item { path: path.into(), from: None };
            if ui.button("New playlist").clicked() {
                self.create_playlist(Playlist { items: vec![item], ..Playlist::default() });
                ui.close();
            } else if let Some(file) = chosen {
                ui.close();
                match Playlist::load(&file) {
                    Ok(mut playlist) => {
                        let from = playlist.follows_the_day().then_some(12 * 60);
                        playlist.items.push(Item { from, ..item });
                        // Stays here, because the next wallpaper to add is probably close.
                        match playlist.save(&file) {
                            Ok(()) => {
                                let name = backdrift::app::file_name(&file);
                                self.told = Some(format!("Added to {name}."));
                            }
                            Err(error) => self.problem = Some(format!("{error:#}")),
                        }
                        self.reload(true);
                    }
                    Err(error) => self.problem = Some(format!("{error:#}")),
                }
            }
        });
    }

    fn playlist_name(&mut self, ui: &mut Ui, path: &Path) {
        let id = ui.scope_id().with(("name", path));
        let name = backdrift::app::file_name(path);
        let mut text = ui.data(|data| data.get_temp(id)).unwrap_or_else(|| name.clone());
        let mut field = None;
        row(ui, "Name", |ui, label| {
            let edit = TextEdit::singleline(&mut text).desired_width(f32::INFINITY);
            field = Some(text_field(ui, edit).labelled_by(label));
        });
        let Some(field) = field else { return };
        if field.has_focus() || field.changed() {
            ui.data_mut(|data| data.insert_temp(id, text));
        } else if field.lost_focus() {
            ui.data_mut(|data| data.remove::<String>(id));
            if text.trim() != name && !text.trim().is_empty() {
                self.rename_playlist(path, text.trim());
            }
        }
    }

    fn rename_playlist(&mut self, path: &Path, name: &str) {
        let new = path.with_file_name(format!("{name}.{EXTENSION}"));
        let result = if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            Err("A name cannot contain \\ / : * ? \" < > |".to_string())
        } else if new.exists() {
            Err(format!("There already is a playlist called {name}"))
        } else {
            std::fs::rename(path, &new).map_err(|error| format!("Could not rename: {error}"))
        };
        if let Err(problem) = result {
            self.problem = Some(problem);
            return;
        }
        self.replace_everywhere(path, Some(new.clone()));
        self.select(new);
        self.reload(true);
    }

    /// Lets every monitor that shows `old` show `new` instead.
    pub fn replace_everywhere(&mut self, old: &Path, new: Option<PathBuf>) -> Vec<Option<String>> {
        let mut places = Vec::new();
        for (monitor, path) in &mut self.config.monitors {
            if path.as_deref() == Some(old) {
                path.clone_from(&new);
                places.push(Some(monitor.clone()));
                let request = Request::Show { monitor: Some(monitor.clone()), path: new.clone() };
                let _ = self.requests.send(request);
            }
        }
        if self.config.default.as_deref() == Some(old) {
            self.config.default.clone_from(&new);
            let _ = self.requests.send(Request::Default(new));
            places.push(None);
        }
        places
    }

    fn playlist_settings(&mut self, ui: &mut Ui, path: &Path) {
        if self.playlist.as_ref().is_none_or(|(open, _)| open != path) {
            match Playlist::load(path) {
                Ok(playlist) => self.playlist = Some((path.into(), playlist)),
                Err(error) => {
                    ui.colored_label(ui.visuals().warn_fg_color, format!("{error:#}"));
                    return;
                }
            }
        }
        let Some((_, old)) = &self.playlist else { return };
        let mut playlist = old.clone();
        let mut by_day = playlist.follows_the_day();
        let was_by_day = by_day;
        ui.radio_value(&mut by_day, false, "Take turns");
        if !by_day {
            ui.indent("turns", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Every");
                    let minutes = DragValue::new(&mut playlist.minutes).range(1..=1440);
                    ui.add(minutes.suffix(" min"));
                });
                ui.checkbox(&mut playlist.shuffle, "Random order");
            });
        }
        // Times belong to wallpapers, so there have to be some first.
        ui.add_enabled_ui(!playlist.items.is_empty(), |ui| {
            ui.radio_value(&mut by_day, true, "Follow the time of day");
        });
        if by_day != was_by_day {
            let count = playlist.items.len() as u32;
            for (index, item) in playlist.items.iter_mut().enumerate() {
                item.from = by_day.then_some(index as u32 * 24 * 60 / count);
            }
        }
        ui.add_space(8.0);
        if playlist.items.is_empty() {
            ui.label("This playlist is empty. Select a wallpaper and use \"Add to playlist\".");
        }
        let (mut removed, mut raised) = (None, None);
        for (index, item) in playlist.items.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let (area, _) = ui.allocate_exact_size(vec2(64.0, 36.0), Sense::hover());
                    self.draw_picture(ui, &item.path, area, 4.into());
                    ui.vertical(|ui| {
                        let name = backdrift::app::file_name(&item.path);
                        ui.add(Label::new(&name).truncate());
                        ui.horizontal(|ui| {
                            if let Some(from) = &mut item.from {
                                time_of_day(ui, from);
                            } else if ui.add_enabled(index > 0, small("Move up")).clicked() {
                                raised = Some(index);
                            }
                            if ui.add(small("Remove")).clicked() {
                                removed = Some(index);
                            }
                        });
                    });
                });
            });
        }
        if let Some(index) = removed {
            playlist.items.remove(index);
        } else if let Some(index) = raised {
            playlist.items.swap(index, index - 1);
        }
        if self.playlist.as_ref().is_some_and(|(_, old)| *old != playlist) {
            self.save_playlist(path.into(), playlist);
        }
    }

    fn file_actions(&mut self, ui: &mut Ui, path: &Path, missing: bool) {
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!missing, small("Show in folder")).clicked() {
                files::show_in_explorer(path);
            }
            // Only what is in our own folder. Other files belong to the user.
            if path.parent() == Some(&config::library_dir()) && !missing {
                ui.menu_button(RichText::new("Delete").small(), |ui| {
                    if ui.button("Move to Recycle Bin").clicked() {
                        let context = ui.ctx().clone();
                        self.delete(&context, path);
                        ui.close();
                    }
                });
            }
            if self.added.files.iter().any(|file| file == path)
                && ui
                    .add(small("Remove from library"))
                    .on_hover_text("The file itself stays")
                    .clicked()
            {
                self.added.files.retain(|file| file != path);
                self.selected = None;
                self.save_added();
            }
        });
        if let Some(folder) = self.added.folder_of(path) {
            let name = folder.file_name().unwrap_or(folder.as_os_str()).display();
            ui.weak(format!("From the folder {name}. Settings has the list of folders."));
        }
    }
}

pub fn resolution(divisor: u32) -> &'static str {
    match divisor {
        1 => "Full",
        2 => "Half",
        4 => "Quarter",
        _ => "Custom",
    }
}

pub fn small(text: &str) -> Button<'static> {
    Button::new(RichText::new(text).text_style(TextStyle::Small)).min_size(vec2(0.0, 26.0))
}

/// A label with its control next to it, so that all controls line up. The control gets the
/// label, which screen readers use as its name.
pub fn row(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui, Id)) {
    ui.horizontal(|ui| {
        let left = Layout::left_to_right(Align::Center);
        let label = ui.allocate_ui_with_layout(vec2(76.0, 30.0), left, |ui| {
            ui.set_min_width(76.0);
            ui.set_max_width(76.0);
            ui.add(Label::new(label).truncate()).id
        });
        control(ui, label.inner);
    });
}

/// A slider that leaves room for its value.
fn slider<'a, N: Numeric>(ui: &mut Ui, value: &'a mut N, range: RangeInclusive<N>) -> Slider<'a> {
    ui.spacing_mut().slider_width = (ui.available_width() - 72.0).max(60.0);
    Slider::new(value, range).suffix("%")
}

/// One value of a shader. Returns whether it is being dragged.
fn adjust(ui: &mut Ui, control: &Control, value: &mut [f32; 4]) -> bool {
    let name = control.name.replace('_', " ");
    if control.kind == ControlKind::Switch {
        let mut on = value[0] != 0.0;
        ui.checkbox(&mut on, name);
        value[0] = f32::from(on);
        return false;
    }
    let mut dragging = false;
    row(ui, &name, |ui, label| match control.kind {
        ControlKind::Number { whole, min, max } => {
            ui.spacing_mut().slider_width = (ui.available_width() - 72.0).max(60.0);
            let mut number = value[0];
            let slider = Slider::new(&mut number, min..=max);
            let slider = if whole { slider.integer() } else { slider.max_decimals(2) };
            let slider = ui.add(slider).labelled_by(label);
            dragging = slider.dragged();
            // Controls round what they show, which is not a change by the user.
            if slider.changed() {
                value[0] = number;
            }
        }
        ControlKind::Color => {
            let mut color = [0, 1, 2].map(|part| (value[part] * 255.0).round() as u8);
            if ui.color_edit_button_srgb(&mut color).labelled_by(label).changed() {
                for (value, part) in value.iter_mut().zip(color) {
                    *value = part as f32 / 255.0;
                }
                // The picker stays open while dragging, so wait until the button is up again.
                dragging = ui.input(|input| input.pointer.any_down());
            }
        }
        ControlKind::Switch => {}
    });
    dragging
}

/// Edits minutes after midnight as a clock time.
fn time_of_day(ui: &mut Ui, minutes: &mut u32) {
    let id = ui.scope_id().with("time");
    let clock = |minutes: u32| format!("{:02}:{:02}", minutes / 60, minutes % 60);
    let mut text = ui.data(|data| data.get_temp(id)).unwrap_or_else(|| clock(*minutes));
    let label = ui.weak("From");
    let field = TextEdit::singleline(&mut text).desired_width(64.0);
    let field = text_field(ui, field).labelled_by(label.id);
    let value = parse_time(&text);
    if !field.has_focus() && value.is_none() {
        ui.colored_label(ui.visuals().warn_fg_color, "Type a time like 19:30");
    }
    if field.lost_focus()
        && let Some(value) = value
    {
        *minutes = value;
        ui.data_mut(|data| data.remove::<String>(id));
    } else if field.has_focus() || field.lost_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
}

/// Accepts `7:30`, `07.30` and `7`.
fn parse_time(text: &str) -> Option<u32> {
    let mut parts = text.trim().split([':', '.']);
    let hours: u32 = parts.next()?.trim().parse().ok()?;
    let minutes: u32 = parts.next().map_or(Ok(0), |part| part.trim().parse()).ok()?;
    (hours < 24 && minutes < 60 && parts.next().is_none()).then_some(hours * 60 + minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_times_are_understood() {
        assert_eq!(parse_time("7:30"), Some(450));
        assert_eq!(parse_time(" 07.05 "), Some(425));
        assert_eq!(parse_time("22"), Some(1320));
        for wrong in ["", "24:00", "7:60", "1:2:3", "noon"] {
            assert_eq!(parse_time(wrong), None);
        }
    }
}
