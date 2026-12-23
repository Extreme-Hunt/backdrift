//! The window to choose wallpapers and change settings. It only runs while it is open, and asks
//! the background app to make changes, which is the only one to write the settings.

#![windows_subsystem = "windows"]

mod browse;
mod files;
mod panel;
mod previews;
mod recycle;
mod scan;
mod settings;
mod theme;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use backdrift::{
    app::PROBLEMS,
    autostart, builtin,
    config::{self, Config},
    desktop::{self, Monitor},
    log,
    player::Kind,
    playlist::Playlist,
    preview,
    recipe::Control,
    request::{self, Request},
    setup::{LIBRARY_LOCK, LIBRARY_TITLE},
};
use browse::Browse;
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, Context, CornerRadius, FontId, Frame, Key,
    Layout, Margin, Panel, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextStyle, Ui, ViewportBuilder, ViewportCommand, WidgetInfo, pos2, vec2,
};
use files::{Added, Entry};
use previews::{Preview, Previews};
use scan::{Found, Scanner};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        System::{
            Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx},
            Threading::CreateMutexW,
        },
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const TILE_WIDTH: f32 = 180.0;
const GAP: f32 = 14.0;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, source, target] = &arguments[..]
        && flag == "--preview"
    {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // Damaged files may crash the decoder; Windows should not show a message about that.
        unsafe {
            use windows::Win32::System::Diagnostics::Debug::*;
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        }
        return match preview::create(Path::new(source), Path::new(target)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error:#}");
                ExitCode::FAILURE
            }
        };
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let text = windows::core::HSTRING::from(format!("{error:#}"));
            unsafe { MessageBoxW(None, &text, w!("Backdrift"), MB_ICONERROR) };
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    // Held until the process ends.
    let _mutex = unsafe {
        let mutex = CreateMutexW(None, false, &config::shared_name(LIBRARY_LOCK));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(window) = FindWindowW(None, &config::shared_name(LIBRARY_TITLE)) {
                let _ = ShowWindow(window, SW_RESTORE);
                let _ = SetForegroundWindow(window);
            }
            return Ok(());
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        mutex
    };
    log::open(&config::data_dir().join("library.log"));
    let (added, first) = Added::load()?;
    let (look, second) = theme::Look::load()?;
    let notices: Vec<_> = first.into_iter().chain(second).collect();
    start_app()?;
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/backdrift.png"))
        .unwrap_or_default();
    let viewport = ViewportBuilder::default()
        .with_title(config::shared_name(LIBRARY_TITLE).to_string_lossy())
        .with_icon(icon)
        .with_inner_size([1080.0, 700.0])
        .with_min_inner_size([640.0, 420.0]);
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native(
        LIBRARY_TITLE,
        options,
        Box::new(|creation| {
            let mut library = Library::new(&creation.egui_ctx, added, look);
            library.problem = (!notices.is_empty()).then(|| notices.join(" "));
            Ok(Box::new(library))
        }),
    )
    .map_err(|error| anyhow::anyhow!("the window could not be opened: {error}"))
}

/// Starts the background app if it is not running.
fn start_app() -> Result<()> {
    if unsafe { FindWindowW(&config::shared_name(request::CLASS), None) }.is_err() {
        let program = std::env::current_exe()?.with_file_name("backdrift.exe");
        std::process::Command::new(&program)
            .arg("start")
            .spawn()
            .with_context(|| format!("{} could not be started", program.display()))?;
    }
    Ok(())
}

/// Which part of the library to show.
#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Mine,
    BuiltIn,
    Playlists,
}

