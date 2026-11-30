//! Finding themes, and installing them from wherever they live.
//!
//! A theme is an artifact in its own right: the same directory works whether
//! it came from riso's catalog, from Omarchy's, from any git repository, or
//! from `theme init`. Installing is therefore a fetch, never a conversion.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

use crate::error::IoError;
use crate::reload::{Executor, ReloadError};

const PALETTE_FILE: &str = "colors.toml";

/// The files that make a directory a theme: its palette, or a terminal
/// config the palette is derived from.
pub const THEME_FILES: &[&str] = &[PALETTE_FILE, "alacritty.toml"];

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("catalog index is not valid JSON: {0}")]
    Index(#[from] serde_json::Error),
    #[error("no theme named '{0}' in the catalog")]
    Unknown(String),
    #[error("'{0}' is already installed; remove it first")]
    Installed(String),
    #[error("nothing named '{0}' is installed")]
    NotInstalled(String),
    #[error("catalog entry {name:?} is unusable: {why}")]
    Unusable { name: String, why: &'static str },
    #[error("catalog address '{0}' starts with '@', which curl reads as a file listing URLs")]
    UrlList(String),
    #[error("'{0}' names no commit in the repository")]
    Revision(String),
    #[error("'{0}' is not what was asked for: it has none of {1:?}")]
    NotATheme(PathBuf, &'static [&'static str]),
    #[error("'{0}' has local changes; commit or discard them to update")]
    LocalChanges(PathBuf),
    #[error("'{0}' is not tracked by the theme's repository and the update would overwrite it; move it away to update")]
    Untracked(PathBuf),
    #[error(
        "'{0}' is a submodule checkout the update would replace with a file; remove it to update"
    )]
    Submodule(PathBuf),
    #[error("'{0}' was installed by a package manager and is read-only to riso")]
    ReadOnly(PathBuf),
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Fetch(#[from] ReloadError),
}

/// One theme as the catalog index describes it.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Git repository to clone.
    pub repo: String,
    #[serde(default)]
    pub description: String,
    /// Commit or tag to pin, when the catalog states one.
    #[serde(default)]
    pub rev: Option<String>,
    /// Reason the theme was withdrawn, if it was.
    #[serde(default)]
    pub yanked: Option<String>,
    /// Image to show while browsing, when the catalog names one.
    #[serde(default)]
    pub preview: Option<String>,
}

/// A catalog index: a flat list of themes, published as static JSON.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Index {
    #[serde(default)]
    pub themes: Vec<Entry>,
}

/// The one transport a catalog entry may name: the index is fetched from
/// the network, so it must not point riso at the local disk or at a
/// transport that runs a command.
const CATALOG_SCHEME: &str = "https://";

impl Entry {
    /// Refuse an entry whose values cannot safely become a directory name,
    /// a clone URL or a revision.
    pub fn check(&self) -> Result<(), CatalogError> {
        let unusable = |why| CatalogError::Unusable {
            name: self.name.clone(),
            why,
        };
        if !is_safe_name(&self.name) {
            return Err(unusable("its name is not usable as a directory name"));
        }
        if !self.repo.starts_with(CATALOG_SCHEME) {
            return Err(unusable("its repo is not an https URL"));
        }
        self.pin().map(|_| ())
    }

    /// The revision the entry pins, refused when git would read it as an
    /// option.
    pub fn pin(&self) -> Result<Option<&str>, CatalogError> {
        match self.rev.as_deref() {
            Some(rev) if rev.is_empty() || rev.starts_with('-') => Err(CatalogError::Unusable {
                name: self.name.clone(),
                why: "its rev is not a revision",
            }),
            rev => Ok(rev),
        }
    }
}

impl Index {
    pub fn parse(json: &str) -> Result<Self, CatalogError> {
        Ok(serde_json::from_str(json)?)
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.themes.iter().find(|entry| entry.name == name)
    }
}

/// curl's first argument on every call: the user's curlrc is not read, so
/// an option there such as `remote-name-all` cannot send what riso fetches
/// elsewhere. curl honours `--disable` only in first position.
pub const CURL_NO_CURLRC: &str = "--disable";

/// Refuse a catalog address curl would not read as one URL: from curl
/// 8.13, `--url @file` downloads every URL listed in the file, each to a
/// file of its remote name (https://curl.se/docs/manpage.html#--url).
pub fn check_index_url(url: &str) -> Result<(), CatalogError> {
    if url.starts_with('@') {
        return Err(CatalogError::UrlList(url.to_owned()));
    }
    Ok(())
}

/// Download a catalog index.
///
/// Fetching goes through curl for the same reason cloning goes through git:
/// TLS, proxies and redirects are solved problems that belong to the system,
/// not to a ricing tool.
pub fn fetch_index(exec: &dyn Executor, url: &str) -> Result<Index, CatalogError> {
    check_index_url(url)?;
    let json = exec.capture(
        "curl",
        &[
            CURL_NO_CURLRC.to_owned(),
            "--fail".to_owned(),
            "--silent".to_owned(),
            "--show-error".to_owned(),
            "--location".to_owned(),
            "--url".to_owned(),
            url.to_owned(),
        ],
    )?;
    Index::parse(&json)
}

/// A theme found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub path: PathBuf,
    /// False for the directories a package manager owns, which are read-only
    /// to us: knowing this is what lets `remove` refuse instead of failing.
    pub removable: bool,
}

