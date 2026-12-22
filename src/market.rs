//! Marketplaces: a `marketplace.json` that lists wallpapers, with the files next to it. It can be
//! on any https address, or in a folder. Everything in it comes from strangers.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    commons, config,
    net::{self, Checksum},
    player::Kind,
    preview, recipe,
};

const FILE: &str = "marketplace.json";
/// What people read when they add the address of an ordinary website.
pub const NOT_HERE: &str = "There is no Backdrift marketplace at";
/// The folder for downloads that are not complete yet.
const UNFINISHED: &str = ".downloads";
const VERSION: u32 = 1;
const FORBIDDEN: &str = "<>:\"/\\|?*";
const MAX_LIST: u64 = 4 << 20;
const MAX_ITEMS: usize = 2000;
pub const MAX_PREVIEW: u64 = 4 << 20;
const MAX_IMAGE: u64 = 100 << 20;
const MAX_VIDEO: u64 = 2 << 30;

/// Where a marketplace is.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The address of the list.
    Web(String),
    Folder(PathBuf),
    /// Wikimedia Commons, which has no list, but is searched.
    Commons,
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub name: String,
    pub items: Vec<Item>,
    /// How many could not be used.
    pub skipped: usize,
    /// Where the rest starts, if this is not everything.
    pub next: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    /// The page of the maker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// The wallpaper itself, and then the other passes if it is a shader.
    pub files: Vec<Part>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    /// Where it is, if not next to the list under its own name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Without a checksum, this is only about right, or 0.
    pub size: u64,
    /// Always there in a marketplace. Wikimedia Commons does not have it.
    pub sha256: String,
}

impl Item {
    /// Different for every wallpaper of a marketplace.
    pub fn id(&self) -> &str {
        let main = &self.files[0];
        if main.sha256.is_empty() { main.url.as_deref().unwrap_or_default() } else { &main.sha256 }
    }
}

#[derive(Serialize, Deserialize)]
struct Text {
    backdrift: u32,
    #[serde(default)]
    name: String,
    /// Read one by one, so that a mistake in one does not hide the others.
    wallpapers: Vec<serde_json::Value>,
}

