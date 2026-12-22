//! Which wallpapers are in the library, and the Windows dialogs to add more.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use anyhow::Result;
use backdrift::{
    config,
    player::{IMAGE_EXTENSIONS, Kind, SHADER_EXTENSIONS, VIDEO_EXTENSIONS, WEB_EXTENSIONS},
    playlist::{self, is_playlist},
};
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::*,
        UI::{
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::recycle::{NoBin, recycle};

const PATIENCE: Duration = Duration::from_secs(6);

/// Files and folders that stay where they are, next to those in the wallpaper folder.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Added {
    pub files: Vec<PathBuf>,
    /// Everything in these is in the library, now and later.
    pub folders: Vec<PathBuf>,
    /// Addresses of marketplaces.
    pub markets: Vec<String>,
    /// Where downloads came from.
    pub credits: BTreeMap<PathBuf, Credit>,
    /// Web pages that the user chose. Others do not run, not even for a preview.
    pub pages: BTreeSet<PathBuf>,
    /// The user has decided about starting with Windows.
    pub asked_start: bool,
}

/// The maker of a download has to be named when somebody shares it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    pub id: String,
    pub author: String,
    pub license: String,
    pub page: Option<String>,
}

impl Added {
    /// The added folder that a file is in.
    pub fn folder_of(&self, path: &Path) -> Option<&PathBuf> {
        self.folders.iter().find(|folder| path.starts_with(folder))
    }
}

impl Added {
    /// Also returns something to tell the user, if there was a problem.
    pub fn load() -> Result<(Self, Option<String>)> {
        config::read_settings(&config::data_dir().join("library.json"))
    }

    /// Where a download without a checksum went.
    pub fn downloaded(&self, id: &str) -> Option<PathBuf> {
        let mut known = self.credits.iter().filter(|(_, credit)| credit.id == id);
        known.find(|(path, _)| path.is_file()).map(|(path, _)| path.clone())
    }

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        config::write_safely(&config::data_dir().join("library.json"), text.as_bytes())
    }
}

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// `None` for playlists.
    pub kind: Option<Kind>,
    pub missing: bool,
    /// Its size and when it changed, to notice a new version of the file.
    pub stamp: Option<(u64, SystemTime)>,
    /// Came with the app.
    pub builtin: bool,
}

/// Playlists first, then everything else by name.
pub fn entries(files: Vec<PathBuf>) -> Vec<Entry> {
    let entry = |path: PathBuf| {
        let name = backdrift::app::file_name(&path);
        let details = path.metadata().ok().filter(|details| details.is_file());
        let (kind, missing) = (Kind::of(&path), details.is_none());
        let stamp = details.and_then(|details| Some((details.len(), details.modified().ok()?)));
        let builtin = backdrift::builtin::is_builtin(&path);
        Entry { path, name, kind, missing, stamp, builtin }
    };
    let mut entries: Vec<Entry> = files.into_iter().map(entry).collect();
    entries.sort_by_cached_key(|entry| (entry.kind.is_some(), entry.name.to_lowercase()));
    entries
}

/// A path for a new playlist that does not exist yet.
pub fn new_playlist() -> PathBuf {
    let folder = config::library_dir();
    let name = |number: u32| match number {
        1 => folder.join("Playlist").with_extension(playlist::EXTENSION),
        _ => folder.join(format!("Playlist {number}")).with_extension(playlist::EXTENSION),
    };
    (1..).map(name).find(|path| !path.exists()).unwrap_or_default()
}

pub fn is_wallpaper(path: &Path) -> bool {
    path.is_file() && (Kind::of(path).is_some() || is_playlist(path))
}

/// Asks for files, or for folders. Empty when the user cancels.
pub fn choose(owner: Option<HWND>, folders: bool) -> Result<Vec<PathBuf>> {
    let extensions =
        [&VIDEO_EXTENSIONS[..], &IMAGE_EXTENSIONS[..], &SHADER_EXTENSIONS[..], &WEB_EXTENSIONS[..]];
    let patterns: Vec<_> = extensions.concat().iter().map(|e| format!("*.{e}")).collect();
    let patterns = HSTRING::from(patterns.join(";"));
    let filter = [COMDLG_FILTERSPEC {
        pszName: w!("Videos, images, shaders and web pages"),
        pszSpec: PCWSTR(patterns.as_ptr()),
    }];
    let mut chosen = Vec::new();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM;
        if folders {
            dialog.SetTitle(w!("Add folders with wallpapers"))?;
            dialog.SetOptions(options | FOS_PICKFOLDERS)?;
        } else {
            dialog.SetTitle(w!("Add wallpapers"))?;
            dialog.SetOptions(options)?;
            dialog.SetFileTypes(&filter)?;
        }
        if let Err(error) = dialog.Show(owner) {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(chosen);
            }
            return Err(error.into());
        }
        let results = dialog.GetResults()?;
        for index in 0..results.GetCount()? {
            let name = results.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            chosen.push(PathBuf::from(name.to_string()?));
            CoTaskMemFree(Some(name.0 as _));
        }
    }
    Ok(chosen)
}

pub fn open(folder: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
}

/// Opens a web page in the browser of the user.
pub fn open_page(address: &str) {
    if backdrift::net::is_allowed(address) {
        let address = HSTRING::from(address);
        unsafe { ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL) };
    }
}

pub fn show_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    let argument = format!("/select,\"{}\"", path.display());
    let _ = std::process::Command::new("explorer.exe").raw_arg(argument).spawn();
}

/// Moves a wallpaper and its parts to the Recycle Bin. Waits a while for the app to let go of it.
pub fn delete(path: &Path) -> Result<()> {
    let parts = config::parts(path);
    let start = Instant::now();
    while let Err(error) = recycle(path) {
        if error.is::<NoBin>() || start.elapsed() > PATIENCE {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    parts.iter().try_for_each(|part| recycle(part))
}