impl Filter {
    fn has(self, entry: &Entry) -> bool {
        match self {
            Self::All => true,
            Self::Mine => !entry.builtin && entry.kind.is_some(),
            Self::BuiltIn => entry.builtin,
            Self::Playlists => entry.kind.is_none(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Library,
    Browse,
    Settings,
}

/// A file, and what went wrong.
type Deleted = (PathBuf, Result<()>);
type Chosen = Result<Vec<PathBuf>>;

/// What a tile in one of the grids says.
struct Card<'a> {
    name: &'a str,
    line: String,
    is_warning: bool,
    badge: Option<&'a str>,
    selected: bool,
}

/// How many tiles fit next to each other, and how wide they are.
fn tile_size(ui: &Ui) -> (usize, f32) {
    let width = ui.available_width() - 6.0;
    // In a small window, two small tiles say more than a single large one.
    let least = TILE_WIDTH.min((width - GAP) / 2.0).max(130.0);
    let columns = ((width + GAP) / (least + GAP)).floor().max(1.0);
    (columns as usize, (width - GAP * (columns - 1.0)) / columns)
}

/// One of the main parts of the window. Quiet, so that it does not compete with the actions.
fn tab(ui: &mut Ui, view: &mut View, value: View, name: &str) {
    let selected = *view == value;
    let quiet = ui.visuals().weak_text_color();
    let color = if selected { ui.visuals().text_color() } else { quiet };
    let font = FontId::new(16.0, theme::strong());
    let text = ui.painter().layout_no_wrap(name.into(), font, color);
    let (area, response) = ui.allocate_exact_size(vec2(text.size().x + 20.0, 36.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, name));
    if response.clicked() {
        *view = value;
    }
    let accent = theme::accent(ui.visuals()).0;
    if response.has_focus() {
        let corner = ui.visuals().widgets.inactive.corner_radius;
        ui.painter().rect_stroke(area, corner, Stroke::new(2.0, accent), StrokeKind::Inside);
    }
    let color = if response.hovered() { ui.visuals().text_color() } else { color };
    let place = area.center() - text.size() / 2.0;
    ui.painter().galley_with_override_text_color(place, text, color);
    if selected {
        let line =
            Rect::from_min_max(area.left_bottom() + vec2(10.0, -3.0), area.max - vec2(10.0, 0.0));
        ui.painter().rect_filled(line, 1.5, accent);
    }
}

/// A text field with the menu that people expect under the right mouse button.
fn text_field(ui: &mut Ui, field: TextEdit) -> Response {
    let response = ui.add(field);
    if response.has_focus() {
        let edge = Stroke::new(2.0, theme::accent(ui.visuals()).0);
        let corner = ui.visuals().widgets.inactive.corner_radius;
        ui.painter().rect_stroke(response.rect, corner, edge, StrokeKind::Inside);
    }
    response.context_menu(|ui| {
        for (name, command) in [
            ("Cut", ViewportCommand::RequestCut),
            ("Copy", ViewportCommand::RequestCopy),
            ("Paste", ViewportCommand::RequestPaste),
        ] {
            if ui.button(name).clicked() {
                // Only the field with the keyboard focus takes part.
                response.request_focus();
                ui.ctx().send_viewport_cmd(command);
                ui.close();
            }
        }
    });
    response
}

/// A choice in the row below the tabs.
fn chip<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, name: &str) {
    let selected = *current == value;
    let fill = if selected { ui.visuals().widgets.hovered.bg_fill } else { Color32::TRANSPARENT };
    let chip = Button::new(name).corner_radius(15).min_size(vec2(0.0, 30.0)).fill(fill);
    let response = ui.add(chip);
    if selected {
        // Not with `Button::stroke`, because that also changes the size.
        let edge = Stroke::new(2.0, theme::accent(ui.visuals()).0);
        ui.painter().rect_stroke(response.rect, 15, edge, StrokeKind::Inside);
    }
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
    if response.clicked() {
        *current = value;
    }
}

struct Library {
    config: Config,
    config_changed: Option<SystemTime>,
    autostart: bool,
    monitors: Vec<Monitor>,
    /// The monitor to change, or all of them.
    monitor: Option<String>,
    added: Added,
    scanner: Scanner,
    /// What the last look at the library found; nothing yet right after opening.
    found: Option<Found>,
    /// On their way to the Recycle Bin.
    /// With the monitors that showed them.
    deleting: BTreeMap<PathBuf, Vec<Option<String>>>,
    deleted: (Sender<Deleted>, Receiver<Deleted>),
    /// The dialog to choose files is open.
    choosing: bool,
    chosen: (Sender<Chosen>, Receiver<Chosen>),
    /// Folders of which the contents are not known yet.
    new_folders: Vec<PathBuf>,
    previews: Previews,
    view: View,
    filter: Filter,
    section: settings::Section,
    search: String,
    selected: Option<PathBuf>,
    /// Bring the selected wallpaper into view.
    reveal: bool,
    /// The selected playlist, as it is on disk.
    playlist: Option<(PathBuf, Playlist)>,
    /// The adjustable values of the selected shader, or what is wrong with it.
    controls: Option<(PathBuf, Result<Vec<Control>, String>)>,
    program: String,
    browse: Browse,
    look: theme::Look,
    /// The theme has changes that are not saved yet.
    look_changed: bool,
    /// For the theme that the user is making.
    theme_name: String,
    theme_problem: Option<String>,
    requests: Sender<Request>,
    answers: Receiver<Option<String>>,
    /// Wallpapers that the app could not show, and why.
    failed: BTreeMap<PathBuf, String>,
    failed_changed: Option<SystemTime>,
    /// The last thing that went wrong.
    problem: Option<String>,
    /// The last problem that is in the log.
    logged: Option<String>,
    /// Something that went well, but cannot be seen.
    told: Option<String>,
    /// Asks whether the wallpaper should be there after a restart.
    offer_start: bool,
    /// A built-in wallpaper that was just deleted.
    gone: Option<PathBuf>,
    has_all_fonts: bool,
}

impl Library {
    fn new(context: &Context, added: Added, look: theme::Look) -> Self {
        theme::prepare(context);
        look.apply(context);
        // Sending can take a while when the app is busy, which must not freeze the window.
        let (requests, queue) = channel::<Request>();
        let (answer, answers) = channel();
        let repaint = context.clone();
        std::thread::spawn(move || {
            for request in queue {
                let problem = request::send(&request).err().map(|error| format!("{error:#}"));
                let _ = answer.send(problem);
                repaint.request_repaint();
            }
        });
        let mut library = Self {
            config: Config::default(),
            config_changed: None,
            autostart: autostart::is_enabled(),
            monitors: Vec::new(),
            monitor: None,
            browse: Browse::new(context, &added.markets),
            look,
            look_changed: false,
            theme_name: String::new(),
            theme_problem: None,
            added,
            scanner: Scanner::new(context),
            found: None,
            deleting: BTreeMap::new(),
            failed: BTreeMap::new(),
            failed_changed: None,
            told: None,
            logged: None,
            offer_start: false,
            deleted: channel(),
            choosing: false,
            chosen: channel(),
            new_folders: Vec::new(),
            previews: Previews::new(context),
            view: View::Library,
            filter: Filter::All,
            section: settings::Section::General,
            search: String::new(),
            selected: None,
            reveal: true,
            playlist: None,
            controls: None,
            program: String::new(),
            requests,
            answers,
            problem: None,
            gone: None,
            has_all_fonts: false,
        };
        library.reload(true);
        library.selected = library.showing().into_iter().next();
        library
    }