impl Place {
    /// Understands what people paste: a folder, a web address, or a page on GitHub.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim().trim_matches('"');
        ensure!(!text.is_empty(), "Type or paste an address first.");
        let folder = Path::new(text);
        if folder.is_absolute() {
            let folder = if folder.ends_with(FILE) { folder.parent() } else { Some(folder) };
            return Ok(Self::Folder(folder.unwrap_or(Path::new(text)).into()));
        }
        let mut url =
            if text.contains("://") { text.to_string() } else { format!("https://{text}") };
        if url.strip_prefix("https://").and_then(|url| url.split('/').next())
            == Some(commons::ADDRESS)
        {
            return Ok(Self::Commons);
        }
        if let Some(path) = url.strip_prefix("https://github.com/") {
            let mut parts = path.trim_end_matches('/').splitn(5, '/');
            let (owner, project) = (parts.next(), parts.next());
            let (Some(owner), Some(project)) = (owner, project) else {
                bail!("This is not the address of a GitHub project.");
            };
            let project = project.trim_end_matches(".git");
            let rest = match (parts.next(), parts.next(), parts.next()) {
                (Some("tree" | "blob"), Some(branch), Some(path)) => format!("{branch}/{path}"),
                (Some("tree" | "blob"), Some(branch), None) => branch.into(),
                _ => "HEAD".into(),
            };
            url = format!("https://raw.githubusercontent.com/{owner}/{project}/{rest}");
        }
        if !url.to_ascii_lowercase().ends_with(".json") {
            url = format!("{}/{FILE}", url.trim_end_matches('/'));
        }
        ensure!(net::is_allowed(&url), "The address must start with https://");
        Ok(Self::Web(url))
    }

    fn open(&self, name: &str) -> Result<Source> {
        match self {
            Self::Folder(folder) => {
                let mut path = folder.clone();
                for part in name.split('/') {
                    ensure!(is_plain(part), "{name} is not a file in the marketplace");
                    path.push(part);
                }
                Ok(Source::File(path))
            }
            Self::Commons => {
                ensure!(commons::is_file(name), "{name} is not on Wikimedia Commons");
                Ok(Source::Web(name.into()))
            }
            Self::Web(list) if name.contains("://") => {
                // A page on the internet must not make us look around on this PC or near it.
                let good = net::is_allowed(name) && (!net::is_nearby(name) || net::is_nearby(list));
                ensure!(good, "{name} is not an https address");
                Ok(Source::Web(name.into()))
            }
            Self::Web(list) => {
                ensure!(!name.starts_with('/'), "{name} is not next to the list");
                let folder = list.rsplit_once('/').map_or(list.as_str(), |(folder, _)| folder);
                Ok(Source::Web(format!("{folder}/{}", encode(name))))
            }
        }
    }

    pub fn load(&self) -> Result<List> {
        let mut text = Vec::new();
        let result = self.open_list()?.read(MAX_LIST, &AtomicBool::new(false), |bytes| {
            text.extend_from_slice(bytes);
            Ok(())
        });
        if let Self::Web(url) = self {
            // Ordinary websites answer with an error, or with a page.
            let refused = result.as_ref().err().and_then(|error| error.downcast_ref());
            let is_error = refused.is_some_and(|r: &net::Refused| (400..500).contains(&r.status));
            let is_page = text.trim_ascii_start().starts_with(b"<");
            if is_error || is_page {
                let host = url.split('/').nth(2).unwrap_or(url);
                bail!("{NOT_HERE} {host}");
            }
        }
        result?;
        read(&text)
    }

    fn open_list(&self) -> Result<Source> {
        match self {
            Self::Web(url) => Ok(Source::Web(url.clone())),
            _ => self.open(FILE),
        }
    }

    /// Fetches the preview of an item, or returns where it is on this PC.
    pub fn preview(&self, name: &str, folder: &Path) -> Result<PathBuf> {
        let source = self.open(name)?;
        let Source::Web(url) = &source else {
            let Source::File(path) = source else { unreachable!() };
            return Ok(path);
        };
        let mut sum = Checksum::new()?;
        sum.add(url.as_bytes())?;
        let extension = Path::new(name).extension().unwrap_or_default();
        let target = folder.join(sum.finish()?).with_extension(extension);
        config::mark_used(&target);
        if !target.is_file() {
            fs::create_dir_all(folder)?;
            let mut content = Vec::new();
            let cancel = AtomicBool::new(false);
            let _turn = match self {
                Self::Commons => Some(commons::turn(&commons::PREVIEW, &cancel)?),
                _ => None,
            };
            source.read(MAX_PREVIEW, &AtomicBool::new(false), |bytes| {
                content.extend_from_slice(bytes);
                Ok(())
            })?;
            config::write_safely(&target, &content)?;
        }
        Ok(target)
    }

    /// Downloads an item into `library` and returns the new file. It only gets there when all of
    /// its files are complete and exactly what the list promised.
    pub fn download(
        &self,
        item: &Item,
        library: &Path,
        done: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<PathBuf> {
        if let Some(path) = find(item, library) {
            return Ok(path);
        }
        let main = item.files.first().context("this wallpaper has no files")?;
        if item.files.len() > 1 && item.files.iter().any(|part| library.join(&part.name).exists()) {
            // The passes of a shader refer to each other by name, so those cannot get another one.
            bail!("Your library already has another {}. Rename or delete it first", main.name);
        }
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        // In the library, because files cannot simply be moved between drives.
        let folder = library.join(UNFINISHED).join(format!("{}-{number}", std::process::id()));
        let result = self.fetch(item, &folder, done, cancel).and_then(|()| {
            fs::create_dir_all(library)?;
            // The wallpaper itself comes last, so that it is never there without the rest.
            let mut moved = Vec::new();
            let result = item.files[1..].iter().try_for_each(|part| {
                let target = library.join(&part.name);
                config::move_new(&folder.join(&part.name), &target)?;
                moved.push(target);
                Ok(())
            });
            let has_parts = item.files.len() > 1;
            let result = result.and_then(|()| place(&folder.join(&main.name), library, !has_parts));
            if result.is_err() {
                moved.iter().for_each(|part| drop(fs::remove_file(part)));
            }
            result
        });
        let _ = fs::remove_dir_all(&folder);
        // Only works when there is nothing else in it.
        let _ = fs::remove_dir(library.join(UNFINISHED));
        result
    }

    fn fetch(
        &self,
        item: &Item,
        folder: &Path,
        done: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let _turn = match self {
            Self::Commons => Some(commons::turn(&commons::WALLPAPER, cancel)?),
            _ => None,
        };
        fs::create_dir_all(folder)?;
        for part in &item.files {
            let source = self.open(part.url.as_deref().unwrap_or(&part.name))?;
            let mut file = File::create(folder.join(&part.name))?;
            let mut sum = Checksum::new()?;
            let is_known = !part.sha256.is_empty();
            let limit = if is_known { part.size } else { MAX_VIDEO };
            source.read(limit, cancel, |bytes| {
                sum.add(bytes)?;
                file.write_all(bytes)?;
                done.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                Ok(())
            })?;
            file.sync_all()?;
            ensure!(
                !is_known || sum.finish()?.eq_ignore_ascii_case(&part.sha256),
                "{} is damaged, or not the file that the marketplace describes",
                part.name
            );
        }
        Ok(())
    }
}

