//! Finds videos and photos on Wikimedia Commons, the library behind Wikipedia.

use std::{
    sync::{Mutex, MutexGuard, TryLockError, atomic::AtomicBool},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::{
    market::{self, Item, List, Part},
    net,
};

pub const ADDRESS: &str = "commons.wikimedia.org";
/// Collections that people on Commons keep, by the name that we give them.
pub const TOPICS: [(&str, &str); 7] = [
    ("Sunsets", "Videos of sunsets"),
    ("Clouds", "Time-lapse videos of clouds"),
    ("Waterfalls", "Videos of waterfalls"),
    ("Beaches", "Videos of beaches"),
    ("Rivers", "Videos of rivers"),
    ("Rain", "Videos of rain"),
    ("Best pictures", "Commons featured widescreen desktop backgrounds"),
];
const PAGE: &str = "50";
const MAX_ANSWER: u64 = 8 << 20;
const TRIES: u32 = 8;
const MIN_WIDTH: u64 = 1280;
/// Larger videos cost a lot of power and rarely look better.
const MAX_VIDEO_HEIGHT: u64 = 1440;
/// Lectures and films do not make good wallpapers.
const SECONDS: std::ops::RangeInclusive<f64> = 3.0..=300.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// Without words, this is about the topic.
    pub words: String,
    pub pictures: bool,
    pub topic: usize,
    /// Where the previous answer ended.
    pub from: Option<String>,
}

impl Query {
    fn address(&self) -> String {
        let mut url = format!(
            "https://{ADDRESS}/w/api.php?action=query&format=json&formatversion=2\
             &prop=videoinfo&viprop=url%7Csize%7Cmime%7Cextmetadata%7Cderivatives\
             &viurlwidth=500&viextmetadatafilter=Artist%7CLicenseShortName"
        );
        let mut add = |name: &str, value: &str| {
            url += &format!("&{name}={}", market::encode(value));
        };
        let next = if self.words.is_empty() {
            add("generator", "categorymembers");
            add("gcmtype", "file");
            add("gcmlimit", PAGE);
            add("gcmtitle", &format!("Category:{}", TOPICS[self.topic].1));
            "gcmcontinue"
        } else {
            // Only pictures that Commons itself calls good, because there are far too many.
            let kind = match self.pictures {
                true => "filetype:bitmap haswbstatement:P6731=Q63348049|P6731=Q63348069",
                false => "filetype:video",
            };
            // Without the characters that have a meaning in a search.
            let words = self.words.replace(|c: char| !c.is_alphanumeric() && c != '-', " ");
            let words = words.split_whitespace().map(|word| word.trim_matches('-'));
            let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
            add("generator", "search");
            add("gsrnamespace", "6");
            add("gsrlimit", PAGE);
            add("gsrsearch", &format!("{} {kind} filew:>{MIN_WIDTH}", words.join(" ")));
            "gsroffset"
        };
        if let Some(from) = &self.from {
            add(next, from);
        }
        url
    }

    pub fn load(&self, cancel: &AtomicBool) -> Result<List> {
        let url = self.address();
        for number in 0..TRIES {
            // Its search is often too busy for a moment.
            net::pause(Duration::from_millis(500) * number, cancel)?;
            let mut text = Vec::new();
            let result = net::get(&url, MAX_ANSWER, cancel, |bytes| {
                text.extend_from_slice(bytes);
                Ok(())
            });
            if let Err(error) = result {
                let refused = error.downcast_ref::<net::Refused>();
                if refused.is_some_and(net::Refused::is_busy) {
                    continue;
                }
                return Err(error);
            }
            let answer: Value =
                serde_json::from_slice(&text).context("Wikimedia Commons gave a strange answer")?;
            match answer["error"]["code"].as_str() {
                None => return Ok(read(&answer)),
                Some(code) if code.contains("too-busy") => {}
                Some(code) => bail!("Wikimedia Commons answered with error {code}"),
            }
        }
        bail!("Wikimedia Commons is too busy right now. Try again in a minute, or choose a topic")
    }
}