    fn ask(&mut self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// Notices changes made elsewhere: in the tray menu, on the command line, or in the folder.
    /// `changed`: something in the library is known to be different.
    fn reload(&mut self, changed: bool) {
        let saved = std::fs::metadata(config::data_dir().join("config.json"))
            .and_then(|details| details.modified())
            .ok();
        if saved != self.config_changed
            && let Some(config) = Config::peek()
        {
            self.config = config;
            self.config_changed = saved;
        }
        let failed = config::data_dir().join(PROBLEMS);
        let changed_at = std::fs::metadata(&failed).and_then(|details| details.modified()).ok();
        if changed_at != self.failed_changed
            && let Ok(text) = std::fs::read(&failed)
        {
            self.failed = serde_json::from_slice(&text).unwrap_or_default();
            self.failed_changed = changed_at;
        }
        self.monitors = desktop::monitors();
        if !self.monitors.iter().any(|m| Some(&m.id) == self.monitor.as_ref()) {
            self.monitor = None;
        }
        self.scanner.look(&self.added, self.showing(), changed);
    }

    fn entries(&self) -> &[Entry] {
        self.found.as_ref().map_or(&[], |found| &found.entries)
    }

    /// Takes in what was found, chosen or deleted in the background.
    fn catch_up(&mut self, context: &Context) {
        if let Some(found) = self.scanner.take() {
            for folder in std::mem::take(&mut self.new_folders) {
                match found.folders.get(&folder) {
                    Some(0) => {
                        self.problem = Some(format!(
                            "There are no wallpapers in {} yet. New ones will appear by themselves.",
                            folder.display()
                        ));
                    }
                    Some(_) => {}
                    None => self.new_folders.push(folder),
                }
            }
            self.show_all_letters(context, found.entries.iter().map(|entry| entry.name.as_str()));
            // A video that was still being copied, or a shader that the user edited.
            let old: HashMap<_, _> =
                self.entries().iter().map(|entry| (&entry.path, entry.stamp)).collect();
            let changed = found
                .entries
                .iter()
                .filter(|entry| old.get(&entry.path).is_some_and(|stamp| *stamp != entry.stamp));
            let changed: Vec<_> = changed.map(|entry| entry.path.clone()).collect();
            changed.iter().for_each(|path| self.previews.forget(path));
            self.found = Some(found);
        }
        if let Ok(chosen) = self.chosen.1.try_recv() {
            self.choosing = false;
            match chosen {
                Ok(files) => self.add(files),
                Err(error) => self.problem = Some(format!("{error:#}")),
            }
        }
        while let Ok((path, result)) = self.deleted.1.try_recv() {
            let places = self.deleting.remove(&path).unwrap_or_default();
            match result {
                Ok(()) => {
                    if let Some(found) = &mut self.found {
                        found.entries.retain(|entry| entry.path != path);
                    }
                    if self.added.credits.remove(&path).is_some() {
                        self.save_added();
                    }
                    if builtin::is_builtin(&path) {
                        self.gone = Some(path);
                    }
                }
                Err(error) => {
                    if path.is_file() {
                        self.put_back(&path, places);
                    }
                    self.problem = Some(format!("{error:#}."));
                }
            }
            self.reload(true);
        }
        if self.scanner.is_outdated() {
            self.reload(true);
        }
    }

    /// Loads more fonts when one of the texts needs them.
    fn show_all_letters<'a>(
        &mut self,
        context: &Context,
        mut texts: impl Iterator<Item = &'a str>,
    ) {
        if !self.has_all_fonts && texts.any(theme::needs_more_fonts) {
            self.has_all_fonts = true;
            theme::add_more_fonts(context);
        }
    }

    /// Shows a wallpaper again where it was, unless something else is there by now.
    fn put_back(&mut self, path: &Path, places: Vec<Option<String>>) {
        let path = Some(path.to_path_buf());
        for place in places {
            match place {
                Some(monitor) if self.config.monitors.get(&monitor) == Some(&None) => {
                    self.config.monitors.insert(monitor.clone(), path.clone());
                    self.ask(Request::Show { monitor: Some(monitor), path: path.clone() });
                }
                None if self.config.default.is_none() => {
                    self.config.default.clone_from(&path);
                    self.ask(Request::Default(path.clone()));
                }
                _ => {}
            }
        }
    }