enum Source {
    Web(String),
    File(PathBuf),
}

impl Source {
    fn read(
        &self,
        limit: u64,
        cancel: &AtomicBool,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let path = match self {
            Self::Web(url) => return net::get_patiently(url, limit, cancel, sink),
            Self::File(path) => path,
        };
        let mut file =
            File::open(path).with_context(|| format!("{} cannot be opened", path.display()))?;
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0;
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                return Ok(());
            }
            total += read as u64;
            ensure!(total <= limit, "the file is larger than it should be");
            ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
            sink(&buffer[..read])?;
        }
    }
}

/// Where an item is in the library, if it is there.
pub fn find(item: &Item, library: &Path) -> Option<PathBuf> {
    let main = item.files.first()?;
    let path = library.join(&main.name);
    if main.sha256.is_empty() {
        // Nothing to recognise it by. The library remembers where such files came from.
        return None;
    }
    let is_same = |path: &Path| fs::metadata(path).is_ok_and(|file| file.len() == main.size);
    if is_same(&path) {
        return Some(path);
    }
    numbered(&path).take_while(|path| path.exists()).find(|path| is_same(path))
}

/// Moves a finished download to the library. A file that is there already, perhaps since a moment
/// ago, is never replaced.
fn place(file: &Path, library: &Path, may_rename: bool) -> Result<PathBuf> {
    let target = library.join(file.file_name().context("no name")?);
    let others = numbered(&target).take_while(|_| may_rename);
    for target in std::iter::once(target.clone()).chain(others) {
        match config::move_new(file, &target) {
            Ok(()) => return Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| format!("could not save {}", target.display()));
            }
        }
    }
    bail!("Your library already has a file with this name")
}

/// `Rain (2).mp4`, `Rain (3).mp4` and so on.
fn numbered(path: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let path = path.to_path_buf();
    (2..100).map(move |number| path.with_file_name(format!("{stem} ({number}).{extension}")))
}

fn read(text: &[u8]) -> Result<List> {
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    let text: Text = serde_json::from_slice(text).context("this is not a Backdrift marketplace")?;
    ensure!(text.backdrift <= VERSION, "this marketplace needs a newer version of Backdrift");
    let total = text.wallpapers.len();
    let items: Vec<Item> = text
        .wallpapers
        .into_iter()
        .take(MAX_ITEMS)
        .filter_map(|value| serde_json::from_value(value).ok())
        .filter_map(check)
        .collect();
    Ok(List { name: tidy(&text.name), skipped: total - items.len(), items, next: None })
}

