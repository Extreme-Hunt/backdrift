//! The Browse tab: wallpapers from marketplaces. Nothing is contacted before it is opened.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use backdrift::{
    commons::{self, Query},
    config, log,
    market::{self, Item, List, Place},
    player::Kind,
};
use eframe::egui::{
    Button, Context, Label, ProgressBar, Rect, RichText, Role, ScrollArea, Sense, TextEdit, Ui,
    WidgetInfo, vec2,
};

use crate::{
    Card, GAP, Library, View, chip,
    files::{self, Credit},
    main_button,
    panel::small,
    text_field, tile_size,
};

/// A few at a time, because a slow answer must not hold up the others.
const PREVIEW_WORKERS: usize = 4;
const LIST_WORKERS: usize = 3;
/// More than fit on a large screen. Anything above that was scrolled past.
const MOST_WANTED: usize = 60;

/// Which marketplace, and which wallpaper in it.
type Key = (String, String);

struct Market {
    /// As the user typed it.
    address: String,
    place: Place,
    /// Nothing while it loads.
    list: Option<Result<List, String>>,
}

impl Market {
    fn name(&self) -> String {
        match &self.list {
            _ if self.place == Place::Commons => "Wikimedia Commons".into(),
            Some(Ok(list)) if !list.name.is_empty() => list.name.clone(),
            _ => self.address.clone(),
        }
    }
}

enum Job {
    List(Place),
    Search(Query, Arc<AtomicBool>),
}

/// The address of the marketplace, where it is, and the name of the preview.
type Wanted = Arc<(Mutex<VecDeque<(String, Place, String)>>, Condvar)>;

enum News {
    List(Place, Result<List, String>),
    Preview(Place, String, Option<PathBuf>),
    Download(Key, Box<Item>, Result<PathBuf, String>),
    Found(Query, Result<List, String>),
}

struct Download {
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

/// What we asked Wikimedia Commons.
#[derive(Default)]
struct Search {
    pictures: bool,
    topic: usize,
    /// The words in the search field, and since when.
    words: String,
    typed: Option<Instant>,
    asked: Option<Query>,
    cancel: Arc<AtomicBool>,
    is_loading_more: bool,
}

pub struct Browse {
    /// In the search field.
    pub words: String,
    search: Search,
    markets: Vec<Market>,
    opened: bool,
    /// Only this one, by address.
    only: Option<String>,
    selected: Option<Key>,
    /// Shows the list of marketplaces instead of a wallpaper.
    managing: bool,
    address: String,
    /// The one that is being added, until it turns out to work.
    adding: Option<Market>,
    problem: Option<String>,
    previews: HashMap<(String, String), Option<PathBuf>>,
    asked: HashSet<(String, String)>,
    downloads: HashMap<Key, Download>,
    jobs: Sender<Job>,
    wanted: Wanted,
    news: (Sender<News>, Receiver<News>),
}

/// How long somebody must not type before we search.
const TYPING: Duration = Duration::from_millis(700);

fn preview_folder() -> PathBuf {
    config::data_dir().join("market")
}

/// Waits for a preview to fetch, and fetches it.
fn next_preview(wanted: &Wanted) -> Option<News> {
    let (queue, ready) = &**wanted;
    let mut queue = ready.wait_while(queue.lock().ok()?, |queue| queue.is_empty()).ok()?;
    // The newest is the most likely to still be on screen.
    let (_, place, name) = queue.pop_back()?;
    drop(queue);
    let file = place.preview(&name, &preview_folder());
    if let Err(error) = &file {
        log::write(&format!("no preview from {name}: {error:#}"));
    }
    Some(News::Preview(place, name, file.ok()))
}

/// Waits for a list to fetch, and fetches it. None when the window closes.
fn next_job(queue: &Mutex<Receiver<Job>>) -> Option<News> {
    let job = queue.lock().ok()?.recv().ok()?;
    Some(match job {
        Job::List(place) => {
            let list = place.load().map_err(|error| format!("{error:#}"));
            News::List(place, list)
        }
        Job::Search(query, cancel) => {
            let list = query.load(&cancel).map_err(|error| format!("{error:#}"));
            News::Found(query, list)
        }
    })
}

impl Browse {
    pub fn new(context: &Context, addresses: &[String]) -> Self {
        let (jobs, queue) = channel();
        let browse = Self::idle(jobs, addresses);
        let queue = Arc::new(Mutex::new(queue));
        for index in 0..PREVIEW_WORKERS + LIST_WORKERS {
            let (news, context) = (browse.news.0.clone(), context.clone());
            let (wanted, queue) = (browse.wanted.clone(), queue.clone());
            std::thread::spawn(move || {
                if index == 0 {
                    market::clean_downloads();
                    market::clean(&preview_folder());
                    market::clean(&config::data_dir().join("previews"));
                }
                let next = || {
                    if index < PREVIEW_WORKERS { next_preview(&wanted) } else { next_job(&queue) }
                };
                while let Some(answer) = next() {
                    if news.send(answer).is_err() {
                        break;
                    }
                    context.request_repaint();
                }
            });
        }
        browse
    }