    /// Takes a wallpaper off the desktop and moves it to the Recycle Bin.
    fn delete(&mut self, context: &Context, path: &Path) {
        let places = self.replace_everywhere(path, None);
        let place = self.entries().iter().position(|entry| entry.path == path);
        let after = place.and_then(|place| {
            let entries = self.entries();
            entries.get(place + 1).or_else(|| entries.get(place.checked_sub(1)?))
        });
        match after.map(|entry| entry.path.clone()) {
            Some(next) => self.select(next),
            None => self.selected = None,
        }
        self.deleting.insert(path.into(), places);
        let (path, done, context) = (path.to_path_buf(), self.deleted.0.clone(), context.clone());
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let result = files::delete(&path);
            let _ = done.send((path, result));
            context.request_repaint();
        });
    }

    /// Puts deleted wallpapers that came with the app back in the library.
    fn bring_back(&mut self, only: Option<PathBuf>) {
        self.gone = None;
        if let Err(error) = builtin::restore(&config::library_dir(), only.as_deref()) {
            self.problem = Some(format!("{error:#}"));
        }
        if let Some(path) = only {
            self.select(path);
            self.reveal = true;
        }
        self.reload(true);
    }

    /// Offers to bring back all of them, if any are gone.
    fn bring_back_button(&mut self, ui: &mut Ui) {
        let text = match builtin::count_missing(&config::library_dir()) {
            0 => return,
            1 => "Bring back 1 built-in wallpaper".to_string(),
            count => format!("Bring back {count} built-in wallpapers"),
        };
        if ui.button(text).clicked() {
            self.bring_back(None);
            ui.close();
        }
    }

    /// Everything that is on a monitor at the moment.
    fn showing(&self) -> Vec<PathBuf> {
        self.monitors.iter().filter_map(|m| self.config.wallpaper(&m.id)).collect()
    }

    /// Whether `path` is up wherever the next choice would go.
    fn is_showing(&self, path: &Path) -> bool {
        let mut chosen =
            self.monitors.iter().filter(|m| self.monitor.as_ref().is_none_or(|id| *id == m.id));
        let is_up = |m: &Monitor| self.config.wallpaper(&m.id).as_deref() == Some(path);
        chosen.clone().next().is_some() && chosen.all(is_up)
    }

    /// Where `path` is up, if anywhere.
    fn place(&self, path: &Path) -> Option<String> {
        let is_up = |m: &&Monitor| self.config.wallpaper(&m.id).as_deref() == Some(path);
        let on: Vec<_> = self.monitors.iter().filter(is_up).map(|m| m.number.to_string()).collect();
        match on.len() {
            0 => None,
            _ if self.failed.contains_key(path) => Some("Not working".into()),
            count if count == self.monitors.len() => Some("On desktop".into()),
            _ => Some(format!("On display {}", on.join(", "))),
        }
    }

    fn show(&mut self, path: Option<PathBuf>) {
        if let Some(path) = &path {
            self.failed.remove(path);
            self.offer_start = !self.autostart && !self.added.asked_start;
            if Kind::of(path) == Some(Kind::Web) && self.added.pages.insert(path.clone()) {
                self.save_added();
            }
        }
        // Shown at once; the settings file follows a moment later.
        match &self.monitor {
            Some(id) => {
                self.config.monitors.insert(id.clone(), path.clone());
            }
            None => {
                self.config.monitors.clear();
                self.config.default = path.clone();
            }
        }
        self.ask(Request::Show { monitor: self.monitor.clone(), path });
    }

    fn select(&mut self, path: PathBuf) {
        self.selected = Some(path);
        self.playlist = None;
        self.controls = None;
        self.told = None;
    }

    /// Lets the user choose files or folders to add.
    fn choose(&mut self, context: &Context, folders: bool) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        // On its own thread: inside our drawing code, this window would keep redrawing itself and
        // the dialog would never appear.
        let (done, context) = (self.chosen.0.clone(), context.clone());
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let owner = unsafe { FindWindowW(None, &config::shared_name(LIBRARY_TITLE)) }.ok();
            let _ = done.send(files::choose(owner, folders));
            context.request_repaint();
        });
    }

    fn add(&mut self, files: Vec<PathBuf>) {
        let folder = config::library_dir();
        let (mut last, mut changed) = (None, false);
        for file in files {
            if file.is_dir() {
                // Files in it that were added one by one are covered now.
                self.added.files.retain(|known| !known.starts_with(&file));
                if file != folder && self.added.folder_of(&file).is_none() {
                    self.added.folders.retain(|known| !known.starts_with(&file));
                    self.added.folders.push(file.clone());
                    self.new_folders.push(file);
                }
                changed = true;
                continue;
            }
            if !files::is_wallpaper(&file) {
                let name = file.file_name().unwrap_or_default().display();
                self.problem = Some(format!("{name} is not a video, image, shader or web page"));
                continue;
            }
            if file.parent() != Some(&folder)
                && self.added.folder_of(&file).is_none()
                && !self.added.files.contains(&file)
            {
                self.added.files.push(file.clone());
            }
            last = Some(file);
        }
        if changed || last.is_some() {
            self.save_added();
        }
        if let Some(last) = last {
            self.search.clear();
            self.select(last);
            self.reveal = true;
        }
    }

    fn save_added(&mut self) {
        if let Err(error) = self.added.save() {
            self.problem = Some(format!("The library could not be saved: {error:#}"));
        }
        self.reload(true);
    }

    fn save_playlist(&mut self, path: PathBuf, playlist: Playlist) {
        if let Err(error) = playlist.save(&path) {
            self.problem = Some(format!("{error:#}"));
        }
        self.playlist = Some((path, playlist));
        self.reload(true);
    }

    fn create_playlist(&mut self, playlist: Playlist) {
        let path = files::new_playlist();
        self.search.clear();
        self.select(path.clone());
        self.reveal = true;
        self.save_playlist(path, playlist);
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("Add", |ui| {
            if ui.button("Files...").clicked() {
                self.choose(ui.ctx(), false);
                ui.close();
            }
            if ui.button("Folder...").clicked() {
                self.choose(ui.ctx(), true);
                ui.close();
            }
            if ui.button("New playlist").clicked() {
                self.create_playlist(Playlist::default());
                ui.close();
            }
            self.bring_back_button(ui);
        });
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (view, name) in
                [(View::Library, "Library"), (View::Browse, "Browse"), (View::Settings, "Settings")]
            {
                tab(ui, &mut self.view, view, name);
            }
            // Without marketplaces there is nothing to search or manage yet.
            if self.view == View::Settings || self.view == View::Browse && self.browse.is_empty() {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = RichText::new("Search").color(ui.visuals().weak_text_color());
                // What people look for in their own files is nobody else's business.
                let words = match self.view {
                    View::Browse => &mut self.browse.words,
                    _ => &mut self.search,
                };
                let search = TextEdit::singleline(words)
                    .hint_text(hint)
                    .desired_width(180.0)
                    .margin(Margin::symmetric(10, 6));
                let search = text_field(ui, search);
                ui.ctx().accesskit_node_builder(search.id, |node| node.set_label("Search"));
                if ui.input(|input| input.modifiers.command && input.key_pressed(Key::F)) {
                    search.request_focus();
                }
                // The width of this one differs, so it comes last and moves nothing.
                if self.view == View::Browse {
                    self.manage_button(ui);
                } else {
                    self.add_menu(ui);
                }
            });
        });
        match self.view {
            View::Library => self.filters(ui),
            View::Browse => self.browse_bar(ui),
            View::Settings => self.sections(ui),
        }
        let is_choosing = self.view == View::Library || !self.browse.is_empty();
        if self.view != View::Settings && is_choosing && self.monitors.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Show on");
                chip(ui, &mut self.monitor, None, "All displays");
                for monitor in &self.monitors {
                    let (width, height) = (monitor.rect.width(), monitor.rect.height());
                    let text = format!("Display {} ({width} \u{d7} {height})", monitor.number);
                    chip(ui, &mut self.monitor, Some(monitor.id.clone()), &text);
                }
            });
        }
    }

    /// Only offers what is there.
    fn filters(&mut self, ui: &mut Ui) {
        let offered: Vec<_> = [
            (Filter::All, "All"),
            (Filter::Mine, "Added by you"),
            (Filter::BuiltIn, "Built-in"),
            (Filter::Playlists, "Playlists"),
        ]
        .into_iter()
        .filter(|(filter, _)| self.entries().iter().any(|entry| filter.has(entry)))
        .collect();
        if !offered.iter().any(|(filter, _)| *filter == self.filter) {
            self.filter = Filter::All;
        }
        // With one kind of wallpaper there is nothing to choose.
        if offered.len() > 2 {
            ui.horizontal_wrapped(|ui| {
                for (filter, name) in offered {
                    chip(ui, &mut self.filter, filter, name);
                }
            });
        }
    }

    fn has_messages(&self) -> bool {
        self.problem.is_some() || self.told.is_some() || self.offer_start || self.gone.is_some()
    }

    fn messages(&mut self, ui: &mut Ui) {
        if let Some(problem) = self.problem.clone() {
            ui.horizontal_wrapped(|ui| {
                say(ui, RichText::new(problem).color(ui.visuals().warn_fg_color));
                if ui.button("Dismiss").clicked() {
                    self.problem = None;
                }
            });
        }
        if let Some(text) = self.told.clone() {
            ui.horizontal_wrapped(|ui| {
                say(ui, text.into());
                if ui.button("Dismiss").clicked() {
                    self.told = None;
                }
            });
        }
        if self.offer_start {
            ui.horizontal_wrapped(|ui| {
                say(ui, "Should your wallpaper be there after a restart too?".into());
                let yes = ui.button("Start with Windows").clicked();
                let no = ui.button("No, thanks").clicked();
                if yes {
                    self.autostart = true;
                    self.ask(Request::Autostart(true));
                }
                if yes || no {
                    self.offer_start = false;
                    self.added.asked_start = true;
                    self.save_added();
                }
            });
        }
        if let Some(path) = self.gone.clone() {
            ui.horizontal_wrapped(|ui| {
                say(ui, format!("{} is deleted.", backdrift::app::file_name(&path)).into());
                if ui.button("Bring back").clicked() {
                    self.bring_back(Some(path));
                }
                if ui.button("Dismiss").clicked() {
                    self.gone = None;
                }
            });
        }
    }

    fn grid(&mut self, ui: &mut Ui) {
        let search = self.search.trim().to_lowercase();
        let matches = |entry: &Entry| entry.name.to_lowercase().contains(&search);
        let Some(found) = &self.found else {
            ui.weak("Looking for wallpapers");
            return;
        };
        let too_many = found.too_many;
        // Something that was just added must not stay hidden.
        let selected =
            found.entries.iter().find(|entry| Some(&entry.path) == self.selected.as_ref());
        if self.reveal && selected.is_some_and(|entry| !self.filter.has(entry)) {
            self.filter = Filter::All;
        }
        let shown: Vec<usize> = (0..found.entries.len())
            .filter(|index| matches(&found.entries[*index]))
            .filter(|index| self.filter.has(&found.entries[*index]))
            .filter(|index| !self.deleting.contains_key(&found.entries[*index].path))
            .collect();
        if shown.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                if search.is_empty() {
                    ui.label(
                        "No wallpapers yet. Drop videos, images, shaders or whole folders here.",
                    );
                    self.bring_back_button(ui);
                } else {
                    ui.label(format!("No wallpapers match \"{}\".", self.search.trim()));
                    if ui.button("Clear search").clicked() {
                        self.search.clear();
                    }
                }
            });
            return;
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            follow_focus(ui);
            let (columns, tile) = tile_size(ui);
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for row in shown.chunks(columns) {
                ui.horizontal(|ui| {
                    for index in row {
                        self.tile(ui, *index, tile);
                    }
                });
            }
            if too_many {
                ui.weak("There are more wallpapers in your folders than fit here.");
            }
        });
    }

    fn tile(&mut self, ui: &mut Ui, index: usize, width: f32) {
        let entry = &self.entries()[index];
        let (path, name, kind) = (entry.path.clone(), entry.name.clone(), entry.kind);
        let (missing, builtin) = (entry.missing, entry.builtin);
        let selected = self.selected.as_ref() == Some(&path);
        let place = self.place(&path);
        let card = Card {
            name: &name,
            line: match (missing, builtin) {
                (true, _) => "File not found",
                (_, true) => "Built-in",
                _ => kind_name(kind),
            }
            .into(),
            is_warning: missing,
            badge: place.as_deref(),
            selected,
        };
        let response = self.card(ui, width, Ok(&path), card);
        if selected && std::mem::take(&mut self.reveal) {
            response.scroll_to_me(None);
        }
        let enter = response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if response.double_clicked() || (enter && selected) {
            if !missing {
                self.show(Some(path.clone()));
            }
            self.select(path);
        } else if response.clicked() {
            self.select(path);
        }
    }

    /// A picture with a name below it. `picture` is a wallpaper, or a text to show instead.
    fn card(
        &mut self,
        ui: &mut Ui,
        width: f32,
        picture: Result<&Path, &str>,
        card: Card,
    ) -> Response {
        let size = vec2(width, (width * 9.0 / 16.0).round());
        let (area, response) = ui.allocate_exact_size(size + vec2(0.0, 44.0), Sense::click());
        response.widget_info(|| {
            let badge = card.badge.map(|badge| format!(", {badge}")).unwrap_or_default();
            let label = format!("{}, {}{badge}", card.name, card.line);
            WidgetInfo::selected(Role::ListBoxOption, true, card.selected, label)
        });
        if !ui.is_rect_visible(area) {
            return response;
        }

        let visuals = ui.visuals().clone();
        let (accent, on_accent) = theme::accent(&visuals);
        let frame = Rect::from_min_size(area.min, size);
        self.draw_preview(ui, picture, frame);
        let outline = if card.selected {
            Stroke::new(3.0, accent)
        } else if response.hovered() {
            Stroke::new(2.0, visuals.text_color())
        } else {
            Stroke::NONE
        };
        let corners = theme::corners(&visuals);
        let corner = CornerRadius::same(corners);
        ui.painter().rect_stroke(frame, corner, outline, StrokeKind::Inside);
        if let Some(badge) = card.badge {
            let font = FontId::new(12.5, theme::strong());
            let text = ui.painter().layout_no_wrap(badge.into(), font, on_accent);
            let badge =
                Rect::from_min_size(frame.min + vec2(8.0, 8.0), text.size() + vec2(14.0, 6.0));
            ui.painter().rect_filled(badge, CornerRadius::same(corners.div_ceil(2)), accent);
            ui.painter().galley(badge.min + vec2(7.0, 3.0), text, on_accent);
        }
        let line = |ui: &Ui, top: f32, text: String, font: FontId, color: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width - 4.0);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            ui.painter().galley(pos2(area.left() + 2.0, frame.bottom() + top), galley, color);
        };
        let quiet = if card.is_warning { visuals.warn_fg_color } else { visuals.weak_text_color() };
        line(ui, 4.0, card.name.into(), TextStyle::Body.resolve(ui.style()), visuals.text_color());
        line(ui, 23.0, card.line, TextStyle::Small.resolve(ui.style()), quiet);
        response.on_hover_text(card.name)
    }

    /// Fills `area` with the preview, cropped to fit. Playlists show their first wallpapers.
    fn draw_preview(&mut self, ui: &Ui, picture: Result<&Path, &str>, area: Rect) {
        let corners = theme::corners(ui.visuals());
        let corner = CornerRadius::same(corners);
        ui.painter().rect_filled(area, corner, ui.visuals().widgets.inactive.bg_fill);
        let path = match picture {
            Ok(path) => path,
            Err(text) => return note(ui, area, text),
        };
        if Kind::of(path).is_none() {
            let items: Vec<PathBuf> = match &self.playlist {
                Some((open, playlist)) if open == path => {
                    playlist.items.iter().take(4).map(|item| item.path.clone()).collect()
                }
                _ => match Playlist::load(path) {
                    Ok(playlist) => playlist.items.into_iter().take(4).map(|i| i.path).collect(),
                    Err(_) => Vec::new(),
                },
            };
            if items.is_empty() {
                note(ui, area, "Empty playlist");
                return;
            }
            // Four quarters, or fewer parts when there is less to show.
            let columns = if items.len() > 1 { 2 } else { 1 };
            let rows = items.len().div_ceil(columns);
            let size = vec2(area.width() / columns as f32, area.height() / rows as f32);
            for (index, item) in items.iter().enumerate() {
                let place = vec2((index % columns) as f32, (index / columns) as f32);
                let mut part = Rect::from_min_size(area.min + place * size, size);
                if index + 1 == items.len() {
                    part.max.x = area.max.x;
                }
                // Only the outer corners are round.
                let round = |x: bool, y: bool| if x && y { corners } else { 0 };
                let (left, top) = (part.min.x == area.min.x, part.min.y == area.min.y);
                let right = part.max.x >= area.max.x - 1.0;
                let bottom = part.max.y >= area.max.y - 1.0;
                let round_corners = CornerRadius {
                    nw: round(left, top),
                    ne: round(right, top),
                    sw: round(left, bottom),
                    se: round(right, bottom),
                };
                self.draw_picture(ui, item, part, round_corners);
            }
            return;
        }
        self.draw_picture(ui, path, area, corner);
    }

    /// A web page is a program, so it only runs after the user chose it.
    fn may_run(&self, path: &Path) -> bool {
        Kind::of(path) != Some(Kind::Web)
            || self.added.pages.contains(path)
            || self.added.files.iter().any(|file| file == path)
            || self.showing().iter().any(|file| file == path)
    }

    fn draw_picture(&mut self, ui: &Ui, path: &Path, area: Rect, corner: CornerRadius) {
        if !self.may_run(path) {
            return note(ui, area, "Web page");
        }
        match self.previews.get(ui.ctx(), path) {
            Preview::Loading => note(ui, area, "Loading"),
            Preview::Failed => note(ui, area, "No preview"),
            Preview::Ready(texture) => {
                let (size, shape) = (texture.resolution_vec2(), area.width() / area.height());
                let part =
                    vec2((size.y * shape / size.x).min(1.0), (size.x / shape / size.y).min(1.0));
                let shown = Rect::from_center_size(pos2(0.5, 0.5), part);
                egui::Image::new(texture).uv(shown).corner_radius(corner).paint_at(ui, area);
            }
        }
    }
}