/// A directory named by an environment variable, ignoring an empty value.
fn from_env(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Where a user's own themes live, and where `theme install` puts them.
pub fn user_theme_dir() -> Option<PathBuf> {
    from_env("XDG_CONFIG_HOME")
        .or_else(|| from_env("HOME").map(|home| home.join(".config")))
        .map(|base| base.join("riso/themes"))
}

/// Where riso looks for themes when no directory is given, least specific
/// first.
///
/// `locate` overlays later directories over earlier ones, so this order puts
/// the user's own themes last, where they win over what a package or the
/// session provides. `RISO_THEMES` is how a distribution or a session points
/// riso at themes it ships, without every command having to name them.
pub fn default_theme_dirs() -> Vec<PathBuf> {
    let omarchy = crate::config::Config::load_or_default().omarchy_themes;
    let install = omarchy
        .then(|| from_env("OMARCHY_PATH"))
        .flatten()
        .map(|path| OmarchyInstall {
            packaged: from_env("OMARCHY_PACKAGED_THEMES_PATH")
                .unwrap_or_else(|| PathBuf::from(OMARCHY_PACKAGED_THEMES)),
            path,
        });
    default_theme_dirs_with(install, omarchy)
}

/// Where Omarchy's packages install the parts of its themes that are not in
/// its source tree, the backgrounds above all. Omarchy reads the same
/// variable with the same default.
const OMARCHY_PACKAGED_THEMES: &str = "/usr/share/omarchy/themes";

/// The two places an Omarchy install keeps its themes.
struct OmarchyInstall {
    /// `OMARCHY_PATH`: the source tree, which may be a checkout.
    path: PathBuf,
    /// The packaged tree, holding each theme's `backgrounds/`.
    packaged: PathBuf,
}

/// The search path, given whether an Omarchy install is present and whether
/// its themes are wanted at all.
///
/// On an Omarchy system riso is a drop-in: the themes that desktop ships,
/// and the ones its users install in its own directory, are part of the
/// default view rather than something every command must be told about.
/// Setting `omarchy-themes = false` in the configuration opts out of both.
///
/// The packaged tree sits before the source tree: a theme's own files win
/// over the packaged ones, which is the order Omarchy stages them in. With
/// `OMARCHY_PATH` on a checkout the two differ, and only the packaged one
/// has the backgrounds.
fn default_theme_dirs_with(omarchy: Option<OmarchyInstall>, omarchy_user: bool) -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/riso/themes"),
        PathBuf::from("/etc/riso/themes"),
    ];

    if let Some(omarchy) = omarchy {
        let themes = omarchy.path.join("themes");
        if omarchy.packaged != themes {
            dirs.push(omarchy.packaged);
        }
        dirs.push(themes);
    }

    if let Some(list) = std::env::var_os("RISO_THEMES") {
        dirs.extend(std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()));
    }

    let data = from_env("XDG_DATA_HOME")
        .or_else(|| from_env("HOME").map(|home| home.join(".local/share")))
        .map(|base| base.join("riso/themes"));
    dirs.extend(data);
    if omarchy_user {
        if let Some(config) = from_env("XDG_CONFIG_HOME")
            .or_else(|| from_env("HOME").map(|home| home.join(".config")))
        {
            dirs.push(config.join("omarchy/themes"));
        }
    }
    dirs.extend(user_theme_dir());

    dirs
}

/// Write the theme compiled into riso to `dir`, so that a system with none
/// installed still has one, as a directory the user can read and edit.
///
/// Returns the theme's path. Existing files are left alone: this restores a
/// missing fallback, it does not undo edits to it.
pub fn seed_fallback(dir: &Path) -> Result<PathBuf, IoError> {
    let theme = dir.join(crate::builtin::FALLBACK_THEME);

    for (name, contents) in crate::builtin::FALLBACK_THEME_FILES {
        let path = theme.join(name);
        if !path.exists() {
            crate::atomic::write_atomic(&path, contents)?;
        }
    }
    for (name, contents) in crate::builtin::FALLBACK_THEME_ASSETS {
        let path = theme.join(name);
        if !path.exists() {
            crate::atomic::write_atomic_bytes(&path, contents)?;
        }
    }

    Ok(theme)
}

/// Every theme across the given directories, sorted, first occurrence winning.
///
/// `writable` names the directory a user installs into; themes anywhere else
/// belong to whoever put them there.
pub fn installed(theme_dirs: &[PathBuf], writable: Option<&Path>) -> Vec<Installed> {
    let mut found: Vec<Installed> = Vec::new();

    for dir in theme_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if !THEME_FILES.iter().any(|file| path.join(file).is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // A hidden directory is no theme: it is where an install is
            // cloned and judged before it may be one.
            if name.starts_with('.') || found.iter().any(|other| other.name == name) {
                continue;
            }
            found.push(Installed {
                name,
                removable: writable.is_some_and(|w| path.starts_with(w)),
                path,
            });
        }
    }

    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Clone a theme into `into`, named after `name`.
///
/// Cloning is delegated to git rather than reimplemented: it is the one tool
/// every system already has for this, and it handles the protocols, the
/// authentication and the pinning.
/// `expect` names the files, any one of which proves the clone is what was
/// asked for: `THEME_FILES` for a theme, `manifest.toml` for a plugin.
pub fn install_from_git(
    exec: &dyn Executor,
    repo: &str,
    rev: Option<&str>,
    name: &str,
    into: &Path,
    expect: &'static [&'static str],
) -> Result<PathBuf, CatalogError> {
    let destination = into.join(name);
    if destination.exists() {
        return Err(CatalogError::Installed(name.to_owned()));
    }
    std::fs::create_dir_all(into).map_err(|e| IoError::Write(into.into(), e))?;

    let mut args = vec!["clone".to_owned(), "--quiet".to_owned()];
    match rev {
        // A pinned revision needs full history to check out; without one the
        // tip is enough and a shallow clone is much smaller.
        Some(_) => {}
        None => args.push("--depth=1".to_owned()),
    }
    // `--` keeps a repository that starts with a dash from being an option.
    args.push("--".to_owned());
    args.push(repo.to_owned());
    args.push(destination.to_string_lossy().into_owned());

    // capture, not run: a git failure must fail the install. A checkout that
    // failed quietly would leave the tip installed where the catalog pinned a
    // revision, which is the one substitution this function exists to prevent.
    if let Err(error) = exec.capture("git", &args) {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(error.into());
    }

    if let Some(rev) = rev {
        let git = git_in(exec, &destination);
        let checkout =
            commit_of(&git, rev).and_then(|commit| Ok(git(&["checkout", "--quiet", &commit])?));
        if let Err(error) = checkout {
            let _ = std::fs::remove_dir_all(&destination);
            return Err(error);
        }
    }

    // A clone missing those files is not what was asked for, and leaving it
    // behind would make it show up in every later listing.
    if !expect.iter().any(|file| destination.join(file).is_file()) {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(CatalogError::NotATheme(destination, expect));
    }

    Ok(destination)
}

/// What updating one theme came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Updated {
    /// A new revision, checked out where no theme lookup reaches it and
    /// waiting for the caller's safety check.
    Staged(Candidate),
    /// Already at the target revision.
    Current,
    /// Not a git clone, so there is nothing to pull from.
    NotAClone,
}

/// A theme's next revision, staged in a hidden worktree beside it.
///
/// The installed theme does not move until `publish`: whatever `theme set`
/// reads meanwhile is the revision that was already trusted.
#[derive(Debug, PartialEq, Eq)]
pub struct Candidate {
    pub from: String,
    pub to: String,
    /// The new revision's files, for the caller to judge.
    pub staged: PathBuf,
    theme_dir: PathBuf,
    /// A pinned theme sits detached on its commit; an unpinned one keeps
    /// its branch and moves it.
    pinned: bool,
}