    /// Without anybody who does the jobs.
    fn idle(jobs: Sender<Job>, addresses: &[String]) -> Self {
        let markets = addresses.iter().filter_map(|address| {
            let place = Place::parse(address).ok()?;
            Some(Market { address: address.clone(), place, list: None })
        });
        Self {
            words: String::new(),
            wanted: Wanted::default(),
            search: Search::default(),
            markets: markets.collect(),
            opened: false,
            only: None,
            selected: None,
            managing: false,
            address: String::new(),
            adding: None,
            problem: None,
            previews: HashMap::new(),
            asked: HashSet::new(),
            downloads: HashMap::new(),
            jobs,
            news: channel(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.markets.is_empty()
    }

    fn load_all(&mut self) {
        self.opened = true;
        self.asked.clear();
        // Those that did not work get another chance.
        self.previews.retain(|_, file| file.is_some());
        for market in &mut self.markets {
            market.list = None;
            if market.place == Place::Commons {
                self.search.asked = None;
            } else {
                let _ = self.jobs.send(Job::List(market.place.clone()));
            }
        }
    }

    /// Asks Wikimedia Commons for what the user wants to see, unless that is already there.
    fn search(&mut self, context: &Context, words: &str) {
        let Some(market) = self.markets.iter_mut().find(|m| m.place == Place::Commons) else {
            return;
        };
        let search = &mut self.search;
        if search.words != words {
            search.words = words.to_string();
            search.typed = Some(Instant::now());
        }
        let wanted = Query {
            words: words.to_string(),
            pictures: search.pictures && !words.is_empty(),
            topic: if words.is_empty() { search.topic } else { 0 },
            from: None,
        };
        if search.asked.as_ref() == Some(&wanted) {
            return;
        }
        market.list = None;
        search.asked = None;
        search.cancel.store(true, Ordering::Relaxed);
        search.is_loading_more = false;
        // Not for every letter.
        let waited = search.typed.map_or(TYPING, |typed| typed.elapsed());
        if !words.is_empty() && waited < TYPING {
            context.request_repaint_after(TYPING - waited);
            return;
        }
        search.cancel = Arc::default();
        search.asked = Some(wanted.clone());
        let _ = self.jobs.send(Job::Search(wanted, search.cancel.clone()));
    }

    fn search_more(&mut self, from: &str) {
        let Some(asked) = &self.search.asked else { return };
        self.search.is_loading_more = true;
        let query = Query { from: Some(from.to_string()), ..asked.clone() };
        let _ = self.jobs.send(Job::Search(query, self.search.cancel.clone()));
    }

    fn market(&self, address: &str) -> Option<&Market> {
        self.markets.iter().find(|market| market.address == address)
    }

    fn item(&self, (address, id): &Key) -> Option<&Item> {
        let list = self.market(address)?.list.as_ref()?.as_ref().ok()?;
        list.items.iter().find(|item| item.id() == id)
    }

    /// The preview on this PC, once it is there. The first time, this starts fetching it.
    fn preview(&mut self, address: &str, item: &Item) -> Result<PathBuf, &'static str> {
        let Some(name) = &item.preview else { return Err("No preview") };
        let key = (address.to_string(), name.clone());
        match self.previews.get(&key) {
            Some(Some(path)) => return Ok(path.clone()),
            Some(None) => return Err("No preview"),
            None => {}
        }
        if let Some(market) = self.market(address) {
            let wanted = (address.to_string(), market.place.clone(), name.clone());
            let (queue, ready) = &*self.wanted;
            if self.asked.insert(key)
                && let Ok(mut queue) = queue.lock()
            {
                queue.push_back(wanted);
                if queue.len() > MOST_WANTED
                    && let Some((address, _, name)) = queue.pop_front()
                {
                    self.asked.remove(&(address, name));
                }
                ready.notify_one();
            }
        }
        Err("Loading")
    }

    fn download(&mut self, context: &Context, key: Key) {
        let Some(item) = self.item(&key).cloned() else { return };
        let Some(place) = self.market(&key.0).map(|market| market.place.clone()) else { return };
        let (done, cancel) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let download = Download { done: done.clone(), cancel: cancel.clone() };
        self.downloads.insert(key.clone(), download);
        let (news, context) = (self.news.0.clone(), context.clone());
        std::thread::spawn(move || {
            let result = place.download(&item, &config::library_dir(), &done, &cancel);
            let result = result.map_err(|error| format!("{} was not added: {error:#}.", item.name));
            let _ = news.send(News::Download(key, Box::new(item), result));
            context.request_repaint();
        });
    }
}

impl Library {
    /// Takes in what the threads of the Browse tab have found.
    pub fn browse_news(&mut self, context: &Context) {
        self.take_news();
        if !self.has_all_fonts {
            let lists = self.browse.markets.iter().filter_map(|m| m.list.as_ref()?.as_ref().ok());
            let items = lists.flat_map(|list| &list.items);
            if items.flat_map(|i| [&i.name, &i.author]).any(|t| crate::theme::needs_more_fonts(t)) {
                self.has_all_fonts = true;
                crate::theme::add_more_fonts(context);
            }
        }
    }