/// A message that screen readers read aloud when it appears.
fn say(ui: &mut Ui, text: RichText) {
    let label = ui.label(text);
    ui.ctx().accesskit_node_builder(label.id, |node| node.set_live(egui::accesskit::Live::Polite));
}

fn keyboard() -> egui::Id {
    egui::Id::unique("uses the keyboard")
}

/// Remembers whether the user moves around with the keyboard or with the mouse.
fn watch_keyboard(context: &Context) {
    let used = context.input(|input| {
        let keys = [Key::Tab, Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight];
        if input.pointer.any_pressed() {
            Some(false)
        } else {
            keys.iter().any(|key| input.key_pressed(*key)).then_some(true)
        }
    });
    if let Some(used) = used {
        context.data_mut(|data| data.insert_temp(keyboard(), used));
    }
}

/// What has the keyboard focus, if the user needs to see that.
fn focused(context: &Context) -> Option<Response> {
    if !context.data(|data| data.get_temp(keyboard())).unwrap_or(false) {
        return None;
    }
    context.read_response(context.memory(|memory| memory.focused())?)
}

/// Scrolls to whatever gets the keyboard focus. Call this first inside a scrolling part.
fn follow_focus(ui: &Ui) {
    let Some(focused) = focused(ui.ctx()) else { return };
    let last = ui.scope_id().with("followed");
    if ui.data(|data| data.get_temp(last)) == Some(focused.id) {
        return;
    }
    ui.data_mut(|data| data.insert_temp(last, focused.id));
    // Only what is in a scrolling part can be cut off, and this one is next to the others.
    let is_cut_off = focused.interact_rect != focused.rect;
    let is_here = focused.layer_id == ui.layer_id()
        && ui.clip_rect().x_range().contains(focused.rect.center().x);
    if is_cut_off && is_here {
        ui.scroll_to_rect(focused.rect.expand(GAP), None);
    }
}