/// Run git inside `dir`.
fn git_in<'a>(
    exec: &'a dyn Executor,
    dir: &'a Path,
) -> impl Fn(&[&str]) -> Result<String, ReloadError> + 'a {
    move |args: &[&str]| exec.capture("git", &in_dir(dir, args))
}

/// Git's arguments to run `args` inside `dir`.
///
/// Recursion stays off whatever the user's git config says: a checkout or
/// reset that recursed would rewrite submodule contents nobody validated,
/// local files inside them included.
fn in_dir(dir: &Path, args: &[&str]) -> Vec<String> {
    let mut full = ["-c", "submodule.recurse=false", "-C"]
        .map(str::to_owned)
        .to_vec();
    full.push(dir.to_string_lossy().into_owned());
    full.extend(args.iter().map(|a| (*a).to_owned()));
    full
}

/// Refuse a clone whose tracked files were edited by hand: moving the
/// clone would overwrite the edit or carry it along.
fn ensure_unedited(
    git: &dyn Fn(&[&str]) -> Result<String, ReloadError>,
    theme_dir: &Path,
) -> Result<(), CatalogError> {
    if git(&["status", "--porcelain", "--untracked-files=no"])?
        .trim()
        .is_empty()
    {
        Ok(())
    } else {
        Err(CatalogError::LocalChanges(theme_dir.to_path_buf()))
    }
}

/// Fetch `rev`, or the origin's tip without one, and stage it for the
/// caller's check.
///
/// The clone keeps its history, so the theme's own repository is the source
/// of truth for where updates come from; the catalog only contributes the
/// revision to pin when the theme came from it.
pub fn update_from_git(
    exec: &dyn Executor,
    theme_dir: &Path,
    rev: Option<&str>,
) -> Result<Updated, CatalogError> {
    if !theme_dir.join(".git").exists() {
        return Ok(Updated::NotAClone);
    }
    let git = git_in(exec, theme_dir);
    ensure_unedited(&git, theme_dir)?;
    let from = git(&["rev-parse", "HEAD"])?.trim().to_owned();

    let to = match rev {
        Some(rev) => {
            // A pinned revision may be beyond a shallow clone's horizon.
            git(&["fetch", "--quiet", "--unshallow", "origin"])
                .or_else(|_| git(&["fetch", "--quiet", "origin"]))?;
            commit_of(&git, rev)?
        }
        None => {
            git(&["fetch", "--quiet", "--depth=1", "origin", "HEAD"])?;
            commit_of(&git, "FETCH_HEAD")?
        }
    };
    if from == to {
        return Ok(Updated::Current);
    }

    let name = theme_dir.file_name().unwrap_or_default().to_string_lossy();
    let staged = theme_dir.with_file_name(format!(".{name}.riso-update-{}", std::process::id()));
    let staged_arg = staged.to_string_lossy();
    // A worktree a crashed run left behind would keep its path taken.
    git(&["worktree", "prune"])?;
    git(&["worktree", "add", "--quiet", "--detach", &staged_arg, &to])?;
    Ok(Updated::Staged(Candidate {
        from,
        to,
        staged,
        theme_dir: theme_dir.to_path_buf(),
        pinned: rev.is_some(),
    }))
}

impl Candidate {
    /// Move the installed theme to the staged revision, once it passed.
    ///
    /// A file git does not track that sits where the new revision puts one
    /// stops the update: checking out over it would destroy it, and no
    /// rollback could bring it back.
    pub fn publish(self, exec: &dyn Executor) -> Result<(), CatalogError> {
        let result = self.move_theme(exec);
        self.discard(exec);
        result
    }

    /// Drop the staged revision, leaving the installed theme as it was.
    pub fn discard(self, exec: &dyn Executor) {
        let git = git_in(exec, &self.theme_dir);
        let staged = self.staged.to_string_lossy();
        if git(&["worktree", "remove", "--force", &staged]).is_err() {
            let _ = std::fs::remove_dir_all(&self.staged);
            let _ = git(&["worktree", "prune"]);
        }
    }

    fn move_theme(&self, exec: &dyn Executor) -> Result<(), CatalogError> {
        let git = git_in(exec, &self.theme_dir);
        ensure_unedited(&git, &self.theme_dir)?;
        let paths = |args: &[&str]| exec.capture_bytes("git", &in_dir(&self.theme_dir, args));
        let tracked = paths(&["ls-files", "-z"])?;
        let incoming = paths(&["ls-tree", "-r", "-z", &self.to])?;
        if let Some(conflict) = in_the_way(&self.theme_dir, &tracked, &incoming) {
            return Err(conflict);
        }
        if self.pinned {
            git(&["checkout", "--quiet", &self.to])?;
        } else {
            git(&["reset", "--quiet", "--hard", &self.to])?;
        }
        Ok(())
    }
}

/// The first file on disk that git does not track and that the incoming
/// revision would overwrite or delete: at one of its paths, at a parent
/// directory of one, or inside a directory that gives way to one of its files.
/// Ignored files count, since git would overwrite them too. A populated
/// submodule the revision replaces with a file is in the way as a whole:
/// git removes its checkout, local files included.
///
/// `incoming` is `git ls-tree -r -z` output. Paths stay bytes from git's
/// output to the filesystem: they need not be UTF-8.
fn in_the_way(theme_dir: &Path, tracked: &[u8], incoming: &[u8]) -> Option<CatalogError> {
    let tracked: std::collections::HashSet<&[u8]> = entries(tracked).collect();
    for (is_gitlink, path) in entries(incoming).filter_map(tree_entry) {
        let ends = path
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'/')
            .map(|(i, _)| i)
            .chain(std::iter::once(path.len()));
        for end in ends {
            let prefix = &path[..end];
            let is_leaf = end == path.len();
            let on_disk = theme_dir.join(os_path(prefix));
            if tracked.contains(prefix) {
                // Only a submodule's checkout is a tracked path that is a directory.
                if is_leaf && !is_gitlink && is_populated_dir(&on_disk) {
                    return Some(CatalogError::Submodule(on_disk));
                }
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&on_disk) else {
                break;
            };
            if !meta.is_dir() {
                return Some(CatalogError::Untracked(on_disk));
            }
            if is_leaf {
                if let Some(found) = untracked_under(theme_dir, prefix, &tracked) {
                    return Some(CatalogError::Untracked(found));
                }
            }
        }
    }
    None
}

/// The NUL-separated paths of `git ... -z` output.
fn entries(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split(|b| *b == 0).filter(|p| !p.is_empty())
}

