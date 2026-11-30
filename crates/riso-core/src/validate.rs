//! Checking that a theme is data and nothing else.
//!
//! Themes in circulation ship shell scripts and bind them to keys, and the
//! config formats they use can name a program to run. A catalog that installs
//! such a theme with one command is a way to distribute software, so this is
//! the gate that keeps a theme to being a palette and some files.
//!
//! It is meant to run in a catalog's CI, and it runs on the client at install
//! time. Trusting the server is not an option: installing straight from a git
//! URL never passed through any catalog at all.

use std::path::{Path, PathBuf};

use crate::background::Media;
use crate::error::IoError;

/// Directives that name something to run or something to pull in.
///
/// The first one appears as a *field* in Hyprland's
/// `bindd = KEY, description, <that word>, command`, not only as a key. That
/// is why whole-token matching anywhere on the line is the only thing that
/// catches it: a check for lines starting with it walks straight past a theme
/// that binds a script to a key.
const DANGEROUS_WORDS: &[&str] = &[
    "exec",
    "exec-once",
    "exec-shutdown",
    "execr",
    "source",
    "include",
    "plugin",
];

/// Entries that belong to the repository rather than to the theme.
///
/// A clone carries git's sample hooks, which are executable and full of the
/// very directives this looks for. They are neither judged nor copied into
/// the applied theme: refusing them would refuse every theme installed from
/// git, which is all of them.
const REPOSITORY_ENTRIES: &[&str] = &[
    ".git",
    ".github",
    ".hg",
    ".svn",
    ".gitignore",
    ".gitattributes",
    ".gitmodules",
    ".hgignore",
];

/// Extensions whose contents are not text worth scanning.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "ttf", "otf", "woff", "woff2", "zip", "gz",
    "xz", "zst",
];

/// Extensions that are documentation: read by people, loaded by nothing.
/// A path or a directive quoted in prose cannot run.
const DOC_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "rst", "adoc"];

/// The palette and the marker that says it is a light theme.
const PALETTE_FILES: &[&str] = &["colors.toml", "light.mode"];

/// Directories whose images people look at rather than programs read.
const PICTURE_DIRS: &[&str] = &["docs", "screenshots"];

/// Something about a theme that a catalog should not accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A file the filesystem would let you run.
    Runnable(PathBuf),
    /// A file outside what a theme may carry without trust: anything but
    /// its palette, media, licence and documentation.
    NotAllowed(PathBuf),
    /// A directive that names a program to run or a file to pull in.
    Directive {
        path: PathBuf,
        line: usize,
        word: String,
        text: String,
    },
    /// A path that leaves the theme directory.
    EscapingPath {
        path: PathBuf,
        line: usize,
        text: String,
    },
    /// A symlink, which can point anywhere at all.
    Symlink(PathBuf),
    NoPalette,
    NoLicense,
}

impl Finding {
    /// Whether this alone should stop an install.
    ///
    /// Licensing is catalog policy; the rest is the theme trying to be a
    /// program.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            Self::Runnable(_)
                | Self::NotAllowed(_)
                | Self::Directive { .. }
                | Self::EscapingPath { .. }
                | Self::Symlink(_)
                | Self::NoPalette
        )
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Runnable(path) => format!("{}: has the executable bit set", path.display()),
            Self::NotAllowed(path) => format!(
                "{}: not a palette, image, video, licence or documentation file; only --trust admits it",
                path.display()
            ),
            Self::Directive {
                path,
                line,
                word,
                text,
            } => format!("{}:{line}: '{word}' directive: {text}", path.display()),
            Self::EscapingPath { path, line, text } => {
                format!("{}:{line}: path leaves the theme: {text}", path.display())
            }
            Self::Symlink(path) => format!("{}: is a symlink", path.display()),
            Self::NoPalette => "no colors.toml or alacritty.toml: this is not a theme".to_owned(),
            Self::NoLicense => "no LICENSE file".to_owned(),
        }
    }
}