fn read(answer: &Value) -> List {
    let mut pages: Vec<&Value> =
        answer["query"]["pages"].as_array().into_iter().flatten().collect();
    // The best answer of a search first.
    pages.sort_by_key(|page| page["index"].as_i64());
    let next = &answer["continue"];
    let next = [&next["gsroffset"], &next["gcmcontinue"]].into_iter().find_map(|next| {
        next.as_str().map(String::from).or_else(|| next.as_u64().map(|next| next.to_string()))
    });
    let items: Vec<Item> = pages.iter().filter_map(|page| item(page)).collect();
    List { name: "Wikimedia Commons".into(), skipped: pages.len() - items.len(), items, next }
}

fn item(page: &Value) -> Option<Item> {
    let title = page["title"].as_str()?.strip_prefix("File:")?;
    let info = &page["videoinfo"][0];
    let (width, height) = (info["width"].as_u64()?, info["height"].as_u64()?);
    if width < MIN_WIDTH || width * 5 < height * 6 {
        return None;
    }
    let original = plain_address(&info["url"])?;
    let preview = plain_address(&info["thumburl"])?;
    let (url, extension, size) = match info["mime"].as_str()? {
        "image/jpeg" | "image/png" => {
            let extension = if info["mime"] == "image/png" { "png" } else { "jpg" };
            let large = preview.replace("/500px-", "/3840px-");
            if width > 3840 && large != preview {
                (large, extension, 0)
            } else {
                (original, extension, info["size"].as_u64()?)
            }
        }
        mime => {
            let seconds = info["duration"].as_f64().filter(|length| SECONDS.contains(length))?;
            let copies = info["derivatives"].as_array().into_iter().flatten();
            let best = copies
                .filter(|copy| {
                    copy["type"].as_str().is_some_and(|kind| kind.starts_with("video/webm"))
                        && copy["transcodekey"].is_string()
                        && copy["width"].as_u64() >= Some(MIN_WIDTH)
                        && copy["height"].as_u64() <= Some(MAX_VIDEO_HEIGHT)
                })
                .max_by_key(|copy| copy["height"].as_u64());
            match best {
                Some(copy) => {
                    let speed = copy["bandwidth"].as_f64().unwrap_or(0.0).max(0.0);
                    (plain_address(&copy["src"])?, "webm", (speed * seconds / 8.0) as u64)
                }
                None if mime == "video/webm" => (original, "webm", info["size"].as_u64()?),
                None => return None,
            }
        }
    };
    let name = title.rsplit_once('.').map_or(title, |(name, _)| name);
    let detail = |name: &str| {
        market::tidy(&plain_text(info["extmetadata"][name]["value"].as_str().unwrap_or_default()))
    };
    Some(Item {
        name: market::tidy(name),
        author: detail("Artist"),
        license: detail("LicenseShortName"),
        page: plain_address(&info["descriptionurl"]).filter(|page| net::is_allowed(page)),
        tags: Vec::new(),
        preview: Some(preview),
        files: vec![Part {
            name: market::safe_name(name, extension)?,
            url: Some(url),
            size,
            sha256: String::new(),
        }],
    })
}

/// Without the part that is only there to count visitors.
fn plain_address(url: &Value) -> Option<String> {
    url.as_str()?.split('?').next().map(String::from)
}