/// Refuses anything that is not a plain, reasonably sized wallpaper.
fn check(mut item: Item) -> Option<Item> {
    let main = item.files.first()?;
    let kind = Kind::of(Path::new(&main.name)).filter(|kind| *kind != Kind::Web)?;
    let limit = match kind {
        Kind::Video => MAX_VIDEO,
        Kind::Shader => recipe::MAX_SOURCE,
        _ => MAX_IMAGE,
    };
    // Other files must be recognisable as a part of this one, such as Rain.water.glsl.
    let (stem, extension) = main.name.rsplit_once('.')?;
    let belongs = |part: &Part| {
        let inner = part.name.strip_prefix(stem).and_then(|rest| rest.strip_prefix('.'));
        let inner = inner.and_then(|rest| rest.strip_suffix(extension)?.strip_suffix('.'));
        kind == Kind::Shader && inner.is_some_and(|inner| !inner.is_empty() && !inner.contains('.'))
    };
    let mut names = HashSet::new();
    let good = item.files.len() <= recipe::MAX_PASSES
        && item.files[1..].iter().all(belongs)
        && item.files.iter().all(|part| {
            is_plain(&part.name)
                && names.insert(part.name.to_lowercase())
                && (1..=limit).contains(&part.size)
                && part.sha256.len() == 64
                && part.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
    if !good {
        return None;
    }
    item.name = tidy(&item.name);
    if item.name.is_empty() {
        item.name = tidy(stem);
    }
    item.author = tidy(&item.author);
    item.license = tidy(&item.license);
    item.tags.truncate(20);
    item.tags.iter_mut().for_each(|tag| *tag = tidy(tag));
    item.page = item.page.filter(|page| page.starts_with("https://") && net::is_allowed(page));
    item.preview = item.preview.filter(|name| {
        let extension = Path::new(name).extension().and_then(|extension| extension.to_str());
        matches!(extension, Some("jpg" | "jpeg" | "png" | "webp"))
    });
    Some(item)
}

/// A name for a file that is close to `name`.
pub fn safe_name(name: &str, extension: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !is_hidden(*c)).take(100).collect();
    let name = name.replace(|c| FORBIDDEN.contains(c), "_");
    let name = format!("{}.{extension}", name.trim_matches(['.', ' ']));
    is_plain(&name).then_some(name)
}

/// Whether this is just the name of a file, on every version of Windows.
fn is_plain(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let is_device = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|port| {
            device.strip_prefix(port).is_some_and(|number| number.chars().count() == 1)
        });
    (1..=120).contains(&name.chars().count())
        && !is_device
        && !name.starts_with(['.', ' '])
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| is_hidden(c) || FORBIDDEN.contains(c))
}

/// Characters that cannot be seen, or that turn the text around them the other way.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
}

pub fn tidy(text: &str) -> String {
    let text: String = text.chars().filter(|c| !is_hidden(*c)).take(80).collect();
    text.trim().into()
}

pub fn encode(name: &str) -> String {
    let mut result = String::new();
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                result.push(byte as char)
            }
            _ => result.push_str(&format!("%{byte:02X}")),
        }
    }
    result
}

/// Makes or updates the list of a folder with wallpapers, and their previews. Names, makers and
/// licenses that are already in the list stay. Returns something to tell the user.
pub fn pack(folder: &Path) -> Result<String> {
    let list = folder.join(FILE);
    let mut text = match fs::read(&list) {
        Ok(bytes) => serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes))
            .with_context(|| format!("{} has a mistake in it", list.display()))?,
        Err(_) => {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Text { backdrift: VERSION, name, wallpapers: Vec::new() }
        }
    };
    let mut items: Vec<Item> = Vec::new();
    for value in text.wallpapers {
        items.push(serde_json::from_value(value).context("a wallpaper in the list has a mistake")?);
    }
    let mut files: Vec<PathBuf> =
        fs::read_dir(folder)?.flatten().map(|entry| entry.path()).collect();
    files.retain(|path| {
        Kind::of(path).is_some_and(|kind| kind != Kind::Web) && !config::is_part(path)
    });
    files.sort();
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // Files that are elsewhere stay in the list, files that are gone do not.
    items.retain(|item| {
        item.files.first().is_some_and(|main| {
            main.url.is_some() || files.iter().any(|path| name(path) == main.name)
        })
    });
    fs::create_dir_all(folder.join("previews"))?;
    let mut unusable = Vec::new();
    for path in &files {
        let mut parts = Vec::new();
        for path in std::iter::once(path.clone()).chain(config::parts(path)) {
            let (mut sum, mut size) = (Checksum::new()?, 0);
            Source::File(path.clone()).read(u64::MAX, &AtomicBool::new(false), |bytes| {
                size += bytes.len() as u64;
                sum.add(bytes)
            })?;
            parts.push(Part { name: name(&path), url: None, size, sha256: sum.finish()? });
        }
        let index = items.iter().position(|item| item.files[0].name == parts[0].name);
        let index = index.unwrap_or_else(|| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            items.push(Item { name, ..Item::default() });
            items.len() - 1
        });
        // Files that are somewhere else as well keep that address.
        for part in &mut parts {
            let known = items[index].files.iter().find(|known| known.name == part.name);
            part.url = known.and_then(|known| known.url.clone());
        }
        items[index].files = parts;
        let target = format!("previews/{}.jpg", items[index].files[0].name);
        match preview::create(path, &folder.join(&target)) {
            Ok(()) => items[index].preview = Some(target),
            Err(error) => unusable.push(format!("{}: {error:#}", name(path))),
        }
        if check(items[index].clone()).is_none() {
            unusable.push(format!("{}: the name or size is not accepted", name(path)));
        }
    }
    let unnamed: Vec<_> = items
        .iter()
        .filter(|item| item.author.is_empty() || item.license.is_empty())
        .map(|item| item.name.as_str())
        .collect();
    let mut message = format!("{} has {} wallpapers.", list.display(), items.len());
    if !unnamed.is_empty() {
        message += &format!("\nFill in \"author\" and \"license\" for: {}", unnamed.join(", "));
    }
    if !unusable.is_empty() {
        message += &format!("\nProblems:\n  {}", unusable.join("\n  "));
    }
    text.wallpapers = items.iter().map(serde_json::to_value).collect::<Result<_, _>>()?;
    config::write_safely(&list, serde_json::to_string_pretty(&text)?.as_bytes())?;
    Ok(message)
}

