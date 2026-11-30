//! Checking that this system can carry riso: the tools it calls, the
//! desktop it talks to, and the include lines that let applications read
//! what it renders. Every failing line says how to fix it, because the
//! usual symptom of a missing include is silence, not an error.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use serde::Serialize;

use riso_core::desktop::Desktop;

#[derive(Debug, Serialize)]
pub struct Check {
    pub section: String,
    pub name: String,
    pub required: bool,
    pub ok: bool,
    pub detail: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hint: String,
}

/// An application riso renders for, and the line its config needs to
/// carry so the rendered fragment is actually read.
pub(crate) struct Wiring {
    pub(crate) app: &'static str,
    pub(crate) binary: &'static str,
    pub(crate) config: &'static str,
    pub(crate) fragment: &'static str,
    pub(crate) include: &'static str,
    /// The config IS a symlink to the fragment, not a file including it.
    pub(crate) link: bool,
    /// Where the line must land: CSS @import and mako's include only
    /// mean what they should at the top of the file.
    pub(crate) prepend: bool,
    /// A token whose presence makes automatic editing unsafe (duplicate
    /// TOML/ini sections break parsers, duplicated keys are ambiguous):
    /// the wire command falls back to showing the line instead.
    pub(crate) conflict: Option<&'static str>,
    /// Comment syntax for the marker line, prefix and suffix.
    pub(crate) comment: (&'static str, &'static str),
    /// Whether a missing config may be created holding the include alone.
    pub(crate) create: bool,
}

/// `{}` marks where the fragment's absolute path lands.
pub(crate) const WIRINGS: &[Wiring] = &[
    Wiring {
        app: "alacritty",
        binary: "alacritty",
        config: "alacritty/alacritty.toml",
        fragment: "alacritty.toml",
        include: "[general]\nimport = [\"{}\"]",
        link: false,
        prepend: false,
        conflict: Some("[general]"),
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "kitty",
        binary: "kitty",
        config: "kitty/kitty.conf",
        fragment: "kitty.conf",
        include: "include {}",
        link: false,
        prepend: false,
        conflict: None,
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "ghostty",
        binary: "ghostty",
        config: "ghostty/config",
        fragment: "ghostty.conf",
        include: "config-file = {}",
        link: false,
        prepend: false,
        conflict: None,
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "foot",
        binary: "foot",
        config: "foot/foot.ini",
        fragment: "foot.ini",
        include: "[main]\ninclude={}",
        link: false,
        prepend: false,
        conflict: Some("[main]"),
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "mako",
        binary: "mako",
        config: "mako/config",
        fragment: "mako.ini",
        include: "include={}",
        link: false,
        prepend: true,
        conflict: None,
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "waybar",
        binary: "waybar",
        config: "waybar/style.css",
        fragment: "waybar.css",
        include: "@import \"{}\";",
        link: false,
        prepend: true,
        conflict: None,
        comment: ("/* ", " */"),
        create: true,
    },
    // Hyprland 0.55+ reads hyprland.lua instead of hyprland.conf when it
    // exists, and riso renders only the Lua fragment, so only a Lua config
    // is wired. A missing one is not created: holding riso's line alone,
    // it would replace the user's whole hyprlang config.
    Wiring {
        app: "hyprland",
        binary: "Hyprland",
        config: "hypr/hyprland.lua",
        fragment: "hyprland.lua",
        include: "local ok, err = pcall(dofile, \"{}\")\nif err then print(err) end",
        link: false,
        prepend: false,
        conflict: None,
        comment: ("-- ", ""),
        create: false,
    },
    Wiring {
        app: "hyprlock",
        binary: "hyprlock",
        config: "hypr/hyprlock.conf",
        fragment: "hyprlock.conf",
        include: "source = {}",
        link: false,
        prepend: false,
        conflict: None,
        comment: ("# ", ""),
        create: true,
    },
    Wiring {
        app: "btop",
        binary: "btop",
        config: "btop/btop.conf",
        fragment: "btop.theme",
        include: "color_theme = \"{}\"",
        link: false,
        prepend: false,
        conflict: Some("color_theme"),
        comment: ("# ", ""),
        create: true,
    },
    // Noctalia reads custom palettes from its own directory: the wiring
    // is a symlink to the fragment, and riso's apply hook makes the
    // shell re-read it (color-scheme-set custom riso).
    Wiring {
        app: "noctalia",
        binary: "noctalia",
        config: "noctalia/palettes/riso.json",
        fragment: "noctalia.json",
        include: "ln -sfn {} ~/.config/noctalia/palettes/riso.json",
        link: true,
        prepend: false,
        conflict: None,
        comment: ("", ""),
        create: true,
    },
];