/// Inspect a theme directory.
pub fn validate(theme_dir: &Path) -> Result<Vec<Finding>, IoError> {
    let mut findings = Vec::new();

    if !crate::catalog::THEME_FILES
        .iter()
        .any(|file| theme_dir.join(file).is_file())
    {
        findings.push(Finding::NoPalette);
    }
    if !has_license(theme_dir)? {
        findings.push(Finding::NoLicense);
    }
    walk(theme_dir, theme_dir, &mut findings)?;
    Ok(findings)
}

/// A top-level file under any name `is_licence` admits.
fn has_license(dir: &Path) -> Result<bool, IoError> {
    let entries = std::fs::read_dir(dir).map_err(|e| IoError::Read(dir.into(), e))?;
    Ok(entries.filter_map(Result::ok).any(|entry| {
        is_licence(&entry.file_name().to_string_lossy().to_ascii_lowercase())
            && entry.path().is_file()
    }))
}

fn walk(root: &Path, dir: &Path, findings: &mut Vec<Finding>) -> Result<(), IoError> {
    let entries = std::fs::read_dir(dir).map_err(|e| IoError::Read(dir.into(), e))?;
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| IoError::Read(path.clone(), e))?;

        if metadata.file_type().is_symlink() {
            findings.push(Finding::Symlink(relative(root, &path)));
            continue;
        }
        if is_repository_metadata(path.file_name().unwrap_or_default()) {
            continue;
        }
        if metadata.is_dir() {
            walk(root, &path, findings)?;
            continue;
        }

        if is_runnable(&metadata) {
            findings.push(Finding::Runnable(relative(root, &path)));
        }
        if !is_allowed(&relative(root, &path)) {
            findings.push(Finding::NotAllowed(relative(root, &path)));
        }
        if !is_binary(&path) && !is_documentation(&path) {
            scan(root, &path, findings)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_runnable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_runnable(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// Whether `name` is version-control metadata rather than part of a theme.
pub fn is_repository_metadata(name: &std::ffi::OsStr) -> bool {
    REPOSITORY_ENTRIES.contains(&name.to_string_lossy().as_ref())
}

/// What a theme may carry without the user's trust, by its path inside it.
///
/// The list names what is data instead of guessing what is not: which
/// programs read a theme's files, and what those files can make them do,
/// grows with every integration. Templates are not on it, since what they
/// render is configuration for some program.
fn is_allowed(relative: &Path) -> bool {
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    let path = Path::new(parts.last().map(String::as_str).unwrap_or_default());
    match parts.as_slice() {
        [name] => {
            PALETTE_FILES.contains(&name.as_str())
                || is_licence(name)
                || is_documentation(path)
                || (name.starts_with("preview") && Media::Images.accepts(path))
        }
        [dir, ..] if dir == "backgrounds" => Media::ImagesAndVideos.accepts(path),
        [dir, ..] if PICTURE_DIRS.contains(&dir.as_str()) => {
            is_documentation(path) || Media::Images.accepts(path)
        }
        _ => false,
    }
}

/// `LICENSE`, `LICENCE.md`, `COPYING`, `LICENSE-MIT` and the like: a
/// licence name with no extension, or a documentation one. Anything more,
/// `LICENSE.lua.tpl` say, is not a licence.
fn is_licence(lowercase_name: &str) -> bool {
    let (base, extension) = lowercase_name
        .split_once('.')
        .unwrap_or((lowercase_name, ""));
    ["license", "licence", "copying"]
        .iter()
        .any(|stem| base.starts_with(stem))
        && (extension.is_empty() || DOC_EXTENSIONS.contains(&extension))
}

/// A file the line scan skips: binary data no program reads as text. A
/// video counts too, which keeps a large loop out of memory.
fn is_binary(path: &Path) -> bool {
    crate::background::is_video(path)
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| BINARY_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            .unwrap_or(false)
}

fn is_documentation(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| DOC_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// A line that is a comment in the formats themes actually ship: CSS block
/// continuations, C-style, Lua/SQL, ini. Hash comments are stripped by the
/// caller. A comment cannot run, and directives quoted in comments were the
/// bulk of the noise on real themes.
fn is_comment(code: &str) -> bool {
    code.starts_with('*')
        || code.starts_with("/*")
        || code.starts_with("//")
        || code.starts_with("--")
        || code.starts_with(';')
}

/// Read a file line by line looking for directives and escaping paths.
fn scan(root: &Path, path: &Path, findings: &mut Vec<Finding>) -> Result<(), IoError> {
    let Ok(contents) = std::fs::read_to_string(path) else {
        // Not valid UTF-8, so not a config file worth scanning.
        return Ok(());
    };

    for (index, line) in contents.lines().enumerate() {
        let number = index + 1;
        let code = line.split('#').next().unwrap_or(line).trim_start();
        if is_comment(code) {
            continue;
        }

        if let Some(word) = dangerous_word(code) {
            findings.push(Finding::Directive {
                path: relative(root, path),
                line: number,
                word,
                text: line.trim().to_owned(),
            });
        }
        if escapes(code) {
            findings.push(Finding::EscapingPath {
                path: relative(root, path),
                line: number,
                text: line.trim().to_owned(),
            });
        }
    }
    Ok(())
}

/// The first dangerous word in a position where a consumer would obey it.
///
/// Every format that has these directives puts them where a statement
/// starts: at the head of the line (`source =`, `exec x`), right after `=`
/// (mako's `on-button-left=exec ...`), as a field in hyprlang's
/// comma-separated `bindd = KEY, description, exec, command`, or after a
/// shell chain (`&& source "$CONFIG"`). The same word inside a quoted
/// string or glued to a dot (`"exec":`, `source.json`) is data - vscode
/// scope names alone produced dozens of false refusals on real themes.
///
/// Case-sensitive on purpose: the directives are lowercase in every format
/// that has them, and a capitalized "Include" is data, a highlight group in
/// a colorscheme being the case that taught us.
fn dangerous_word(line: &str) -> Option<String> {
    let starts = std::iter::once(0).chain(
        line.match_indices(['=', ',', '&', ';', '|'])
            .map(|(i, _)| i + 1),
    );
    for start in starts {
        let rest = line[start..].trim_start();
        for word in DANGEROUS_WORDS {
            if let Some(after) = rest.strip_prefix(word) {
                let boundary = after
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_ascii_alphanumeric() || "-_.".contains(c)));
                // cava's `source = auto` picks an audio input; no format
                // includes a file by that name, so the bare word is data.
                let audio_input = *word == "source"
                    && after.trim_start().trim_start_matches('=').trim() == "auto";
                if boundary && !audio_input {
                    return Some((*word).to_owned());
                }
            }
        }
    }
    None
}

/// A path that climbs out of the theme, or reaches into the home directory.
fn escapes(line: &str) -> bool {
    line.contains("../") || line.contains("$HOME") || line.contains("~/")
}

fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(dir: &Path) -> PathBuf {
        let path = dir.join("theme");
        std::fs::create_dir_all(&path).expect("mkdir");
        std::fs::write(path.join("colors.toml"), "background = \"#000000\"\n").expect("write");
        std::fs::write(path.join("LICENSE"), "MIT\n").expect("write");
        path
    }

    fn findings(path: &Path) -> Vec<Finding> {
        validate(path).expect("validate")
    }

    /// What the line scan found, leaving aside the files flagged whole.
    fn scanned(path: &Path) -> Vec<Finding> {
        findings(path)
            .into_iter()
            .filter(|f| !matches!(f, Finding::NotAllowed(_)))
            .collect()
    }

    #[test]
    fn a_plain_theme_passes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        for (name, contents) in [
            ("light.mode", ""),
            ("README.md", "A theme.\n"),
            ("preview.png", "png"),
            ("backgrounds/1-night.jpg", "jpg"),
            ("backgrounds/loops/2-rain.mp4", "mp4"),
            ("screenshots/terminal.webp", "webp"),
            ("docs/install.md", "Install it.\n"),
        ] {
            let file = path.join(name);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(file, contents).expect("write");
        }

        assert_eq!(findings(&path), vec![]);
    }

    #[test]
    fn catches_a_runner_hidden_as_a_field_in_a_binding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        // The real shape from a shipped theme: the dangerous word is the
        // fourth field, so a check for lines starting with it finds nothing.
        std::fs::write(
            path.join("hyprland.conf"),
            "bindd = SUPER+ALT, BACKSPACE, Toggle dimming, exec, /home/x/dim.sh\n",
        )
        .expect("write");

        let found = findings(&path);
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Finding::Directive { word, .. } if word == "exec")),
            "got {found:?}"
        );
        assert!(found.iter().any(Finding::is_fatal));
    }

    #[test]
    fn catches_the_obvious_directives_too() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(
            path.join("hyprland.conf"),
            "exec-once = /usr/bin/thing\nsource = other.conf\n",
        )
        .expect("write");

        let words: Vec<String> = findings(&path)
            .into_iter()
            .filter_map(|f| match f {
                Finding::Directive { word, .. } => Some(word),
                _ => None,
            })
            .collect();
        assert!(words.contains(&"exec-once".to_owned()));
        assert!(words.contains(&"source".to_owned()));
    }

    #[test]
    fn ignores_a_directive_that_is_only_a_comment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(path.join("notes.conf"), "# exec = nothing here\n").expect("write");

        assert_eq!(scanned(&path), vec![]);
    }

    #[test]
    fn does_not_flag_a_longer_word_that_merely_contains_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(path.join("app.conf"), "executive_summary = blue\n").expect("write");

        assert_eq!(scanned(&path), vec![], "whole tokens only");
    }

    #[test]
    fn a_capitalized_word_in_data_is_not_a_directive() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(
            path.join("neovim.lua"),
            "hl(0, \"Include\", { fg = colors.bright_red })\n",
        )
        .expect("write");

        assert_eq!(scanned(&path), vec![], "directives are lowercase");
    }

    #[test]
    fn quoted_scope_names_are_data_not_directives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        // The exact shapes that flooded install on real themes: vscode
        // textmate scopes and waybar's exec key, all inside JSON strings.
        std::fs::write(
            path.join("vscode.json"),
            concat!(
                "\"scope\": [\"source.json meta.structure.dictionary.json\"],\n",
                "\"source.css support.type.property-name\",\n",
                "\"meta.preprocessor.include.c\",\n",
            ),
        )
        .expect("write");

        assert_eq!(scanned(&path), vec![], "quoted strings cannot run");
    }

    #[test]
    fn comments_and_documentation_cannot_run() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(
            path.join("vencord.theme.css"),
            " * @source https://example.com/theme.css\n",
        )
        .expect("write");
        std::fs::write(
            path.join("neovim.lua"),
            "-- groups if enabled by plugin config\n",
        )
        .expect("write");
        std::fs::write(
            path.join("README.md"),
            "Copy ~/.config/x/theme.css to ~/.config/Vencord/themes/ and source it.\n",
        )
        .expect("write");

        assert_eq!(scanned(&path), vec![]);
    }

    #[test]
    fn cavas_audio_source_is_data() {
        assert_eq!(dangerous_word("source = auto"), None);
        assert_eq!(dangerous_word("source=auto"), None);
        assert!(dangerous_word("source = other.conf").is_some());
    }

    #[test]
    fn statement_position_directives_are_still_caught() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(
            path.join("mako.ini"),
            "on-button-left=exec sh -c 'dismiss'\ninclude=~/.local/share/omarchy/default/mako/core.ini\n",
        )
        .expect("write");
        std::fs::write(
            path.join("weather.sh"),
            "[[ -f \"$CONFIG\" ]] && source \"$CONFIG\"\n",
        )
        .expect("write");

        let words: Vec<_> = findings(&path)
            .into_iter()
            .filter_map(|f| match f {
                Finding::Directive { word, .. } => Some(word),
                _ => None,
            })
            .collect();
        assert!(words.contains(&"exec".to_owned()));
        assert!(words.contains(&"include".to_owned()));
        assert!(words.contains(&"source".to_owned()));
    }

    fn not_allowed(path: &Path) -> Vec<PathBuf> {
        findings(path)
            .into_iter()
            .filter_map(|f| match f {
                Finding::NotAllowed(file) => Some(file),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_file_outside_palette_media_licence_and_docs_needs_trust() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        // Each of these can make its consumer run something, through a
        // feature no line scan knows about.
        for (name, contents) in [
            (
                "hyprlock.conf",
                "label {\n  text = cmd[update:1000] printf probe\n}\n",
            ),
            ("hyprland.conf", "env = BASH_ENV,/nonexistent/probe\n"),
            ("mako.ini", "on-notify=none\n"),
            ("config.fish", "set -x PATH /tmp $PATH\n"),
            ("hyprland.lua", "local f = io.popen('id')\n"),
            ("vscode.json", "{\"extension\":\"probe.placeholder\"}\n"),
            ("kitty.conf.tpl", "foreground {{ foreground }}\n"),
            ("waybar.css", "@define-color bg #000000;\n"),
            ("mystery", "?\n"),
        ] {
            std::fs::write(path.join(name), contents).expect("write");
        }

        let mut refused = not_allowed(&path);
        refused.sort();

        let expected: Vec<PathBuf> = [
            "config.fish",
            "hyprland.conf",
            "hyprland.lua",
            "hyprlock.conf",
            "kitty.conf.tpl",
            "mako.ini",
            "mystery",
            "vscode.json",
            "waybar.css",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(refused, expected);
        assert!(findings(&path)
            .iter()
            .filter(|f| matches!(f, Finding::NotAllowed(_)))
            .all(Finding::is_fatal));
    }

    #[test]
    fn a_licence_name_does_not_admit_another_kind_of_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        for name in ["LICENSE-MIT", "COPYING.txt", "Licence.md"] {
            std::fs::write(path.join(name), "MIT\n").expect("write");
        }
        std::fs::write(path.join("LICENSE.lua.tpl"), "return {}\n").expect("write");

        assert_eq!(not_allowed(&path), [PathBuf::from("LICENSE.lua.tpl")]);
    }

    #[test]
    fn any_admitted_licence_name_satisfies_the_licence_check() {
        for name in ["LICENSE-MIT", "COPYING.txt", "Licence.md", "license"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = theme(dir.path());
            std::fs::rename(path.join("LICENSE"), path.join(name)).expect("rename");

            assert_eq!(findings(&path), [], "{name}");
        }
    }

    #[test]
    fn a_file_that_is_not_a_licence_does_not_satisfy_the_licence_check() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::remove_file(path.join("LICENSE")).expect("remove");
        std::fs::write(path.join("LICENSE.lua.tpl"), "return {}\n").expect("write");
        std::fs::write(path.join("LICENSE.sh"), "true\n").expect("write");

        let found = findings(&path);
        assert!(found.contains(&Finding::NoLicense));
        assert_eq!(
            not_allowed(&path),
            [
                PathBuf::from("LICENSE.lua.tpl"),
                PathBuf::from("LICENSE.sh")
            ]
        );
    }

    #[test]
    fn loop_and_intro_videos_need_no_trust() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        for name in [
            "backgrounds/1.png",
            "backgrounds/loops/1.mp4",
            "backgrounds/intros/1.webm",
            "backgrounds/loops/run.sh",
        ] {
            let file = path.join(name);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(file, "x").expect("write");
        }

        assert_eq!(
            not_allowed(&path),
            [PathBuf::from("backgrounds/loops/run.sh")]
        );
    }

    #[test]
    fn media_is_allowed_only_where_a_theme_keeps_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        for name in [
            "wallpaper.png",
            "backgrounds/notes.toml",
            "docs/clip.mp4",
            "screenshots/run.sh.txt.lua",
        ] {
            let file = path.join(name);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(file, "x").expect("write");
        }

        assert_eq!(not_allowed(&path).len(), 4, "{:?}", not_allowed(&path));
    }

    #[test]
    fn catches_a_file_with_the_executable_bit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        let script = path.join("dimming.sh");
        std::fs::write(&script, "#!/bin/sh\necho hi\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }

        assert!(findings(&path)
            .iter()
            .any(|f| matches!(f, Finding::Runnable(_))));
    }

    #[test]
    fn catches_a_path_that_leaves_the_theme() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::write(path.join("app.conf"), "background = ../../etc/passwd\n").expect("write");

        assert!(findings(&path)
            .iter()
            .any(|f| matches!(f, Finding::EscapingPath { .. })));
    }

    #[test]
    fn catches_a_symlink_without_following_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::os::unix::fs::symlink("/etc/passwd", path.join("sneaky.conf")).expect("symlink");

        assert!(findings(&path)
            .iter()
            .any(|f| matches!(f, Finding::Symlink(_))));
    }

    #[test]
    fn an_alacritty_palette_is_a_palette() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        std::fs::remove_file(path.join("colors.toml")).expect("rm");
        std::fs::write(path.join("alacritty.toml"), "[colors.normal]\n").expect("write");

        let found = findings(&path);
        assert!(!found.contains(&Finding::NoPalette), "{found:?}");
        assert_eq!(not_allowed(&path), [PathBuf::from("alacritty.toml")]);
    }

    #[test]
    fn reports_a_missing_palette_and_licence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bare");
        std::fs::create_dir_all(&path).expect("mkdir");

        let found = findings(&path);
        assert!(found.contains(&Finding::NoPalette));
        assert!(found.contains(&Finding::NoLicense));
        assert!(Finding::NoPalette.is_fatal());
        assert!(
            !Finding::NoLicense.is_fatal(),
            "licensing is policy, not danger"
        );
    }

    #[test]
    fn a_video_is_never_read_as_text() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        let loops = path.join("backgrounds/loops");
        std::fs::create_dir_all(&loops).expect("mkdir");
        // Text that would be a finding in a config file: a video is only
        // ever decoded by a player, so its bytes are never scanned.
        std::fs::write(loops.join("1.mp4"), "bind = SUPER, X, exec, /home/x/run\n").expect("write");

        assert_eq!(findings(&path), []);
    }

    #[test]
    fn size_alone_is_no_finding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        let loops = path.join("backgrounds/loops");
        std::fs::create_dir_all(&loops).expect("mkdir");
        // Sparse files: large on paper, next to nothing on disk.
        for (name, mib) in [("backgrounds/1.png", 24), ("backgrounds/loops/1.mp4", 6)] {
            std::fs::File::create(path.join(name))
                .and_then(|file| file.set_len(mib * 1024 * 1024))
                .expect("sparse file");
        }

        assert_eq!(findings(&path), []);
    }

    #[test]
    fn ignores_the_repository_metadata_a_clone_brings_along() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        // What `git clone` leaves behind: executable hooks full of directives.
        let hooks = path.join(".git/hooks");
        std::fs::create_dir_all(&hooks).expect("mkdir");
        let hook = hooks.join("pre-commit.sample");
        std::fs::write(&hook, "#!/bin/sh\nexec git diff-index --check\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        std::fs::write(path.join(".gitignore"), "*.swp\n").expect("write");

        assert_eq!(findings(&path), vec![], "a cloned theme must still pass");
    }

    #[test]
    fn does_not_scan_inside_images() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = theme(dir.path());
        // Bytes that would look like a directive if read as text.
        std::fs::write(path.join("preview.png"), b"exec = /bin/sh\n").expect("write");

        assert_eq!(findings(&path), vec![]);
    }
}