/// Around whatever has the keyboard focus. In the colour of the text, because buttons can have the
/// accent colour themselves.
fn draw_focus(context: &Context) {
    let Some(focused) = focused(context).filter(|f| f.interact_rect.is_positive()) else { return };
    let style = context.global_style();
    let corner = style.visuals.menu_corner_radius;
    let edge = Stroke::new(2.0, style.visuals.text_color());
    let painter = context.layer_painter(focused.layer_id);
    painter.rect_stroke(focused.interact_rect.expand(2.0), corner, edge, StrokeKind::Outside);
}

fn note(ui: &Ui, area: Rect, text: &str) {
    let font = TextStyle::Small.resolve(ui.style());
    let color = ui.visuals().text_color();
    ui.painter().text(area.center(), Align2::CENTER_CENTER, text, font, color);
}

fn kind_name(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::Video) => "Video",
        Some(Kind::Shader) => "Shader",
        Some(Kind::Image) => "Image",
        Some(Kind::Gif) => "GIF",
        Some(Kind::Web) => "Web page",
        None => "Playlist",
    }
}

/// The one button on a panel that stands out.
fn main_button(ui: &Ui, text: &str) -> Button<'static> {
    let (fill, color) = theme::accent(ui.visuals());
    let text = RichText::new(text).color(color).family(theme::strong());
    Button::new(text).fill(fill).min_size(vec2(0.0, 34.0))
}