pub(crate) fn on_path(binary: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

pub(crate) fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

fn tool(name: &str, required: bool, purpose: &str, remedy: &str) -> Check {
    match on_path(name) {
        Some(path) => Check {
            section: "tools".to_owned(),
            name: name.to_owned(),
            required,
            ok: true,
            detail: path.display().to_string(),
            hint: String::new(),
        },
        None => Check {
            section: "tools".to_owned(),
            name: name.to_owned(),
            required,
            ok: false,
            detail: format!("not available; {purpose}"),
            hint: remedy.to_owned(),
        },
    }
}

/// Whether `config` already reads riso's tree, by the one thing every
/// include spelling shares: the path it points at.
/// Whether `config` has a line in effect that reads riso's copy of the
/// wiring's fragment. A commented-out line, an old path left in a note,
/// reads nothing.
pub(crate) fn includes_riso(config: &Path, wiring: &Wiring) -> bool {
    has_live_line(config, wiring, |line| {
        line.contains("/riso/") && line.contains(wiring.fragment)
    })
}

/// Whether `config` has a line that is not commented out and `matches`.
fn has_live_line(config: &Path, wiring: &Wiring, matches: impl Fn(&str) -> bool) -> bool {
    let comment = wiring.comment.0.trim();
    std::fs::read_to_string(config)
        .map(|text| {
            text.lines().any(|line| {
                let line = line.trim_start();
                (comment.is_empty() || !line.starts_with(comment)) && matches(line)
            })
        })
        .unwrap_or(false)
}

/// Configs under `config_home` wired to a fragment in `current` that is not
/// there, as (config, fragment) pairs: the application reads nothing from
/// riso until a theme file or a template produces it.
pub(crate) fn unproduced_fragments(config_home: &Path, current: &Path) -> Vec<(PathBuf, PathBuf)> {
    WIRINGS
        .iter()
        .filter_map(|wiring| {
            let config = config_home.join(wiring.config);
            let fragment = current.join(wiring.fragment);
            if std::fs::symlink_metadata(&fragment).is_ok() {
                return None;
            }
            let wired = if wiring.link {
                std::fs::read_link(&config).is_ok_and(|target| target == fragment)
            } else {
                // Reading a FIFO or a device could block `theme set` forever.
                let needle = fragment.to_string_lossy();
                config.is_file()
                    && has_live_line(&config, wiring, |line| line.contains(needle.as_ref()))
            };
            wired.then_some((config, fragment))
        })
        .collect()
}

/// One check, picked by name: a tool, a section, or an application,
/// shown whether or not the application is installed, because asking by
/// name means wanting the answer anyway.
pub fn select(
    name: &str,
    state_dir: &Path,
    theme_dirs: &[PathBuf],
    catalog_url: &str,
    desktop: Option<Desktop>,
) -> Result<Vec<Check>, String> {
    let current = state_dir.join("current/theme");
    let found = match name {
        "git" => git_check(),
        "curl" => curl_check(),
        "quickshell" => quickshell_check(),
        "distro" => distro_check(),
        "desktop" => desktop_check(desktop),
        "themes" => themes_check(theme_dirs),
        "rendered" => rendered_check(&current),
        "catalog" => catalog_check(catalog_url),
        app => {
            if let Some(wiring) = WIRINGS.iter().find(|w| w.app == app) {
                let mut check = wire(wiring, &current);
                if on_path(wiring.binary).is_none() {
                    check.detail = format!("{} not found on PATH; {}", wiring.binary, check.detail);
                }
                return Ok(vec![check]);
            }
            if let Some(template) = riso_core::builtin::TEMPLATES
                .iter()
                .find(|t| t.name.split('.').next() == Some(app))
            {
                let fragment = current.join(template.name);
                return Ok(vec![Check {
                    section: "applications".to_owned(),
                    name: app.to_owned(),
                    required: false,
                    ok: true,
                    detail: format!("rendered as {}", fragment.display()),
                    hint: "no single include line for this application: \
                           point it at the file above by hand"
                        .to_owned(),
                }]);
            }
            let mut known = vec![
                "git",
                "curl",
                "quickshell",
                "distro",
                "desktop",
                "themes",
                "rendered",
                "catalog",
            ];
            known.extend(WIRINGS.iter().map(|w| w.app));
            known.extend(
                riso_core::builtin::TEMPLATES
                    .iter()
                    .filter_map(|t| t.name.split('.').next()),
            );
            known.sort_unstable();
            known.dedup();
            return Err(format!(
                "unknown check '{app}'; pick one of: {}",
                known.join(", ")
            ));
        }
    };
    Ok(vec![found])
}

fn git_check() -> Check {
    tool(
        "git",
        true,
        "themes install and update through it",
        "please install git with your package manager",
    )
}

fn curl_check() -> Check {
    tool(
        "curl",
        true,
        "the catalog and previews are fetched with it",
        "please install curl with your package manager",
    )
}

fn quickshell_check() -> Check {
    tool(
        "quickshell",
        false,
        "only --gui needs it; --tui works in any terminal",
        "please install quickshell for the full-screen carousel, or use --tui",
    )
}

fn distro_check() -> Check {
    let pretty = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("PRETTY_NAME=")).map(|l| {
                l.trim_start_matches("PRETTY_NAME=")
                    .trim_matches('"')
                    .to_owned()
            })
        });
    let declarative = crate::wire::declarative_system();
    Check {
        section: "environment".to_owned(),
        name: "distro".to_owned(),
        required: false,
        ok: pretty.is_some(),
        detail: pretty.unwrap_or_else(|| "unknown (no /etc/os-release)".to_owned()),
        hint: if declarative {
            "declarative system: config wire will only show lines, never edit".to_owned()
        } else {
            String::new()
        },
    }
}