/// Removes what is left of earlier downloads.
pub fn clean_downloads() {
    let _ = fs::remove_dir_all(config::library_dir().join(UNFINISHED));
}

/// Removes previews that were not used for a month.
pub fn clean(previews: &Path) {
    let old = std::time::Duration::from_secs(30 * 24 * 3600);
    for entry in fs::read_dir(previews).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|file| file.modified()).ok();
        if age.and_then(|time| time.elapsed().ok()).is_some_and(|age| age > old) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn list(files: &str) -> List {
        let text = format!(
            r#"{{"backdrift": 1, "name": "Test", "wallpapers": [{{"name": "A", "files": [{files}]}}]}}"#
        );
        read(text.as_bytes()).unwrap()
    }

    fn part(name: &str, size: u64) -> String {
        let name = serde_json::to_string(name).unwrap();
        format!(r#"{{"name": {name}, "size": {size}, "sha256": "{SUM}"}}"#)
    }

    #[test]
    fn addresses_are_understood() {
        let web = |text: &str| match Place::parse(text).unwrap() {
            Place::Web(url) => url,
            other => panic!("{other:?}"),
        };
        let raw = "https://raw.githubusercontent.com/some/one";
        assert_eq!(web("example.com/walls/"), "https://example.com/walls/marketplace.json");
        assert_eq!(web("https://example.com/my.json"), "https://example.com/my.json");
        assert_eq!(web("github.com/some/one"), format!("{raw}/HEAD/marketplace.json"));
        assert_eq!(
            web("github.com/some/one/tree/main/x"),
            format!("{raw}/main/x/marketplace.json")
        );
        assert_eq!(Place::parse(r"C:\walls").unwrap(), Place::Folder(r"C:\walls".into()));
        assert!(Place::parse("http://example.com").is_err());
        assert!(Place::parse(" ").is_err());
    }

    #[test]
    fn only_plain_wallpapers_are_accepted() {
        assert_eq!(list(&part("Rain.mp4", 3)).items.len(), 1);
        let passes = [part("Rain.glsl", 3), part("Rain.water.glsl", 3)].join(",");
        assert_eq!(list(&passes).items.len(), 1);
        for bad in [
            part("evil.exe", 3),
            part("page.html", 3),
            part(r"..\Rain.mp4", 3),
            part("../Rain.mp4", 3),
            part("C:Rain.mp4", 3),
            part("Rain.mp4:x.mp4", 3),
            part("con.mp4", 3),
            part("Rain\u{202E}gpj.mp4", 3),
            part("Rain.mp4", 0),
            part("Rain.mp4", MAX_VIDEO + 1),
            part("Rain.glsl", recipe::MAX_SOURCE + 1),
            [part("Rain.glsl", 3), part("Other.glsl", 3)].join(","),
            [part("Rain.glsl", 3), part("Rain.x.exe", 3)].join(","),
            [part("Rain.glsl", 3), part("Rain.x.glsl", 3), part("Rain.X.glsl", 3)].join(","),
            part("Rain.mp4", 3).replace(SUM, "123"),
            String::new(),
        ] {
            let list = list(&bad);
            assert_eq!((list.items.len(), list.skipped), (0, 1), "{bad}");
        }
    }

    #[test]
    fn files_stay_inside_the_marketplace() {
        let web = Place::Web("https://example.com/walls/marketplace.json".into());
        let url = |name: &str| match web.open(name) {
            Ok(Source::Web(url)) => url,
            _ => "refused".into(),
        };
        assert_eq!(url("My rain.mp4"), "https://example.com/walls/My%20rain.mp4");
        assert_eq!(url("https://other.com/a.mp4"), "https://other.com/a.mp4");
        assert_eq!(url("http://other.com/a.mp4"), "refused");
        assert_eq!(url("http://127.0.0.1/a.mp4"), "refused");
        assert_eq!(url("file:///C:/a.mp4"), "refused");
        let folder = Place::Folder(r"C:\walls".into());
        assert!(folder.open("previews/a.jpg").is_ok());
        assert!(folder.open("../a.jpg").is_err());
        assert!(folder.open("https://example.com/a.mp4").is_err());
    }

    #[test]
    fn downloads_never_replace_a_file() {
        let folder = config::test_dir("place");
        fs::create_dir_all(folder.join("new")).unwrap();
        let file = folder.join("new").join("Rain.mp4");
        // Appeared while the download was busy.
        fs::write(folder.join("Rain.mp4"), "mine").unwrap();
        fs::write(&file, "download").unwrap();
        assert!(place(&file, &folder, false).is_err());
        assert_eq!(place(&file, &folder, true).unwrap(), folder.join("Rain (2).mp4"));
        assert_eq!(fs::read_to_string(folder.join("Rain.mp4")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(folder.join("Rain (2).mp4")).unwrap(), "download");
    }

    #[test]
    fn packing_again_keeps_what_the_maker_filled_in() {
        let folder = config::test_dir("pack");
        fs::write(folder.join("Dots.glsl"), "void mainImage(out vec4 c, in vec2 p) {}").unwrap();
        pack(&folder).unwrap();
        let list = folder.join(FILE);
        let mut text: Text = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
        text.wallpapers[0]["author"] = "Me".into();
        text.wallpapers[0]["license"] = "CC0".into();
        text.wallpapers[0]["files"][0]["url"] = "https://example.com/Dots.glsl".into();
        fs::write(&list, serde_json::to_vec(&text).unwrap()).unwrap();
        pack(&folder).unwrap();
        let item = read(&fs::read(&list).unwrap()).unwrap().items.remove(0);
        assert_eq!((item.author.as_str(), item.license.as_str()), ("Me", "CC0"));
        assert_eq!(item.files[0].url.as_deref(), Some("https://example.com/Dots.glsl"));
    }

    #[test]
    fn damaged_files_do_not_reach_the_library() {
        let base = std::env::temp_dir().join(format!("backdrift-market-{}", std::process::id()));
        let (shop, library) = (base.join("shop"), base.join("library"));
        fs::create_dir_all(&shop).unwrap();
        fs::write(shop.join("Rain.mp4"), "abc").unwrap();
        let place = Place::Folder(shop.clone());
        let (done, cancel) = (AtomicU64::new(0), AtomicBool::new(false));
        let item = list(&part("Rain.mp4", 3)).items.remove(0);
        let get = |item: &Item| place.download(item, &library, &done, &cancel);

        let first = get(&item).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"abc");
        assert_eq!(find(&item, &library), Some(first.clone()));
        // Another file with this name stays.
        fs::write(&first, "something else").unwrap();
        assert_eq!(get(&item).unwrap(), library.join("Rain (2).mp4"));
        assert_eq!(fs::read(&first).unwrap(), b"something else");

        let count = || fs::read_dir(&library).unwrap().count();
        fs::remove_file(library.join("Rain (2).mp4")).unwrap();
        fs::write(shop.join("Rain.mp4"), "abd").unwrap();
        assert!(get(&item).unwrap_err().to_string().contains("damaged"));
        fs::write(shop.join("Rain.mp4"), "abcd").unwrap();
        assert!(get(&item).unwrap_err().to_string().contains("larger"));
        cancel.store(true, Ordering::Relaxed);
        assert!(get(&item).is_err());
        assert_eq!(count(), 1);
        let _ = fs::remove_dir_all(base);
    }
}