impl eframe::App for Library {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        watch_keyboard(&context);
        for problem in self.answers.try_iter() {
            self.problem = problem.or(self.problem.take());
        }
        let dropped: Vec<PathBuf> = context.input(|input| {
            input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect()
        });
        if !dropped.is_empty() {
            self.add(dropped);
        }
        // Nothing moves in this window, so it only looks around once a second.
        let now = context.input(|input| input.time);
        let id = egui::Id::unique("last look");
        if now - context.data(|data| data.get_temp::<f64>(id)).unwrap_or(-1.0) >= 1.0 {
            context.data_mut(|data| data.insert_temp(id, now));
            self.reload(false);
        }
        self.catch_up(&context);
        self.browse_news(&context);
        let typed = [self.search.clone(), self.browse.words.clone()];
        self.show_all_letters(&context, typed.iter().map(String::as_str));
        if self.problem != self.logged {
            self.logged.clone_from(&self.problem);
            if let Some(problem) = &self.problem {
                log::write(problem);
            }
        }
        if self.look_changed && !context.input(|input| input.pointer.any_down()) {
            self.look_changed = false;
            if let Err(error) = self.look.save() {
                self.problem = Some(format!("The theme could not be saved: {error:#}"));
            }
        }
        context.request_repaint_after(Duration::from_secs(1));

