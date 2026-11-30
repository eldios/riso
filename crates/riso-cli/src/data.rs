//! Rows for the pickers: label, preview image and the value applying takes.
//!
//! The GUI carousel and the TUI show the same catalog, so both read it here,
//! and the hidden carousel-data command is a thin pipe over the same rows.

use std::path::{Path, PathBuf};

use riso_core::background::Media;
use riso_core::catalog;

/// What a picker browses.
#[derive(Clone, PartialEq, Eq)]
pub enum What {
    Themes,
    Backgrounds,
    /// The catalog at this index URL.
    Catalog(String),
}

/// What picking an entry does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Apply the pick to the desktop.
    Apply,
    /// Look, do not touch.
    Browse,
    /// Install the pick from the catalog.
    Install,
}

pub struct Row {
    pub label: String,
    pub preview: Option<PathBuf>,
    pub value: String,
}

/// The file a theme names preview.*, else its first background.
pub fn theme_preview(theme: &Path) -> Option<PathBuf> {
    for name in ["preview.png", "preview.jpg", "preview.jpeg", "preview.webp"] {
        let candidate = theme.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    riso_core::background::candidates(&[theme.join("backgrounds")], Media::Images)
        .into_iter()
        .next()
}

/// Every installed theme, one row each.
pub fn theme_rows() -> Vec<Row> {
    let dirs = catalog::default_theme_dirs();
    catalog::installed(&dirs, None)
        .into_iter()
        .map(|theme| Row {
            label: theme.name.clone(),
            preview: theme_preview(&theme.path),
            value: theme.name,
        })
        .collect()
}

/// The current theme's wallpapers, one row each; the image is its own preview.
pub fn background_rows(state: &Path) -> Vec<Row> {
    // Rows carry their file as the preview, and a picker cannot show a
    // video as one.
    riso_core::background::candidates(&[state.join("current/theme/backgrounds")], Media::Images)
        .into_iter()
        .map(|image| Row {
            label: image
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            preview: Some(image.clone()),
            value: image.to_string_lossy().into_owned(),
        })
        .collect()
}

/// The name of the theme in use, when one is recorded.
pub fn current_theme(state: &Path) -> Option<String> {
    let name = std::fs::read_to_string(state.join("current/theme.name")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The catalog's themes, one row each, with previews fetched best effort.
///
/// A preview that cannot be downloaded is simply absent: browsing a catalog
/// must work on the index alone, and images arrive when they arrive. The
/// cache keeps one file per theme, refreshed only when missing.
pub fn catalog_rows(exec: &dyn riso_core::reload::Executor, index_url: &str) -> Vec<Row> {
    let Ok(index) = catalog::fetch_index(exec, index_url) else {
        return Vec::new();
    };
    let cache = crate::paths::cache_dir()
        .ok()
        .map(|base| base.join("previews"));

    index
        .themes
        .iter()
        // An entry install would refuse is not offered: a pick must never
        // reach install as anything but a catalog name.
        .filter(|entry| entry.yanked.is_none() && entry.check().is_ok())
        .map(|entry| Row {
            label: entry.name.clone(),
            preview: cache
                .as_deref()
                .and_then(|cache| preview_target(cache, entry))
                .and_then(|(url, target)| fetch_preview(url, &target)),
            value: entry.name.clone(),
        })
        .collect()
}

/// Image types a picker shows as a preview.
const PREVIEW_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Where an entry's preview is cached, with the URL to fetch it from.
///
/// Only an https image, under the entry's name when that name is safe as a
/// file name: anything else in the index has no preview, so no index can
/// make riso write outside the cache or fetch from the local disk.
fn preview_target<'a>(cache: &Path, entry: &'a catalog::Entry) -> Option<(&'a str, PathBuf)> {
    let url = entry.preview.as_deref()?;
    if !url.starts_with("https://") || !catalog::is_safe_name(&entry.name) {
        return None;
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    PREVIEW_EXTENSIONS
        .contains(&extension.as_str())
        .then(|| (url, cache.join(format!("{}.{extension}", entry.name))))
}

fn fetch_preview(url: &str, target: &Path) -> Option<PathBuf> {
    // Only a plain file is a preview this cache wrote; a link is replaced.
    if std::fs::symlink_metadata(target).is_ok_and(|meta| meta.is_file()) {
        return Some(target.to_path_buf());
    }
    let dir = target.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    // Downloaded beside the target, then renamed over it: a cut download
    // is never shown, and the rename replaces a link instead of following it.
    let name = target.file_name()?.to_string_lossy();
    let partial = dir.join(format!(".{name}.part-{}", std::process::id()));
    let _ = std::fs::remove_file(&partial);
    // curl writes to the file opened here, never to whatever the name holds
    // by the time it starts.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .ok()?;
    let written = file.metadata().ok()?;
    let fetched = std::process::Command::new("curl")
        .args([
            catalog::CURL_NO_CURLRC,
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "10",
        ])
        .arg("--url")
        .arg(url)
        .stdout(file)
        .status()
        .is_ok_and(|status| status.success());
    if fetched && std::fs::rename(&partial, target).is_ok() {
        // The name may have been swapped before the rename: only the file
        // curl wrote is a preview.
        if is_same_file(target, &written) {
            return Some(target.to_path_buf());
        }
        let _ = std::fs::remove_file(target);
        return None;
    }
    let _ = std::fs::remove_file(&partial);
    None
}

fn is_same_file(path: &Path, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.dev() == opened.dev() && meta.ino() == opened.ino())
}

/// The wallpaper in use, when the link resolves.
pub fn current_background(state: &Path) -> Option<PathBuf> {
    riso_core::background::current(&state.join("current/background"))
}

/// `riso carousel-data`: the rows a picker reads, or what is current.
pub(crate) fn run(what: &str, current: bool, catalog: &str) -> Result<(), String> {
    let state = crate::paths::default_state_dir()?;
    if current {
        match what {
            "backgrounds" => {
                if let Some(path) = current_background(&state) {
                    println!("{}", path.display());
                }
            }
            _ => {
                if let Some(name) = current_theme(&state) {
                    println!("{name}");
                }
            }
        }
        return Ok(());
    }
    let rows = match what {
        "backgrounds" => background_rows(&state),
        "catalog" => catalog_rows(&riso_core::reload::ProcessExecutor, catalog),
        _ => theme_rows(),
    };
    for row in rows {
        let preview = row
            .preview
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        println!("{}\t{preview}\t{}", row.label, row.value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, preview: &str) -> catalog::Entry {
        catalog::Entry {
            name: name.to_owned(),
            repo: "https://x/y.git".to_owned(),
            description: String::new(),
            rev: None,
            yanked: None,
            preview: Some(preview.to_owned()),
        }
    }

    #[test]
    fn a_link_in_the_cache_is_never_taken_for_a_preview() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside.png");
        std::fs::write(&outside, "theirs").expect("write");
        let cache = dir.path().join("previews");
        std::fs::create_dir_all(&cache).expect("mkdir");
        let target = cache.join("nord.png");
        std::os::unix::fs::symlink(&outside, &target).expect("symlink");

        // Nothing listens there: the download fails and nothing is shown.
        assert_eq!(fetch_preview("https://127.0.0.1:1/p.png", &target), None);
        assert_eq!(std::fs::read_to_string(&outside).expect("read"), "theirs");
        assert_eq!(std::fs::read_dir(&cache).expect("read_dir").count(), 1);
    }

    #[test]
    fn a_preview_is_an_https_image_cached_under_a_safe_name() {
        let cache = Path::new("/cache");
        assert_eq!(
            preview_target(cache, &entry("nord", "https://x/p/Nord.PNG?v=2")),
            Some(("https://x/p/Nord.PNG?v=2", cache.join("nord.png")))
        );
        for (name, url) in [
            ("../up", "https://x/p.png"),
            ("nord", "file:///x/p.png"),
            ("nord", "http://x/p.png"),
            ("nord", "https://x/p.sh"),
            ("nord", "https://x/p"),
        ] {
            assert_eq!(
                preview_target(cache, &entry(name, url)),
                None,
                "{name} {url}"
            );
        }
    }
}