fn desktop_check(desktop: Option<Desktop>) -> Check {
    let (desktop, how) = match desktop {
        Some(named) => (named, "named with --desktop"),
        None => (Desktop::detect(), "recognized from this session"),
    };
    Check {
        section: "environment".to_owned(),
        name: "desktop".to_owned(),
        required: false,
        ok: desktop != Desktop::None,
        detail: if desktop == Desktop::None {
            format!("none {how}")
        } else {
            format!("{} ({how})", desktop.name())
        },
        hint: if desktop == Desktop::None {
            "themes still render, but no desktop is told to reload; \
             rerun with --desktop <name> to check as one of omarchy, \
             hyprland, sway or niri"
                .to_owned()
        } else {
            String::new()
        },
    }
}

fn themes_check(theme_dirs: &[PathBuf]) -> Check {
    let themes = riso_core::catalog::installed(theme_dirs, None);
    Check {
        section: "environment".to_owned(),
        name: "themes".to_owned(),
        required: false,
        ok: !themes.is_empty(),
        detail: format!("{} found", themes.len()),
        hint: if themes.is_empty() {
            "please install one: riso theme install caio".to_owned()
        } else {
            String::new()
        },
    }
}

fn rendered_check(current: &Path) -> Check {
    let ok = current.join("colors.toml").is_file();
    Check {
        section: "environment".to_owned(),
        name: "rendered".to_owned(),
        required: false,
        ok,
        detail: current.display().to_string(),
        hint: if ok {
            String::new()
        } else {
            "nothing applied yet: riso theme set <name>".to_owned()
        },
    }
}