    fn take_news(&mut self) {
        let browse = &mut self.browse;
        while let Ok(news) = browse.news.1.try_recv() {
            match news {
                News::List(place, list) => {
                    if let Some(mut market) = browse.adding.take_if(|market| market.place == place)
                    {
                        match list {
                            Ok(list) => {
                                self.added.markets.push(market.address.clone());
                                browse.only = Some(market.address.clone());
                                browse.address.clear();
                                browse.managing = false;
                                browse.selected = None;
                                browse.words.clear();
                                market.list = Some(Ok(list));
                                browse.markets.push(market);
                                if let Err(error) = self.added.save() {
                                    let text = "The marketplace could not be saved";
                                    self.problem = Some(format!("{text}: {error:#}"));
                                }
                            }
                            Err(error) => {
                                let mut text = format!("{error}.");
                                if error.starts_with(market::NOT_HERE) {
                                    text += " Is it an ordinary website with wallpapers? Then \
                                             download one there and drag it into this window.";
                                }
                                browse.problem = Some(text);
                            }
                        }
                        continue;
                    }
                    for market in browse.markets.iter_mut().filter(|market| market.place == place) {
                        market.list = Some(list.clone());
                    }
                }
                News::Found(query, list) => {
                    // Not when something else is wanted by now.
                    let first = Query { from: None, ..query.clone() };
                    let market = browse.markets.iter_mut().find(|m| m.place == Place::Commons);
                    let Some(market) = market.filter(|_| browse.search.asked == Some(first)) else {
                        continue;
                    };
                    browse.search.is_loading_more &= query.from.is_none();
                    match (&mut market.list, list) {
                        (Some(Ok(known)), Ok(more)) if query.from.is_some() => {
                            let ids: HashSet<String> =
                                known.items.iter().map(|item| item.id().to_string()).collect();
                            let new = more.items.into_iter().filter(|i| !ids.contains(i.id()));
                            known.items.extend(new);
                            known.next = more.next;
                        }
                        (Some(Ok(_)), Err(error)) if query.from.is_some() => {
                            self.problem = Some(format!("{error}."));
                        }
                        (_, list) => market.list = Some(list),
                    }
                }
                News::Preview(place, name, file) => {
                    for market in browse.markets.iter().filter(|market| market.place == place) {
                        browse
                            .previews
                            .insert((market.address.clone(), name.clone()), file.clone());
                    }
                }
                News::Download(key, item, result) => {
                    let download = browse.downloads.remove(&key);
                    let cancelled = download.is_some_and(|d| d.cancel.load(Ordering::Relaxed));
                    match result {
                        Ok(path) => {
                            let credit = Credit {
                                id: item.id().to_string(),
                                author: item.author,
                                license: item.license,
                                page: item.page,
                            };
                            self.added.credits.insert(path, credit);
                            if let Err(error) = self.added.save() {
                                let text = "The library could not be saved";
                                self.problem = Some(format!("{text}: {error:#}"));
                            }
                            self.scanner.outdate();
                        }
                        Err(_) if cancelled => {}
                        Err(error) => self.problem = Some(error),
                    }
                }
            }
        }
    }