/// Names of makers come as a piece of a web page.
fn plain_text(html: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => text.push(c),
            _ => {}
        }
    }
    for (code, c) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#039;", "'"),
        ("&#39;", "'"),
        ("&#160;", " "),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ] {
        text = text.replace(code, c);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Wikimedia allows two downloads at a time: one preview and one wallpaper.
pub static PREVIEW: Mutex<()> = Mutex::new(());
pub static WALLPAPER: Mutex<()> = Mutex::new(());

/// Waits until it is our turn, unless `cancel` is set.
pub fn turn(lock: &'static Mutex<()>, cancel: &AtomicBool) -> Result<MutexGuard<'static, ()>> {
    loop {
        match lock.try_lock() {
            Ok(turn) => return Ok(turn),
            Err(TryLockError::Poisoned(turn)) => return Ok(turn.into_inner()),
            Err(TryLockError::WouldBlock) => net::pause(Duration::from_millis(50), cancel)?,
        }
    }
}

/// Whether Wikimedia keeps its files here.
pub fn is_file(url: &str) -> bool {
    ["https://upload.wikimedia.org/", "https://thumb.wikimedia.org/"]
        .iter()
        .any(|start| url.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn video() -> Value {
        json!({"title": "File:Sea: \"calm\"?.ogv", "index": 2, "videoinfo": [{
            "url": "https://upload.wikimedia.org/a/Sea.ogv?utm_source=x",
            "thumburl": "https://thumb.wikimedia.org/a/500px-Sea.ogv.jpg?utm_source=x",
            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Sea.ogv",
            "width": 3840, "height": 2160, "size": 900, "mime": "application/ogg", "duration": 16.0,
            "extmetadata": {
                "Artist": {"value": "<a href=\"//x\" title=\"User:A\">A &amp; B</a>"},
                "LicenseShortName": {"value": "CC0"}},
            "derivatives": [
                {"src": "https://upload.wikimedia.org/a/Sea.ogv", "type": "video/ogg", "width": 3840, "height": 2160},
                {"src": "https://upload.wikimedia.org/a/480.webm", "transcodekey": "480p.vp9.webm", "type": "video/webm; codecs=\"vp9\"", "width": 854, "height": 480, "bandwidth": 100},
                {"src": "https://upload.wikimedia.org/a/1080.webm", "transcodekey": "1080p.vp9.webm", "type": "video/webm; codecs=\"vp9\"", "width": 1920, "height": 1080, "bandwidth": 1000},
                {"src": "https://upload.wikimedia.org/a/2160.webm", "transcodekey": "2160p.vp9.webm", "type": "video/webm; codecs=\"vp9\"", "width": 3840, "height": 2160, "bandwidth": 9000}]}]})
    }

    #[test]
    fn takes_the_right_copy_of_a_video() {
        let item = item(&video()).unwrap();
        assert_eq!(item.author, "A & B");
        assert_eq!(item.license, "CC0");
        assert_eq!(item.files[0].name, "Sea_ _calm__.webm");
        assert_eq!(item.files[0].url.as_deref(), Some("https://upload.wikimedia.org/a/1080.webm"));
        assert_eq!(item.files[0].size, 2000);
        assert_eq!(item.id(), "https://upload.wikimedia.org/a/1080.webm");
        let preview = "https://thumb.wikimedia.org/a/500px-Sea.ogv.jpg";
        assert_eq!(item.preview.as_deref(), Some(preview));
    }

    #[test]
    fn leaves_out_what_is_no_wallpaper() {
        for (name, value) in
            [("duration", json!(4000.0)), ("height", json!(4000)), ("width", json!(640))]
        {
            let mut page = video();
            page["videoinfo"][0][name] = value;
            assert!(item(&page).is_none(), "{name}");
        }
        assert!(item(&json!({"title": "File:x.webm", "missing": true})).is_none());
    }

    #[test]
    fn large_pictures_come_smaller() {
        let mut page = video();
        page["title"] = json!("File:Hill.jpg");
        page["videoinfo"][0]["mime"] = json!("image/jpeg");
        assert_eq!(item(&page).unwrap().files[0].size, 900);
        page["videoinfo"][0]["width"] = json!(6000);
        let part = item(&page).unwrap().files.remove(0);
        assert_eq!(part.url.unwrap(), "https://thumb.wikimedia.org/a/3840px-Sea.ogv.jpg");
        assert_eq!(part.size, 0);
    }

    #[test]
    fn answers_keep_their_order_and_continue() {
        let mut first = video();
        first["index"] = json!(1);
        first["title"] = json!("File:First.webm");
        let answer = json!({"query": {"pages": [video(), first]}, "continue": {"gsroffset": 50}});
        let list = read(&answer);
        assert_eq!(list.items[0].name, "First");
        assert_eq!(list.next.as_deref(), Some("50"));
        assert!(read(&json!({"batchcomplete": true})).items.is_empty());
    }

    #[test]
    fn words_cannot_change_the_search() {
        let words = "sea & filetype:audio -\"x\"|y".to_string();
        let address = Query { words, ..Query::default() }.address();
        let expected = "&gsrsearch=sea%20filetype%20audio%20x%20y%20filetype%3Avideo%20";
        assert!(address.contains(expected), "{address}");
    }
}