fn catalog_check(catalog_url: &str) -> Check {
    if let Err(e) = riso_core::catalog::check_index_url(catalog_url) {
        return Check {
            section: "environment".to_owned(),
            name: "catalog".to_owned(),
            required: false,
            ok: false,
            detail: catalog_url.to_owned(),
            hint: e.to_string(),
        };
    }
    let ok = std::process::Command::new("curl")
        .args([
            riso_core::catalog::CURL_NO_CURLRC,
            "-fsI",
            "--max-time",
            "10",
            "--url",
            catalog_url,
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    Check {
        section: "environment".to_owned(),
        name: "catalog".to_owned(),
        required: false,
        ok,
        detail: catalog_url.to_owned(),
        hint: if ok {
            String::new()
        } else {
            "not reachable; installs from the catalog need the network".to_owned()
        },
    }
}

pub fn run(
    state_dir: &Path,
    theme_dirs: &[PathBuf],
    catalog_url: &str,
    desktop: Option<Desktop>,
) -> Vec<Check> {
    let current = state_dir.join("current/theme");
    let resolved = desktop.unwrap_or_else(Desktop::detect);
    let mut checks = vec![
        git_check(),
        curl_check(),
        quickshell_check(),
        distro_check(),
        desktop_check(desktop),
        themes_check(theme_dirs),
        rendered_check(&current),
        catalog_check(catalog_url),
    ];

    // On Omarchy the desktop's own configuration chain reads the rendered
    // theme; per-application includes are its business, not the user's.
    if resolved == Desktop::Omarchy {
        checks.push(Check {
            section: "applications".to_owned(),
            name: "wiring".to_owned(),
            required: false,
            ok: true,
            detail: "handled by omarchy: its configs read the rendered theme".to_owned(),
            hint: String::new(),
        });
        return checks;
    }

    let mut skipped = Vec::new();
    for wiring in WIRINGS {
        if on_path(wiring.binary).is_none() {
            skipped.push(wiring.app);
            continue;
        }
        checks.push(wire(wiring, &current));
    }
    if !skipped.is_empty() {
        checks.push(Check {
            section: "applications".to_owned(),
            name: "not installed".to_owned(),
            required: false,
            ok: true,
            detail: format!("skipped: {}", skipped.join(", ")),
            hint: "name one to see its wiring anyway: riso config check foot".to_owned(),
        });
    }
    checks
}

/// One application's wiring verdict: config present, fragment included,
/// and the exact line to add when it is not.
fn wire(wiring: &'static Wiring, current: &Path) -> Check {
    let config = config_home().join(wiring.config);
    let fragment = current.join(wiring.fragment);
    let line = wiring
        .include
        .replace("{}", &fragment.display().to_string())
        .replace('\n', "\n    ");

    if wiring.link {
        let (ok, detail, hint) = match std::fs::read_link(&config) {
            Ok(target) if target == fragment => (true, config.display().to_string(), String::new()),
            Ok(target) => (
                false,
                format!("{} points at {}", config.display(), target.display()),
                format!("please relink it:\n    {line}"),
            ),
            Err(_) => (
                false,
                format!("{} does not exist", config.display()),
                format!("please link the palette:\n    {line}"),
            ),
        };
        return Check {
            section: "applications".to_owned(),
            name: wiring.app.to_owned(),
            required: false,
            ok,
            detail,
            hint,
        };
    }

    let kind = config_kind(&config);
    let (ok, detail, hint) = match kind {
        ConfigKind::Absent if !wiring.create => (
            false,
            missing_config(wiring, &config),
            uncreated_hint(wiring),
        ),
        ConfigKind::Absent => (
            false,
            format!("{} does not exist", config.display()),
            format!("please create it and add:\n    {line}"),
        ),
        ConfigKind::Other => (
            false,
            format!("{} is not a regular file", config.display()),
            String::new(),
        ),
        _ if config.is_file() && includes_riso(&config, wiring) => {
            (true, config.display().to_string(), String::new())
        }
        ConfigKind::Symlink => (
            false,
            format!("{} is a symlink, managed elsewhere", config.display()),
            format!("please add to its source:\n    {line}"),
        ),
        ConfigKind::File => (
            false,
            format!("{} does not read riso's fragment", config.display()),
            format!("please add to it:\n    {line}"),
        ),
    };
    Check {
        section: "applications".to_owned(),
        name: wiring.app.to_owned(),
        required: false,
        ok,
        detail,
        hint,
    }
}

/// What sits at a config path, seen without reading it or following a
/// link: reading a FIFO would block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigKind {
    Absent,
    File,
    Symlink,
    /// A directory, FIFO, socket or device.
    Other,
}

pub(crate) fn config_kind(path: &Path) -> ConfigKind {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ConfigKind::Absent,
        Err(_) => ConfigKind::Other,
        Ok(meta) if meta.file_type().is_symlink() => ConfigKind::Symlink,
        Ok(meta) if meta.is_file() => ConfigKind::File,
        Ok(_) => ConfigKind::Other,
    }
}