/// Whether an `ls-tree` entry, `<mode> <type> <object>\t<path>`, is a
/// submodule, and its path.
fn tree_entry(entry: &[u8]) -> Option<(bool, &[u8])> {
    let tab = entry.iter().position(|b| *b == b'\t')?;
    Some((entry.starts_with(b"160000 "), &entry[tab + 1..]))
}

/// A real directory with anything in it; not one a symlink points to.
fn is_populated_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        && std::fs::read_dir(path).map_or(true, |mut listing| listing.next().is_some())
}

fn os_path(bytes: &[u8]) -> &Path {
    use std::os::unix::ffi::OsStrExt;
    Path::new(std::ffi::OsStr::from_bytes(bytes))
}

/// The first file below the directory `rel` that git does not track. A
/// directory that cannot be read counts as one: its contents are unknown.
fn untracked_under(
    theme_dir: &Path,
    rel: &[u8],
    tracked: &std::collections::HashSet<&[u8]>,
) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let dir = theme_dir.join(os_path(rel));
    let Ok(listing) = std::fs::read_dir(&dir) else {
        return Some(dir);
    };
    for entry in listing {
        let Ok(entry) = entry else {
            return Some(dir);
        };
        let child = [rel, b"/", entry.file_name().as_bytes()].concat();
        let found = match entry.file_type() {
            Ok(kind) if kind.is_dir() => untracked_under(theme_dir, &child, tracked),
            Ok(_) if tracked.contains(child.as_slice()) => None,
            _ => Some(entry.path()),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The commit `rev` names, resolved before anything is checked out.
///
/// `--end-of-options` keeps a revision that starts with a dash from being
/// read as an option, and checking out the resolved hash instead of `rev`
/// keeps it from being read as a path or a branch to create.
fn commit_of(
    git: &dyn Fn(&[&str]) -> Result<String, ReloadError>,
    rev: &str,
) -> Result<String, CatalogError> {
    let wanted = format!("{rev}^{{commit}}");
    let resolved = git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &wanted,
    ])
    .map_err(|_| CatalogError::Revision(rev.to_owned()))?;
    let commit = resolved.trim();
    let is_hash = matches!(commit.len(), 40 | 64) && commit.chars().all(|c| c.is_ascii_hexdigit());
    if !is_hash {
        return Err(CatalogError::Revision(rev.to_owned()));
    }
    Ok(commit.to_owned())
}

/// Whether a clone sits on a commit rather than a branch, which is how a
/// pinned install leaves it.
pub fn is_detached(exec: &dyn Executor, theme_dir: &Path) -> bool {
    git_in(exec, theme_dir)(&["symbolic-ref", "--quiet", "HEAD"]).is_err()
}

/// Remove an installed theme, refusing anything riso does not own.
pub fn remove(
    name: &str,
    theme_dirs: &[PathBuf],
    writable: &Path,
) -> Result<PathBuf, CatalogError> {
    let found = installed(theme_dirs, Some(writable));
    let target = found
        .iter()
        .find(|theme| theme.name == name)
        .ok_or_else(|| CatalogError::NotInstalled(name.to_owned()))?;

    if !target.removable {
        return Err(CatalogError::ReadOnly(target.path.clone()));
    }
    std::fs::remove_dir_all(&target.path).map_err(|e| IoError::Write(target.path.clone(), e))?;
    Ok(target.path.clone())
}