    pub fn browse_bar(&mut self, ui: &mut Ui) {
        let browse = &mut self.browse;
        if browse.markets.len() < 2 {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            chip(ui, &mut browse.only, None, "All marketplaces");
            for market in &browse.markets {
                chip(ui, &mut browse.only, Some(market.address.clone()), &market.name());
            }
        });
    }

    pub fn browse_grid(&mut self, ui: &mut Ui) {
        if !self.browse.opened {
            self.browse.load_all();
        }
        let has_commons = self.browse.markets.iter().any(|market| {
            let only = &self.browse.only;
            market.place == Place::Commons && only.as_ref().is_none_or(|o| *o == market.address)
        });
        if has_commons {
            let words = self.browse.words.trim().to_string();
            self.browse.search(ui.ctx(), &words);
            self.commons_bar(ui);
        }
        let words = self.browse.words.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let chosen =
            |market: &&Market| self.browse.only.as_ref().is_none_or(|only| *only == market.address);
        let markets: Vec<&Market> = self.browse.markets.iter().filter(chosen).collect();
        let loading = markets.iter().any(|market| market.list.is_none());
        let failed: Vec<(String, String)> = markets
            .iter()
            .filter_map(|market| {
                Some((market.name(), market.list.as_ref()?.as_ref().err()?.clone()))
            })
            .collect();
        let matches = |item: &&Item| {
            has(&item.name) || has(&item.author) || item.tags.iter().any(|tag| has(tag))
        };
        // The address, the name, and what is in it.
        let shown: Vec<(String, String, Vec<Item>)> = markets
            .iter()
            .filter_map(|market| {
                let items = &market.list.as_ref()?.as_ref().ok()?.items;
                let items: Vec<Item> = items
                    .iter()
                    .filter(|item| market.place == Place::Commons || matches(item))
                    .cloned()
                    .collect();
                Some((market.address.clone(), market.name(), items))
            })
            .filter(|(_, _, items)| !items.is_empty())
            .collect();
        let has_names = markets.len() > 1;
        let next = markets
            .iter()
            .filter(|market| market.place == Place::Commons)
            .find_map(|market| market.list.as_ref()?.as_ref().ok()?.next.clone());

        for (name, error) in &failed {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, format!("{name}: {error}."));
                if ui.button("Try again").clicked() {
                    self.browse.load_all();
                }
            });
        }
        if shown.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                if loading {
                    ui.label("Loading wallpapers");
                } else if !words.is_empty() {
                    ui.label(format!("No wallpapers match \"{}\".", self.browse.words.trim()));
                    if ui.button("Clear search").clicked() {
                        self.browse.words.clear();
                    }
                } else if failed.is_empty() {
                    ui.label("There are no wallpapers here yet.");
                }
            });
            if let Some(next) = next {
                ui.vertical_centered(|ui| self.more_button(ui, &next));
            }
            return;
        }
        ScrollArea::vertical().id_salt("browse").auto_shrink(false).show(ui, |ui| {
            crate::follow_focus(ui);
            let (columns, width) = tile_size(ui);
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for (address, name, items) in &shown {
                if has_names {
                    ui.label(RichText::new(name).heading());
                }
                for row in items.chunks(columns) {
                    ui.horizontal(|ui| {
                        for item in row {
                            self.offer(ui, address, item, width);
                        }
                    });
                }
            }
            if loading {
                ui.weak("Loading more");
            } else if let Some(next) = next {
                self.more_button(ui, &next);
            }
        });
    }

    /// Topics, or the kind of file when there are words to search for.
    fn commons_bar(&mut self, ui: &mut Ui) {
        let search = &mut self.browse.search;
        ui.horizontal_wrapped(|ui| {
            ui.weak("Wikimedia Commons:");
            if self.browse.words.trim().is_empty() {
                for (index, (name, _)) in commons::TOPICS.iter().enumerate() {
                    chip(ui, &mut search.topic, index, name);
                }
            } else {
                chip(ui, &mut search.pictures, false, "Videos");
                chip(ui, &mut search.pictures, true, "Pictures");
            }
        });
        ui.add_space(8.0);
    }

    fn more_button(&mut self, ui: &mut Ui, next: &str) {
        let busy = self.browse.search.is_loading_more;
        let text = if busy { "Loading" } else { "Show more" };
        if ui.add_enabled(!busy, Button::new(text)).clicked() {
            self.browse.search_more(next);
        }
    }

    /// Where an item is in the library, if it was downloaded.
    fn owned(&self, item: &Item) -> Option<PathBuf> {
        market::find(item, &config::library_dir()).or_else(|| self.added.downloaded(item.id()))
    }

    fn offer(&mut self, ui: &mut Ui, address: &str, item: &Item, width: f32) {
        let key = (address.to_string(), item.id().to_string());
        let kind = crate::kind_name(Kind::of(item.files[0].name.as_ref()));
        // Only what is on screen, so that nobody downloads hundreds of pictures for nothing.
        let area = Rect::from_min_size(ui.next_widget_position(), vec2(width, width));
        let is_visible = ui.is_rect_visible(area);
        let picture = if is_visible { self.browse.preview(address, item) } else { Err("Loading") };
        let mine = is_visible && self.owned(item).is_some();
        let line = match item.author.as_str() {
            "" => kind.to_string(),
            author => format!("{kind} by {author}"),
        };
        let selected = !self.browse.managing && self.browse.selected.as_ref() == Some(&key);
        let card = Card {
            name: &item.name,
            line,
            is_warning: false,
            badge: match self.browse.downloads.contains_key(&key) {
                true => Some("Downloading"),
                false => mine.then_some("In library"),
            },
            selected,
        };
        let response = self.card(ui, width, picture.as_deref().map_err(|text| *text), card);
        if response.clicked() {
            self.browse.selected = Some(key);
            self.browse.managing = false;
        }
    }

    pub fn browse_details(&mut self, ui: &mut Ui) {
        if self.browse.managing {
            ScrollArea::vertical().id_salt("markets").auto_shrink(false).show(ui, |ui| {
                crate::follow_focus(ui);
                self.marketplaces(ui);
            });
            return;
        }
        let key = self.browse.selected.clone();
        let Some((key, item)) =
            key.and_then(|key| Some((key.clone(), self.browse.item(&key)?.clone())))
        else {
            ui.label("Select a wallpaper to see more about it.");
            return;
        };
        ScrollArea::vertical().id_salt("offer").auto_shrink(false).show(ui, |ui| {
            crate::follow_focus(ui);
            let width = ui.available_width();
            let size = vec2(width, (width * 9.0 / 16.0).round());
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let picture = self.browse.preview(&key.0, &item);
            self.draw_preview(ui, picture.as_deref().map_err(|text| *text), area);
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(&item.name).heading()).wrap());
            self.offer_button(ui, &key, &item);
            ui.add_space(8.0);
            let or = |text: &str, other: &str| {
                if text.is_empty() { other.to_string() } else { text.to_string() }
            };
            let from = self.browse.market(&key.0).map(Market::name).unwrap_or_default();
            let kind = crate::kind_name(Kind::of(item.files[0].name.as_ref()));
            ui.spacing_mut().interact_size.y = 0.0;
            for (name, value) in [
                ("Maker", or(&item.author, "Not given")),
                ("License", or(&item.license, "Not given")),
                (
                    "Type",
                    match (total(&item), item.files[0].sha256.is_empty()) {
                        (0, _) => kind.to_string(),
                        (size, true) => format!("{kind}, about {}", size_text(size)),
                        (size, false) => format!("{kind}, {}", size_text(size)),
                    },
                ),
                ("From", from),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{name}:"));
                    ui.label(value);
                });
            }
            if let Some(page) = &item.page
                && ui.button("Open its web page").on_hover_text(page).clicked()
            {
                files::open_page(page);
            }
        });
    }

    fn offer_button(&mut self, ui: &mut Ui, key: &Key, item: &Item) {
        let width = ui.available_width();
        if let Some(download) = self.browse.downloads.get(key) {
            let (done, all) = (download.done.load(Ordering::Relaxed), total(item));
            let part = done as f32 / all.max(1) as f32;
            let bar = ui.add(ProgressBar::new(part).desired_height(8.0));
            bar.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, "Download"));
            // Not every size is known, or exact.
            ui.label(match all {
                0 => size_text(done),
                _ => format!("{} of {}", size_text(done), size_text(all.max(done))),
            });
            if ui.button("Cancel").clicked() {
                download.cancel.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if let Some(path) = self.owned(item) {
            if self.is_showing(&path) {
                ui.label("This is on your desktop.");
            } else if ui.add_sized([width, 34.0], main_button(ui, "Show on desktop")).clicked() {
                self.show(Some(path.clone()));
            }
            if ui.button("Go to it in your library").clicked() {
                self.view = View::Library;
                self.search.clear();
                self.select(path);
                self.reveal = true;
            }
        } else if ui.add_sized([width, 34.0], main_button(ui, "Download")).clicked() {
            self.browse.download(ui.ctx(), key.clone());
        }
    }

    fn marketplaces(&mut self, ui: &mut Ui) {
        let browse = &mut self.browse;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Marketplaces").heading());
            if ui.button("Close").clicked() {
                browse.managing = false;
            }
        });
        let mut removed = None;
        for market in &browse.markets {
            ui.add_space(6.0);
            ui.add(Label::new(RichText::new(market.name()).family(crate::theme::strong())).wrap());
            if market.address != market.name() {
                ui.add(Label::new(RichText::new(&market.address).weak()).truncate());
            }
            match &market.list {
                _ if market.place == Place::Commons => {
                    ui.weak("Free videos and photos, searched online");
                }
                None => {
                    ui.weak("Loading");
                }
                Some(Ok(list)) => {
                    let mut text = match list.items.len() {
                        1 => "1 wallpaper".to_string(),
                        count => format!("{count} wallpapers"),
                    };
                    if list.skipped > 0 {
                        text += &format!(", {} left out because of mistakes", list.skipped);
                    }
                    ui.weak(text);
                }
                Some(Err(error)) => {
                    ui.colored_label(ui.visuals().warn_fg_color, format!("{error}."));
                }
            }
            let remove = ui.add(small("Remove"));
            if remove.on_hover_text("Wallpapers that you downloaded stay").clicked() {
                removed = Some(market.address.clone());
            }
        }
        ui.add_space(6.0);
        if !browse.markets.is_empty() && ui.button("Refresh").clicked() {
            browse.load_all();
        }

        if let Some(address) = removed {
            browse.markets.retain(|market| market.address != address);
            browse.previews.retain(|(from, _), _| *from != address);
            browse.asked.retain(|(from, _)| *from != address);
            if browse.only.as_ref() == Some(&address) {
                browse.only = None;
            }
            self.added.markets.retain(|known| *known != address);
            self.save_added();
        }

        ui.add_space(14.0);
        self.commons_offer(ui);
        ui.label(RichText::new("Add a marketplace").heading());
        self.add_market(ui);
    }

    /// Explains Browse to people who do not have a marketplace yet.
    pub fn first_market(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            crate::follow_focus(ui);
            ui.set_max_width(480.0);
            ui.add_space(14.0);
            ui.label(RichText::new("Find wallpapers from other people").heading());
            ui.add_space(4.0);
            self.commons_offer(ui);
            ui.label(RichText::new("Marketplaces").heading());
            ui.label(
                "A marketplace is a collection of wallpapers that somebody made for Backdrift. Add \
                 one, and its wallpapers appear here to look at and download.",
            );
            ui.add_space(14.0);
            self.add_market(ui);
        });
    }

    /// Lets people turn on Wikimedia Commons, if they have not.
    fn commons_offer(&mut self, ui: &mut Ui) {
        if self.browse.markets.iter().any(|market| market.place == Place::Commons) {
            return;
        }
        ui.label(RichText::new("Wikimedia Commons").heading());
        ui.label(
            "Free videos and photos from the library behind Wikipedia. You do not need an account.",
        );
        ui.weak("Wikimedia can see what you search for, and your internet address.");
        if ui.add(main_button(ui, "Turn on")).clicked() {
            self.add_commons();
        }
        ui.add_space(18.0);
    }

    fn add_commons(&mut self) {
        let address = commons::ADDRESS.to_string();
        let market = Market { address: address.clone(), place: Place::Commons, list: None };
        self.browse.markets.push(market);
        self.browse.only = Some(address.clone());
        self.browse.managing = false;
        self.browse.selected = None;
        self.browse.words.clear();
        self.browse.address.clear();
        self.added.markets.push(address);
        self.save_added();
    }

    fn add_market(&mut self, ui: &mut Ui) {
        let browse = &mut self.browse;
        let label = ui.label("Web address, or a folder on this PC");
        let hint = RichText::new("github.com/name/wallpapers").weak();
        let field =
            TextEdit::singleline(&mut browse.address).hint_text(hint).desired_width(f32::INFINITY);
        let field = text_field(ui, field).labelled_by(label.id);
        if field.changed() {
            browse.problem = None;
        }
        let enter =
            field.lost_focus() && ui.input(|input| input.key_pressed(eframe::egui::Key::Enter));
        if let Some(problem) = &browse.problem {
            ui.add(Label::new(RichText::new(problem).color(ui.visuals().warn_fg_color)).wrap());
        }
        let busy = browse.adding.is_some();
        let text = if busy { "Looking" } else { "Add" };
        if (ui.add_enabled(!busy, Button::new(text)).clicked() || enter) && !busy {
            let address = browse.address.trim().to_string();
            match Place::parse(&address) {
                Err(error) => browse.problem = Some(format!("{error:#}")),
                Ok(place) if browse.markets.iter().any(|market| market.place == place) => {
                    browse.problem = Some("You already have this marketplace.".into());
                }
                Ok(Place::Commons) => return self.add_commons(),
                Ok(place) => {
                    browse.problem = None;
                    let _ = browse.jobs.send(Job::List(place.clone()));
                    browse.adding = Some(Market { address, place, list: None });
                }
            }
        }
        ui.weak(
            "Only add marketplaces that you trust. Backdrift does not check what is in them, and \
             their owners can see your internet address.",
        );
    }

    pub fn manage_button(&mut self, ui: &mut Ui) {
        let managing = self.browse.managing;
        if ui.add(Button::new("Marketplaces").selected(managing)).clicked() {
            self.browse.managing = !managing;
        }
    }
}