/// Why a config riso does not create is missing, naming a hyprlang
/// Hyprland config riso leaves alone.
pub(crate) fn missing_config(wiring: &Wiring, config: &Path) -> String {
    let hyprlang = config.with_extension("conf");
    if wiring.app == "hyprland" && hyprlang.is_file() {
        return format!(
            "{} is hyprlang; riso themes Hyprland 0.55+ through {}, which does not exist",
            hyprlang.display(),
            config.display()
        );
    }
    format!("{} does not exist", config.display())
}

fn uncreated_hint(wiring: &Wiring) -> String {
    format!(
        "riso does not create it; once it exists, riso config wire {} adds its line",
        wiring.app
    )
}

/// The human rendering: a bold green V or red X per line, hints indented
/// under the lines that need them.
pub fn print(checks: &[Check]) {
    let color = std::io::stdout().is_terminal();
    let (good, bad, reset) = if color {
        ("\x1b[1;32mV\x1b[0m", "\x1b[1;31mX\x1b[0m", "\x1b[0m")
    } else {
        ("V", "X", "")
    };
    let dim = if color { "\x1b[2m" } else { "" };

    let mut section = "";
    for check in checks {
        if check.section != section {
            if !section.is_empty() {
                println!();
            }
            println!("{dim}{}:{reset}", check.section);
            section = &check.section;
        }
        let mark = if check.ok { good } else { bad };
        println!("{mark} {:<16} {}", check.name, check.detail);
        if !check.hint.is_empty() {
            for line in check.hint.lines() {
                println!("  {dim}{line}{reset}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_wiring_to_a_missing_fragment_is_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (home, current) = (dir.path().join("config"), dir.path().join("current"));
        std::fs::create_dir_all(home.join("hypr")).expect("mkdir");
        std::fs::create_dir_all(home.join("kitty")).expect("mkdir");
        std::fs::create_dir_all(home.join("noctalia/palettes")).expect("mkdir");
        std::fs::create_dir_all(&current).expect("mkdir");
        let at = |name: &str| current.join(name).display().to_string();
        std::fs::write(
            home.join("hypr/hyprlock.conf"),
            format!("source = {}\n", at("hyprlock.conf")),
        )
        .expect("hyprlock");
        // Commented out, and present: neither is reported.
        std::fs::write(
            home.join("kitty/kitty.conf"),
            format!("# include {}\n", at("kitty.conf")),
        )
        .expect("kitty");
        std::fs::write(current.join("noctalia.json"), "{}").expect("fragment");
        std::os::unix::fs::symlink(
            current.join("noctalia.json"),
            home.join("noctalia/palettes/riso.json"),
        )
        .expect("link");

        assert_eq!(
            unproduced_fragments(&home, &current),
            vec![(
                home.join("hypr/hyprlock.conf"),
                current.join("hyprlock.conf")
            )]
        );

        std::fs::remove_file(current.join("noctalia.json")).expect("rm");
        assert_eq!(unproduced_fragments(&home, &current).len(), 2);
        // A config wired to another state directory is not this apply's.
        assert!(unproduced_fragments(&home, &dir.path().join("elsewhere")).is_empty());
    }

    #[test]
    fn a_config_that_is_not_a_regular_file_is_not_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (home, current) = (dir.path().join("config"), dir.path().join("current"));
        std::fs::create_dir_all(home.join("kitty")).expect("mkdir");
        std::fs::create_dir_all(&current).expect("mkdir");
        let status = std::process::Command::new("mkfifo")
            .arg(home.join("kitty/kitty.conf"))
            .status()
            .expect("mkfifo");
        assert!(status.success());

        // Opening a FIFO with no writer blocks, so a read would never return.
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(unproduced_fragments(&home, &current));
        });
        let found = result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("returns without reading the FIFO");
        assert!(found.is_empty());
    }
}