/// A name that is safe to use as a directory.
///
/// Theme names reach the filesystem, so a name that walks out of the install
/// directory has to be refused rather than sanitized into something else.
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Guess a theme name from a repository URL.
pub fn name_from_repo(repo: &str) -> String {
    repo.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(repo)
        .trim_end_matches(".git")
        .trim_start_matches("riso-theme-")
        .trim_start_matches("omarchy-theme-")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reload::RecordingExecutor;

    fn git(cwd: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(cwd)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git");
        assert!(out.status.success(), "{args:?}: {:?}", out);
    }

    fn theme_at(dir: &Path, name: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).expect("mkdir");
        std::fs::write(path.join(PALETTE_FILE), "background = \"#000000\"\n").expect("write");
    }

    /// An origin with one commit, cloned as `theme`, then a second commit
    /// changing the palette: what an update has to bring in.
    fn clone_behind(dir: &Path) -> (PathBuf, PathBuf) {
        let origin = dir.join("origin");
        theme_at(dir, "origin");
        git(&origin, &["init", "--quiet"]);
        git(&origin, &["add", "-A"]);
        git(
            &origin,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "one"],
        );
        git(
            dir,
            &["clone", "--quiet", origin.to_str().unwrap(), "theme"],
        );
        std::fs::write(origin.join(PALETTE_FILE), "background = \"#ffffff\"\n").expect("write");
        git(&origin, &["add", "-A"]);
        git(
            &origin,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "two"],
        );
        (origin, dir.join("theme"))
    }

    fn head(clone: &Path) -> String {
        let out = std::process::Command::new("git")
            .args(["-C", clone.to_str().unwrap(), "rev-parse", "HEAD"])
            .output()
            .expect("git");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn staged(updated: Updated) -> Candidate {
        match updated {
            Updated::Staged(candidate) => candidate,
            other => panic!("expected a staged revision, got {other:?}"),
        }
    }

    #[test]
    fn an_update_stays_out_of_the_theme_until_it_is_published() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        let dir = tempfile::tempdir().expect("tempdir");
        let (_, clone) = clone_behind(dir.path());
        let before = std::fs::read_to_string(clone.join(PALETTE_FILE)).expect("read");

        let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));

        assert_eq!(head(&clone), candidate.from);
        assert_eq!(
            std::fs::read_to_string(clone.join(PALETTE_FILE)).expect("read"),
            before
        );
        let staged_name = candidate.staged.file_name().unwrap().to_string_lossy();
        assert!(staged_name.starts_with('.'), "{staged_name}");
        assert_eq!(candidate.staged.parent(), clone.parent());
        assert!(installed(&[dir.path().to_path_buf()], None)
            .iter()
            .all(|theme| theme.path != candidate.staged));

        let (to, staged_dir) = (candidate.to.clone(), candidate.staged.clone());
        candidate.publish(&exec).expect("publish");

        assert_eq!(head(&clone), to);
        assert!(!staged_dir.exists());
        assert_eq!(
            update_from_git(&exec, &clone, None).expect("again"),
            Updated::Current
        );
        let plain = dir.path().join("no-git-theme");
        std::fs::create_dir_all(&plain).expect("mkdir");
        assert_eq!(
            update_from_git(&exec, &plain, None).expect("plain"),
            Updated::NotAClone
        );
    }

    #[test]
    fn a_discarded_update_leaves_the_theme_as_it_was() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        let dir = tempfile::tempdir().expect("tempdir");
        let (_, clone) = clone_behind(dir.path());

        let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
        let (from, staged_dir) = (candidate.from.clone(), candidate.staged.clone());
        candidate.discard(&exec);

        assert_eq!(head(&clone), from);
        assert!(!staged_dir.exists());
        let worktrees = std::process::Command::new("git")
            .args(["-C", clone.to_str().unwrap(), "worktree", "list"])
            .output()
            .expect("git");
        assert_eq!(
            String::from_utf8_lossy(&worktrees.stdout).lines().count(),
            1
        );
    }

    #[test]
    fn an_update_never_overwrites_a_file_git_does_not_track() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        for ignored in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let (origin, clone) = clone_behind(dir.path());
            std::fs::create_dir_all(origin.join("backgrounds")).expect("mkdir");
            std::fs::write(origin.join("backgrounds/1.png"), "theirs").expect("write");
            git(&origin, &["add", "-A"]);
            git(
                &origin,
                &["commit", "--quiet", "--no-gpg-sign", "-m", "three"],
            );
            std::fs::create_dir_all(clone.join("backgrounds")).expect("mkdir");
            std::fs::write(clone.join("backgrounds/1.png"), "mine").expect("write");
            if ignored {
                std::fs::write(clone.join(".git/info/exclude"), "backgrounds/\n").expect("write");
            }

            let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
            let from = candidate.from.clone();
            let result = candidate.publish(&exec);

            assert!(
                matches!(&result, Err(CatalogError::Untracked(path)) if path.ends_with("backgrounds/1.png")),
                "ignored={ignored}: {result:?}"
            );
            assert_eq!(
                std::fs::read_to_string(clone.join("backgrounds/1.png")).expect("read"),
                "mine"
            );
            assert_eq!(head(&clone), from);
        }
    }

    /// Commit `files` in `origin` after removing `gone`.
    fn commit_in(origin: &Path, gone: &[&str], files: &[(&Path, &str)]) {
        for path in gone {
            git(origin, &["rm", "-r", "--quiet", path]);
        }
        for (path, body) in files {
            let path = origin.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
            std::fs::write(path, body).expect("write");
        }
        git(origin, &["add", "-A"]);
        git(
            origin,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "next"],
        );
    }

    #[test]
    fn an_update_never_deletes_local_files_in_a_directory_that_becomes_a_file() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        for ignored in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let (origin, _) = clone_behind(dir.path());
            commit_in(
                &origin,
                &[],
                &[(Path::new("backgrounds/pack.png/a.png"), "a")],
            );
            let clone = dir.path().join("pack-theme");
            git(
                dir.path(),
                &["clone", "--quiet", origin.to_str().unwrap(), "pack-theme"],
            );
            let mine = clone.join("backgrounds/pack.png/mine.png");
            std::fs::write(&mine, "mine").expect("write");
            if ignored {
                std::fs::write(clone.join(".git/info/exclude"), "mine.png\n").expect("write");
            }
            commit_in(
                &origin,
                &["backgrounds/pack.png"],
                &[(Path::new("backgrounds/pack.png"), "theirs")],
            );

            let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
            let from = candidate.from.clone();
            let result = candidate.publish(&exec);

            assert!(
                matches!(&result, Err(CatalogError::Untracked(path)) if *path == mine),
                "ignored={ignored}: {result:?}"
            );
            assert_eq!(std::fs::read_to_string(&mine).expect("read"), "mine");
            assert_eq!(head(&clone), from);
        }
    }

    /// A theme whose `backgrounds/pack.png` is a submodule, cloned with it
    /// checked out: the origin, the submodule's own repository, the clone and
    /// the submodule's checkout inside it.
    fn theme_with_submodule(dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let file = ["-c", "protocol.file.allow=always"];
        let (origin, _) = clone_behind(dir);
        let pack = dir.join("pack");
        std::fs::create_dir_all(&pack).expect("mkdir");
        std::fs::write(pack.join("a.png"), "a").expect("write");
        git(&pack, &["init", "--quiet"]);
        git(&pack, &["add", "-A"]);
        git(&pack, &["commit", "--quiet", "--no-gpg-sign", "-m", "pack"]);
        let add = [&file[..], &["submodule", "add", "--quiet"]].concat();
        let add = [&add[..], &[pack.to_str().unwrap(), "backgrounds/pack.png"]].concat();
        git(&origin, &add);
        git(
            &origin,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "sub"],
        );
        let clone = dir.join("sub-theme");
        let recurse = [&file[..], &["clone", "--quiet", "--recurse-submodules"]].concat();
        let recurse = [&recurse[..], &[origin.to_str().unwrap(), "sub-theme"]].concat();
        git(dir, &recurse);
        let sub = clone.join("backgrounds/pack.png");
        (origin, pack, clone, sub)
    }

    /// Have the repository checked out at `repo` ignore `name`.
    fn ignore_in(repo: &Path, name: &str) {
        let out = std::process::Command::new("git")
            .args(["-C", repo.to_str().unwrap()])
            .args(["rev-parse", "--git-path", "info/exclude"])
            .output()
            .expect("git");
        let exclude = repo.join(String::from_utf8_lossy(&out.stdout).trim());
        std::fs::create_dir_all(exclude.parent().unwrap()).expect("mkdir");
        std::fs::write(exclude, format!("{name}\n")).expect("write");
    }

    #[test]
    fn an_update_never_replaces_a_populated_submodule_with_a_file() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        for ignored in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let (origin, _, clone, sub) = theme_with_submodule(dir.path());
            let mine = sub.join("mine.png");
            std::fs::write(&mine, "mine").expect("write");
            if ignored {
                ignore_in(&sub, "mine.png");
            }
            commit_in(
                &origin,
                &["backgrounds/pack.png"],
                &[(Path::new("backgrounds/pack.png"), "theirs")],
            );

            let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
            let from = candidate.from.clone();
            let result = candidate.publish(&exec);

            assert!(
                matches!(&result, Err(CatalogError::Submodule(path)) if *path == sub),
                "ignored={ignored}: {result:?}"
            );
            assert_eq!(std::fs::read_to_string(&mine).expect("read"), "mine");
            assert_eq!(head(&clone), from);
        }
    }

    #[test]
    fn an_update_leaves_submodules_alone_even_when_git_is_set_to_recurse() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        let dir = tempfile::tempdir().expect("tempdir");
        let (origin, pack, clone, sub) = theme_with_submodule(dir.path());
        git(&clone, &["config", "submodule.recurse", "true"]);
        let pinned = head(&sub);
        let mine = sub.join("b.png");
        std::fs::write(&mine, "mine").expect("write");
        ignore_in(&sub, "b.png");
        std::fs::write(pack.join("b.png"), "theirs").expect("write");
        git(&pack, &["add", "-A"]);
        git(&pack, &["commit", "--quiet", "--no-gpg-sign", "-m", "b"]);
        let bump = [
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--quiet",
        ];
        git(
            &origin,
            &[&bump[..], &["--remote", "backgrounds/pack.png"]].concat(),
        );
        git(
            &origin,
            &["commit", "--quiet", "--no-gpg-sign", "-am", "bump"],
        );

        let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
        let result = candidate.publish(&exec);

        assert!(result.is_ok(), "{result:?}");
        assert_eq!(std::fs::read_to_string(&mine).expect("read"), "mine");
        assert_eq!(head(&sub), pinned);
    }

    #[test]
    fn an_update_never_overwrites_a_local_file_whose_name_is_not_utf8() {
        use crate::reload::ProcessExecutor;
        use std::os::unix::ffi::OsStrExt;
        let exec = ProcessExecutor;
        let dir = tempfile::tempdir().expect("tempdir");
        let (origin, clone) = clone_behind(dir.path());
        let name = Path::new(std::ffi::OsStr::from_bytes(b"backgrounds/x\xff.png"));
        commit_in(&origin, &[], &[(name, "theirs")]);
        std::fs::create_dir_all(clone.join("backgrounds")).expect("mkdir");
        std::fs::write(clone.join(name), "mine").expect("write");

        let candidate = staged(update_from_git(&exec, &clone, None).expect("update"));
        let from = candidate.from.clone();
        let result = candidate.publish(&exec);

        assert!(
            matches!(&result, Err(CatalogError::Untracked(path)) if *path == clone.join(name)),
            "{result:?}"
        );
        assert_eq!(
            std::fs::read_to_string(clone.join(name)).expect("read"),
            "mine"
        );
        assert_eq!(head(&clone), from);
    }

    #[test]
    fn a_file_where_the_update_needs_a_directory_is_in_the_way() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("backgrounds"), "a file").expect("write");
        std::fs::create_dir_all(dir.path().join("kept")).expect("mkdir");
        let incoming = b"100644 blob 1\tcolors.toml\x00100644 blob 2\tbackgrounds/1.png\x00\
                         100644 blob 3\tkept/a.png\0";

        assert!(matches!(
            in_the_way(dir.path(), b"colors.toml\0", incoming),
            Some(CatalogError::Untracked(path)) if path == dir.path().join("backgrounds")
        ));
        assert!(in_the_way(dir.path(), b"colors.toml\0backgrounds\0", incoming).is_none());
    }

    #[test]
    fn a_submodule_that_stays_one_is_not_in_the_way() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("pack")).expect("mkdir");
        std::fs::write(dir.path().join("pack/mine.png"), "mine").expect("write");

        let kept = b"160000 commit 1\tpack\0";
        assert!(in_the_way(dir.path(), b"pack\0", kept).is_none());
        let replaced = b"100644 blob 1\tpack\0";
        assert!(matches!(
            in_the_way(dir.path(), b"pack\0", replaced),
            Some(CatalogError::Submodule(path)) if path == dir.path().join("pack")
        ));
    }

    #[test]
    fn an_update_leaves_a_theme_with_local_changes_alone() {
        use crate::reload::ProcessExecutor;
        let exec = ProcessExecutor;
        let dir = tempfile::tempdir().expect("tempdir");
        let origin = dir.path().join("origin");
        theme_at(dir.path(), "origin");
        git(&origin, &["init", "--quiet"]);
        git(&origin, &["add", "-A"]);
        git(
            &origin,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "one"],
        );
        git(
            dir.path(),
            &["clone", "--quiet", origin.to_str().unwrap(), "theme"],
        );
        let clone = dir.path().join("theme");
        std::fs::write(clone.join(PALETTE_FILE), "background = \"#123456\"\n").expect("edit");

        let result = update_from_git(&exec, &clone, None);

        assert!(
            matches!(result, Err(CatalogError::LocalChanges(_))),
            "{result:?}"
        );
        assert_eq!(
            std::fs::read_to_string(clone.join(PALETTE_FILE)).expect("read"),
            "background = \"#123456\"\n"
        );
    }

    #[test]
    fn seeds_the_fallback_as_a_theme_that_validates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let theme = seed_fallback(dir.path()).expect("seed");

        assert_eq!(theme.file_name().unwrap(), crate::builtin::FALLBACK_THEME);
        assert!(theme.join(PALETTE_FILE).is_file());
        assert!(theme.join("LICENSE").is_file());

        let found = installed(&[dir.path().to_path_buf()], Some(dir.path()));
        assert_eq!(found.len(), 1);
        assert!(found[0].removable);
    }

    #[test]
    fn seeding_again_keeps_what_the_user_edited() {
        let dir = tempfile::tempdir().expect("tempdir");
        let theme = seed_fallback(dir.path()).expect("seed");
        std::fs::write(theme.join(PALETTE_FILE), "background = \"#ffffff\"\n").expect("write");

        seed_fallback(dir.path()).expect("seed again");

        let kept = std::fs::read_to_string(theme.join(PALETTE_FILE)).expect("read");
        assert_eq!(kept, "background = \"#ffffff\"\n");
    }

    #[test]
    fn the_search_path_ends_with_the_directory_the_user_owns() {
        let dirs = default_theme_dirs();

        assert_eq!(dirs.first().unwrap(), Path::new("/usr/share/riso/themes"));
        // Last is what `locate` overlays over everything else.
        assert!(dirs.last().unwrap().ends_with("riso/themes"));
        assert_eq!(Some(dirs.last().unwrap()), user_theme_dir().as_ref());
    }

    fn install(path: &str, packaged: &str) -> Option<OmarchyInstall> {
        Some(OmarchyInstall {
            path: PathBuf::from(path),
            packaged: PathBuf::from(packaged),
        })
    }

    fn position(dirs: &[PathBuf], wanted: &str) -> usize {
        dirs.iter()
            .position(|d| d == Path::new(wanted))
            .unwrap_or_else(|| panic!("{wanted} not on the path: {dirs:?}"))
    }

    #[test]
    fn an_omarchy_install_joins_the_search_path_before_the_user() {
        let dirs = default_theme_dirs_with(
            install("/usr/share/omarchy", "/usr/share/omarchy/themes"),
            true,
        );
        let omarchy = position(&dirs, "/usr/share/omarchy/themes");
        let user = dirs.len() - 1;
        assert!(omarchy < user, "the user's own themes still win");
        assert_eq!(
            dirs.iter()
                .filter(|d| *d == Path::new("/usr/share/omarchy/themes"))
                .count(),
            1,
            "an installed Omarchy is its own packaged tree: listed once"
        );
    }

    #[test]
    fn a_checkout_still_finds_the_packaged_backgrounds_beneath_its_themes() {
        let dirs = default_theme_dirs_with(
            install("/home/me/src/omarchy", "/usr/share/omarchy/themes"),
            true,
        );
        let packaged = position(&dirs, "/usr/share/omarchy/themes");
        let checkout = position(&dirs, "/home/me/src/omarchy/themes");
        assert!(packaged < checkout, "the theme's own files win");
    }

    #[test]
    fn opting_out_drops_every_omarchy_directory() {
        let dirs = default_theme_dirs_with(None, false);
        assert!(
            !dirs.iter().any(|d| d.ends_with("omarchy/themes")),
            "no omarchy directory should remain: {dirs:?}"
        );
    }

    #[test]
    fn parses_an_index() {
        let index = Index::parse(
            r#"{"themes":[
                 {"name":"rose-pine","repo":"https://github.com/x/y.git","description":"soho"},
                 {"name":"gone","repo":"https://github.com/x/z.git","yanked":"dmca"}
               ]}"#,
        )
        .expect("index");

        assert_eq!(index.themes.len(), 2);
        assert_eq!(
            index.find("rose-pine").map(|e| e.repo.as_str()),
            Some("https://github.com/x/y.git")
        );
        assert_eq!(
            index.find("gone").and_then(|e| e.yanked.as_deref()),
            Some("dmca")
        );
        assert!(index.find("absent").is_none());
    }

    #[test]
    fn an_empty_index_is_valid() {
        assert!(Index::parse("{}").expect("index").themes.is_empty());
    }

    #[test]
    fn a_malformed_index_is_an_error() {
        assert!(Index::parse("not json").is_err());
    }

    #[test]
    fn a_url_list_never_reaches_curl() {
        let recorder = RecordingExecutor::default();
        let error = fetch_index(&recorder, "@urls.txt").expect_err("refused");
        assert!(matches!(error, CatalogError::UrlList(_)), "{error}");
        assert!(recorder.calls().is_empty());
    }

    #[test]
    fn fetches_and_parses_an_index() {
        let recorder = RecordingExecutor::default();
        recorder.will_output(&[r#"{"themes":[{"name":"nord","repo":"https://x/n.git"}]}"#]);

        let index = fetch_index(&recorder, "https://riso.example/index.json").expect("fetch");

        assert_eq!(index.themes.len(), 1);
        assert!(recorder.calls()[0].starts_with("curl --disable --fail --silent"));
        assert!(recorder.calls()[0].ends_with("https://riso.example/index.json"));
    }

    #[test]
    fn lists_themes_across_directories_without_duplicates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let user = dir.path().join("user");
        let system = dir.path().join("system");
        theme_at(&user, "mine");
        theme_at(&system, "shipped");
        theme_at(&system, "mine"); // shadowed by the user copy
        std::fs::create_dir_all(system.join("not-a-theme")).expect("mkdir");

        let found = installed(&[user.clone(), system], Some(&user));

        let names: Vec<&str> = found.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["mine", "shipped"]);
        assert!(found[0].removable, "the user copy is ours to remove");
        assert!(!found[1].removable, "a shipped theme is not");
    }

    #[test]
    fn clones_a_theme_and_pins_it_when_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = RecordingExecutor::default();

        // The recorder does not actually clone, so seed what git would leave.
        theme_at(dir.path(), "rose-pine");
        let result = install_from_git(
            &recorder,
            "https://github.com/x/y.git",
            Some("v1.2.0"),
            "rose-pine",
            dir.path(),
            THEME_FILES,
        );

        assert!(
            matches!(result, Err(CatalogError::Installed(_))),
            "existing themes are never overwritten"
        );

        let empty = tempfile::tempdir().expect("tempdir");
        theme_at(empty.path(), "seeded");
        let recorder = RecordingExecutor::default();
        recorder.will_output(&["", SHA]);
        let _ = install_from_git(
            &recorder,
            "https://x/y.git",
            Some("v1"),
            "seeded2",
            empty.path(),
            THEME_FILES,
        );
        let calls = recorder.calls();
        assert!(
            calls[0].starts_with("git clone --quiet -- https://x/y.git"),
            "got {}",
            calls[0]
        );
        assert!(
            !calls[0].contains("--depth"),
            "a pinned revision needs history"
        );
        assert!(calls[2].contains(&format!("checkout --quiet {SHA}")));
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn keeps_index_values_out_of_git_option_positions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = RecordingExecutor::default();
        recorder.will_output(&["", &format!("{SHA}\n")]);
        let _ = install_from_git(
            &recorder,
            "https://x/y.git",
            Some("v1"),
            "pinned",
            dir.path(),
            THEME_FILES,
        );

        let destination = dir.path().join("pinned");
        let calls = recorder.calls();
        assert_eq!(
            calls[0],
            format!(
                "git clone --quiet -- https://x/y.git {}",
                destination.display()
            )
        );
        assert!(
            calls[1].ends_with("rev-parse --verify --quiet --end-of-options v1^{commit}"),
            "got {}",
            calls[1]
        );
        assert!(
            calls[2].ends_with(&format!("checkout --quiet {SHA}")),
            "got {}",
            calls[2]
        );
    }

    #[test]
    fn a_revision_that_names_no_commit_is_never_checked_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = RecordingExecutor::default();
        recorder.will_output(&["", "not a commit\n"]);
        let result = install_from_git(
            &recorder,
            "https://x/y.git",
            Some("v1"),
            "pinned",
            dir.path(),
            THEME_FILES,
        );

        assert!(
            matches!(result, Err(CatalogError::Revision(_))),
            "{result:?}"
        );
        assert!(!recorder.calls().iter().any(|c| c.contains("checkout")));
        assert!(!dir.path().join("pinned").exists());
    }

    #[test]
    fn an_update_checks_out_the_commit_a_pinned_revision_resolves_to() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".git")).expect("mkdir");
        let recorder = RecordingExecutor::default();
        let from = "fedcba9876543210fedcba9876543210fedcba98";
        recorder.will_output(&["", from, "", &format!("{SHA}\n")]);

        let candidate = staged(update_from_git(&recorder, dir.path(), Some("v2")).expect("update"));
        assert_eq!(
            (candidate.from.as_str(), candidate.to.as_str()),
            (from, SHA)
        );
        candidate.publish(&recorder).expect("publish");

        let calls = recorder.calls();
        assert!(calls[3].ends_with("rev-parse --verify --quiet --end-of-options v2^{commit}"));
        assert!(calls[5].contains("worktree add --quiet --detach "));
        assert!(calls[5].ends_with(SHA), "got {}", calls[5]);
        assert!(!calls[..6].iter().any(|c| c.contains("checkout")));
        assert!(
            calls[9].ends_with(&format!("checkout --quiet {SHA}")),
            "got {}",
            calls[9]
        );
    }

    #[test]
    fn an_index_entry_is_checked_before_it_reaches_git_or_the_disk() {
        let entry = |name: &str, repo: &str, rev: Option<&str>| Entry {
            name: name.to_owned(),
            repo: repo.to_owned(),
            description: String::new(),
            rev: rev.map(str::to_owned),
            yanked: None,
            preview: None,
        };
        assert!(entry("rose-pine", "https://x/y.git", Some("v1"))
            .check()
            .is_ok());
        for bad in [
            entry("../escape", "https://x/y.git", None),
            entry("ok", "file:///srv/y.git", None),
            entry("ok", "ssh://x/y.git", None),
            entry("ok", "-https://x/y.git", None),
            entry("ok", "https://x/y.git", Some("--orphan")),
            entry("ok", "https://x/y.git", Some("")),
        ] {
            assert!(
                matches!(bad.check(), Err(CatalogError::Unusable { .. })),
                "{bad:?} passed"
            );
        }
    }

    #[test]
    fn keeps_a_clone_whose_palette_is_an_alacritty_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let seeded = dir.path().join("legacy");
        std::fs::create_dir_all(&seeded).expect("mkdir");
        std::fs::write(seeded.join("alacritty.toml"), "[colors.normal]\n").expect("write");
        // The recorder clones nothing: seed under another name, then move
        // it where the clone would land once the existence check passed.
        let recorder = RecordingExecutor::default();
        let staged = dir.path().join("staged");
        std::fs::rename(&seeded, &staged).expect("mv");
        struct Seeding<'a>(&'a Path, &'a Path, RecordingExecutor);
        impl crate::reload::Executor for Seeding<'_> {
            fn run(&self, p: &str, a: &[String]) -> Result<(), ReloadError> {
                self.2.run(p, a)
            }
            fn capture(&self, p: &str, a: &[String]) -> Result<String, ReloadError> {
                std::fs::rename(self.0, self.1).expect("seed clone");
                self.2.capture(p, a)
            }
        }
        let exec = Seeding(&staged, &dir.path().join("legacy"), recorder);

        let result = install_from_git(
            &exec,
            "https://x/y.git",
            None,
            "legacy",
            dir.path(),
            THEME_FILES,
        );

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn clones_shallow_when_nothing_is_pinned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = RecordingExecutor::default();
        let _ = install_from_git(
            &recorder,
            "https://x/y.git",
            None,
            "shallow",
            dir.path(),
            THEME_FILES,
        );

        assert!(recorder.calls()[0].contains("--depth=1"));
    }

    #[test]
    fn a_clone_without_a_palette_is_not_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = RecordingExecutor::default();

        let result = install_from_git(
            &recorder,
            "https://x/y.git",
            None,
            "empty",
            dir.path(),
            THEME_FILES,
        );

        assert!(matches!(result, Err(CatalogError::NotATheme(..))));
        assert!(
            !dir.path().join("empty").exists(),
            "the failed clone is cleaned up"
        );
    }

    #[test]
    fn a_failed_checkout_fails_the_install_and_keeps_nothing() {
        /// Clones succeed, checkouts fail: the shape of a bad pinned revision.
        struct BadRevExecutor;
        impl crate::reload::Executor for BadRevExecutor {
            fn run(&self, _: &str, _: &[String]) -> Result<(), crate::reload::ReloadError> {
                Ok(())
            }
            fn capture(
                &self,
                program: &str,
                args: &[String],
            ) -> Result<String, crate::reload::ReloadError> {
                if args.iter().any(|a| a == "checkout") {
                    return Err(crate::reload::ReloadError::Failed(
                        program.to_owned(),
                        "pathspec 'v9.9.9' did not match".to_owned(),
                    ));
                }
                if args.iter().any(|a| a == "rev-parse") {
                    return Ok(SHA.to_owned());
                }
                Ok(String::new())
            }
        }

        let empty = tempfile::tempdir().expect("tempdir");
        let result = install_from_git(
            &BadRevExecutor,
            "https://x/y.git",
            Some("v9.9.9"),
            "pinned",
            empty.path(),
            THEME_FILES,
        );

        assert!(matches!(result, Err(CatalogError::Fetch(_))));
        assert!(
            !empty.path().join("pinned").exists(),
            "a tip left behind by a failed checkout is a silent substitution"
        );
    }

    #[test]
    fn removes_only_what_riso_installed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let user = dir.path().join("user");
        let system = dir.path().join("system");
        theme_at(&user, "mine");
        theme_at(&system, "shipped");
        let dirs = [user.clone(), system];

        remove("mine", &dirs, &user).expect("remove");
        assert!(!user.join("mine").exists());

        assert!(matches!(
            remove("shipped", &dirs, &user),
            Err(CatalogError::ReadOnly(_))
        ));
        assert!(matches!(
            remove("absent", &dirs, &user),
            Err(CatalogError::NotInstalled(_))
        ));
    }

    #[test]
    fn refuses_names_that_would_escape_the_install_directory() {
        assert!(is_safe_name("rose-pine"));
        assert!(is_safe_name("tokyo_night.2"));
        assert!(!is_safe_name("../etc"));
        assert!(!is_safe_name("/absolute"));
        assert!(!is_safe_name(".hidden"));
        assert!(!is_safe_name(""));
        assert!(!is_safe_name(".."));
    }

    #[test]
    fn derives_a_name_from_a_repository_url() {
        assert_eq!(
            name_from_repo("https://github.com/x/rose-pine.git"),
            "rose-pine"
        );
        assert_eq!(
            name_from_repo("https://github.com/x/riso-theme-nord"),
            "nord"
        );
        assert_eq!(
            name_from_repo("git@github.com:x/omarchy-theme-Gruvbox.git"),
            "gruvbox"
        );
        assert_eq!(name_from_repo("https://github.com/x/y/"), "y");
    }
}