        let fill = ui.visuals().panel_fill;
        let side = ui.visuals().faint_bg_color;
        let bar = Frame::new().fill(fill).inner_margin(Margin::symmetric(20, 12));
        Panel::top("bar").frame(bar).show_separator_line(false).show(ui, |ui| {
            self.top_bar(ui);
        });
        // At the bottom, so that a new message does not push away what the user is looking at.
        if self.has_messages() {
            let bar = Frame::new().fill(side).inner_margin(Margin::symmetric(20, 10));
            Panel::bottom("messages").frame(bar).show(ui, |ui| self.messages(ui));
        }
        let main = Frame::new().fill(fill).inner_margin(Margin {
            left: 20,
            right: 12,
            top: 2,
            bottom: 12,
        });
        match self.view {
            View::Settings => {
                CentralPanel::default().frame(main).show(ui, |ui| self.settings(ui));
            }
            View::Browse if self.browse.is_empty() => {
                CentralPanel::default().frame(main).show(ui, |ui| self.first_market(ui));
            }
            view => {
                let frame = Frame::new().fill(side).inner_margin(Margin::same(20));
                let width = if ui.available_width() < 860.0 { 280.0 } else { 340.0 };
                Panel::right("details")
                    .frame(frame)
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(width)
                    .show(ui, |ui| match view {
                        View::Browse => self.browse_details(ui),
                        _ => self.details(ui),
                    });
                CentralPanel::default().frame(main).show(ui, |ui| match view {
                    View::Browse => self.browse_grid(ui),
                    _ => self.grid(ui),
                });
            }
        }
        draw_focus(&context);
        if context.input(|input| !input.raw.hovered_files.is_empty()) {
            let area = context.content_rect();
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
            let painter = context.layer_painter(layer);
            painter.rect_filled(area, 0.0, fill.gamma_multiply(0.9));
            let (font, color) = (FontId::new(20.0, theme::strong()), ui.visuals().text_color());
            painter.text(area.center(), Align2::CENTER_CENTER, "Drop to add", font, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput};

    fn frame(context: &Context, text: &mut String, events: Vec<Event>) -> (FullOutput, Rect) {
        let mut area = Rect::NOTHING;
        let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)));
        let input = RawInput { screen_rect: screen, events, ..RawInput::default() };
        let mut output = context.run_ui(input, |ui| {
            area = text_field(ui, TextEdit::singleline(text)).rect;
        });
        output.textures_delta.clear();
        (output, area)
    }

    fn click(at: Pos2, button: PointerButton) -> Vec<Event> {
        let press =
            |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        vec![Event::PointerMoved(at), press(true), press(false)]
    }

    #[test]
    fn right_click_menu_pastes_into_the_field() {
        let context = Context::default();
        theme::prepare(&context);
        let mut text = String::new();
        let (_, area) = frame(&context, &mut text, vec![]);
        // Looks for the button under each point below the click.
        let mut asked = false;
        for step in 0..30 {
            let at = area.center() + vec2(20.0, 4.0 + step as f32 * 5.0);
            let right = click(area.center(), PointerButton::Secondary);
            frame(&context, &mut text, right);
            frame(&context, &mut text, vec![]);
            let (output, _) = frame(&context, &mut text, click(at, PointerButton::Primary));
            let mut commands = output.viewport_output.values().flat_map(|view| &view.commands);
            if commands.any(|command| matches!(command, ViewportCommand::RequestPaste)) {
                asked = true;
                break;
            }
        }
        assert!(asked, "there is no way to paste");
        // What the window does next with the clipboard.
        frame(&context, &mut text, vec![Event::Paste("https://example.com".into())]);
        assert_eq!(text, "https://example.com");
    }

    /// Draws one control with something next to and below it, and says where those are.
    fn places(
        context: &Context,
        events: Vec<Event>,
        draw: &mut dyn FnMut(&mut Ui) -> Rect,
    ) -> [Rect; 3] {
        let mut places = [Rect::NOTHING; 3];
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0)));
        let input = egui::RawInput { events, screen_rect, ..Default::default() };
        let mut output = context.run_ui(input, |ui| {
            CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    places[0] = draw(ui);
                    places[1] = ui.label("next").rect;
                });
                places[2] = ui.label("below").rect;
            });
        });
        output.textures_delta.clear();
        places
    }

    #[test]
    fn nothing_moves_when_the_user_clicks() {
        type Draw = Box<dyn FnMut(&mut Ui) -> Rect>;
        let (mut chosen, mut on, mut radio, mut pick) = (0, false, 0, 0);
        let (mut number, mut dragged, mut color) = (50, 50, [90u8, 120, 200]);
        let (mut text, mut view, mut combo) = (String::from("text"), View::Library, 0);
        let controls: Vec<(&str, Draw)> = vec![
            (
                "pill",
                Box::new(move |ui| {
                    chip(ui, &mut chosen, 1, "Added by you");
                    ui.min_rect()
                }),
            ),
            (
                "tab",
                Box::new(move |ui| {
                    tab(ui, &mut view, View::Settings, "Settings");
                    ui.min_rect()
                }),
            ),
            ("button", Box::new(|ui| ui.button("Dismiss").rect)),
            ("main button", Box::new(|ui| ui.add(main_button(ui, "Show")).rect)),
            ("checkbox", Box::new(move |ui| ui.checkbox(&mut on, "Sound").rect)),
            ("radio button", Box::new(move |ui| ui.radio_value(&mut radio, 1, "Turns").rect)),
            ("choice", Box::new(move |ui| ui.selectable_value(&mut pick, 1, "Fit").rect)),
            (
                "slider",
                Box::new(move |ui| {
                    ui.add(egui::Slider::new(&mut number, 50..=50));
                    ui.min_rect()
                }),
            ),
            (
                "number",
                Box::new(move |ui| ui.add(egui::DragValue::new(&mut dragged).range(50..=50)).rect),
            ),
            ("colour", Box::new(move |ui| ui.color_edit_button_srgb(&mut color).rect)),
            (
                "list",
                Box::new(move |ui| {
                    let list = egui::ComboBox::from_id_salt("list").selected_text("Default");
                    list.show_ui(ui, |ui| ui.selectable_value(&mut combo, 1, "Other")).response.rect
                }),
            ),
            ("menu", Box::new(|ui| ui.menu_button("Delete", |ui| ui.label("x")).response.rect)),
            (
                "text field",
                Box::new(move |ui| {
                    text_field(ui, TextEdit::singleline(&mut text).desired_width(100.0)).rect
                }),
            ),
        ];
        let mut moved = Vec::new();
        for (name, mut draw) in controls {
            let context = Context::default();
            theme::prepare(&context);
            places(&context, vec![], &mut draw);
            let still = places(&context, vec![], &mut draw);
            let at = still[0].left_center() + vec2(12.0, 0.0);
            let press = |pressed| {
                let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
                vec![Event::PointerButton { pos: at, button, pressed, modifiers }]
            };
            let away = vec![Event::PointerMoved(pos2(590.0, 390.0))];
            for (when, events) in [
                ("hovered", vec![Event::PointerMoved(at)]),
                ("pressed", press(true)),
                ("clicked", press(false)),
                ("left", away),
            ] {
                places(&context, events, &mut draw);
                let now = places(&context, vec![], &mut draw);
                for (what, (now, still)) in
                    ["size", "next", "below"].iter().zip(now.iter().zip(&still))
                {
                    if now != still {
                        moved.push(format!("{name} {when}: {what} {still:?} -> {now:?}"));
                    }
                }
            }
        }
        assert!(moved.is_empty(), "\n{}", moved.join("\n"));
    }
}