fn total(item: &Item) -> u64 {
    item.files.iter().map(|part| part.size).sum()
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browse() -> Browse {
        Browse::idle(channel().0, &[commons::ADDRESS.to_string()])
    }

    #[test]
    fn a_search_that_was_changed_back_starts_again() {
        let (mut browse, context) = (browse(), Context::default());
        browse.search(&context, "");
        let first = browse.search.asked.clone();
        assert!(first.is_some());
        browse.search(&context, "rain");
        assert_eq!(browse.search.asked, None, "waits until the user stops typing");
        browse.search(&context, "");
        assert_eq!(browse.search.asked, first);
    }

    #[test]
    fn only_the_newest_previews_wait() {
        let mut browse = browse();
        for number in 0..MOST_WANTED + 5 {
            let mut item: Item = serde_json::from_str(r#"{"name": "Rain", "files": []}"#).unwrap();
            item.preview = Some(format!("{number}.jpg"));
            assert!(browse.preview(commons::ADDRESS, &item).is_err());
        }
        let queue = browse.wanted.0.lock().unwrap();
        assert_eq!(queue.len(), MOST_WANTED);
        assert_eq!(queue.back().unwrap().2, format!("{}.jpg", MOST_WANTED + 4));
        // Those that were dropped are asked for again when they come into view.
        assert_eq!(browse.asked.len(), MOST_WANTED);
    }
}
