//! Applying a theme: from a name to the files on disk, and a live desktop.
//!
//! The step order is load-bearing. Rendering happens in a staging directory
//! and only a finished staging directory is swapped in, so a reader never sees
//! a half-written theme, and a failed render leaves the previous one in place.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::background::{self, Media, Mode, Painter};
use crate::desktop::{Desktop, Payload};
use crate::error::IoError;
use crate::names::{locate, normalize_name, resolve_name};
use crate::palette::Warning;
use crate::plugin;
use crate::reload::{Executor, ReloadError};
use crate::theme::{load_palette, render_theme, Options as RenderOptions, Report};

const PALETTE_FILE: &str = "colors.toml";
const SHELL_FILE: &str = "shell.toml";
const CURRENT_DIR: &str = "current";
const THEME_DIR: &str = "theme";
const THEME_NAME_FILE: &str = "theme.name";
const BACKGROUNDS_DIR: &str = "backgrounds";
const BACKGROUND_LINK: &str = "background";

#[derive(Debug, Error)]
pub enum ApplyError {
    #[error("no theme named '{0}' in any theme directory")]
    NotFound(String),
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Reload(#[from] ReloadError),
    #[error(transparent)]
    Plugin(crate::plugin::PluginError),
}

/// Which parts of a theme an apply touches.
///
/// A theme is not one thing: config files, a wallpaper, and the retinting of
/// applications that read neither. Applying them separately is what lets a
/// wallpaper change without disturbing a hand-tuned palette.
#[derive(Debug, Clone)]
pub struct Parts {
    /// Render the theme's config files.
    pub files: bool,
    /// Pick and link the wallpaper.
    pub background: bool,
    /// Run the per-application retint hooks.
    pub hooks: bool,
    /// Restrict rendering to these output names, e.g. `ghostty.conf`.
    /// Empty means every template. Naming any of them keeps the files already
    /// in place, so a partial apply adds to the current theme instead of
    /// replacing it.
    pub only: Vec<String>,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            files: true,
            background: true,
            hooks: true,
            only: Vec::new(),
        }
    }
}

impl Parts {
    /// True when the apply is narrower than the whole theme, and so must build
    /// on what is already there rather than start from nothing.
    fn is_partial(&self) -> bool {
        !self.only.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    /// Theme name as the user typed it; it is normalized before lookup.
    pub name: String,
    /// Theme directories, weakest first: a later one overlays an earlier one.
    pub theme_dirs: Vec<PathBuf>,
    /// Template directories, strongest first.
    pub template_dirs: Vec<PathBuf>,
    /// Where the generated theme lives, typically ~/.local/state/omarchy.
    pub state_dir: PathBuf,
    /// Extra directories to look in for this theme's wallpapers.
    pub background_dirs: Vec<PathBuf>,
    /// Commands run after the swap to retint applications that read neither
    /// the palette nor the generated files.
    pub hooks: Vec<String>,
    /// Which parts of the theme to apply.
    pub parts: Parts,
    /// Fall back to the templates compiled into the binary for outputs that
    /// no template directory claims.
    pub builtin_templates: bool,
    /// Plugin directories, weakest first.
    pub plugin_dirs: Vec<PathBuf>,
    /// Home directory, for expanding the `~/` in plugin targets.
    pub home: PathBuf,
    /// Which desktop to notify once the theme is in place.
    pub desktop: Desktop,
    /// Quickshell configuration directory of the running shell, when the
    /// desktop is one that runs on Quickshell.
    pub shell_config: Option<PathBuf>,
    /// Skip telling the running desktop about the change.
    pub skip_reload: bool,
    /// The user's own wallpaper command, run alongside the desktop's.
    pub painter: Option<Painter>,
    /// The scaling mode handed to the painter.
    pub background_mode: Mode,
}

#[derive(Debug, Default)]
pub struct Applied {
    pub name: String,
    pub sources: Vec<PathBuf>,
    pub target: PathBuf,
    pub report: Report,
    pub warnings: Vec<Warning>,
    /// The wallpaper now in use, when one was chosen.
    pub background: Option<PathBuf>,
    /// Hooks that were run, in the order they were run.
    pub hooks_run: Vec<String>,
    /// What each plugin did.
    pub plugins: Vec<plugin::Applied>,
    /// How the configured `background-command` failed, if it did. The
    /// theme is in place either way; the caller decides what to report.
    pub painter_error: Option<ReloadError>,
    /// How handing the desktop a scaling mode still pending failed, if it did.
    pub mode_error: Option<background::ModeError>,
    /// How telling the desktop failed, if it did. Like the painter's, it
    /// stops nothing that does not depend on it.
    pub reload_error: Option<ApplyError>,
}

/// Apply `request.name`, in whole or in the parts the request names.
pub fn apply(request: &Request, exec: &dyn Executor) -> Result<Applied, ApplyError> {
    let mut name = normalize_name(&request.name);
    let mut sources = locate(&name, &request.theme_dirs);
    if sources.is_empty() {
        match resolve_name(&name, &request.theme_dirs) {
            Some(resolved) => {
                sources = locate(&resolved, &request.theme_dirs);
                name = resolved;
            }
            None => return Err(ApplyError::NotFound(name)),
        }
    }
    if sources.is_empty() {
        return Err(ApplyError::NotFound(name));
    }

    let current = request.state_dir.join(CURRENT_DIR);
    let target = current.join(THEME_DIR);

    let mut applied = Applied {
        name: name.clone(),
        sources: sources.clone(),
        target: target.clone(),
        ..Default::default()
    };

    if request.parts.files {
        // The pid keeps two concurrent applies from sharing a staging
        // directory; the rename at the end decides which one wins.
        let staging = current.join(format!("next-theme.{}", std::process::id()));

        let outcome = build(request, &sources, &staging, &target);
        if outcome.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        let (report, warnings) = outcome?;
        applied.report = report;
        applied.warnings = warnings;

        swap(&staging, &target)?;
        crate::atomic::write_atomic(&current.join(THEME_NAME_FILE), &format!("{name}\n"))?;
        sweep_stale_staging(&current);
    }

    if request.parts.background {
        applied.background = set_background(request, &name, &target, &current)?;
    }

    if !request.skip_reload {
        applied.reload_error = notify(
            request.desktop,
            &target,
            request.shell_config.as_deref(),
            exec,
        )
        .err();
        // A desktop that draws its own wallpaper repaints it only when told:
        // handing over the palette retints the shell, it does not change the
        // image. Best effort, like every other consumer of the theme.
        if let Some(image) = &applied.background {
            applied.mode_error = background::deliver_pending_mode(
                request.desktop,
                exec,
                &request.state_dir,
                request.background_mode,
            )
            .err();
            let _ = request
                .desktop
                .set_background(exec, image, request.shell_config.as_deref());
            if let Some(painter) = &request.painter {
                applied.painter_error = painter.paint(exec, image, request.background_mode).err();
            }
        }
        request.desktop.post_apply(exec, &name);
    }

    if request.parts.hooks {
        applied.hooks_run = run_hooks(exec, &request.hooks);
        applied.plugins = run_plugins(request, &target, exec)?;
    }

    Ok(applied)
}

/// Populate a staging directory: theme files first, then whatever the
/// templates add. Copying first is what gives a hand-written file priority.
///
/// A partial apply seeds the staging directory from the theme already in
/// place, so files it does not name survive.
fn build(
    request: &Request,
    sources: &[PathBuf],
    staging: &Path,
    target: &Path,
) -> Result<(Report, Vec<Warning>), ApplyError> {
    if staging.exists() {
        std::fs::remove_dir_all(staging).map_err(|e| IoError::Write(staging.into(), e))?;
    }
    std::fs::create_dir_all(staging).map_err(|e| IoError::Write(staging.into(), e))?;

    if request.parts.is_partial() && target.is_dir() {
        copy_tree(target, staging)?;
    }

    for source in sources {
        copy_tree(source, staging)?;
    }
    write_derived_palette(staging)?;

    let (palette, warnings) = load_palette(staging)?;
    let report = render_theme(
        &palette,
        staging,
        &RenderOptions {
            template_dirs: request.template_dirs.clone(),
            only: request.parts.only.clone(),
            dry_run: false,
            builtin: request.builtin_templates,
            theme_dir: None,
        },
    )?;

    Ok((report, warnings))
}

/// Give a theme that carries its palette as `alacritty.toml` alone a
/// `colors.toml`, since that file is what the shell and every consumer
/// reading the applied theme from disk look for.
fn write_derived_palette(staging: &Path) -> Result<(), ApplyError> {
    let palette = staging.join(PALETTE_FILE);
    if palette.exists() {
        return Ok(());
    }
    let derived = std::fs::read_to_string(staging.join("alacritty.toml"))
        .ok()
        .and_then(|text| crate::alacritty::derive_palette(&text));
    if let Some(derived) = derived {
        crate::atomic::write_atomic(&palette, &derived)?;
    }
    Ok(())
}

/// Settle the theme's wallpaper and point the current-background link at it:
/// the one remembered for the theme, else the one showing, else the first.
/// A theme with no images leaves the link untouched.
fn set_background(
    request: &Request,
    name: &str,
    target: &Path,
    current: &Path,
) -> Result<Option<PathBuf>, ApplyError> {
    // User directories are named after the theme; the theme's own images sit
    // beside its config files.
    let mut dirs: Vec<PathBuf> = request
        .background_dirs
        .iter()
        .map(|dir| dir.join(name))
        .collect();
    dirs.push(target.join(BACKGROUNDS_DIR));

    let media = request.desktop.media().with(request.painter.as_ref());
    let images = background::candidates(&dirs, media);
    let link_path = current.join(BACKGROUND_LINK);

    // A theme the user has already picked a wallpaper for gets that one back,
    // which is what makes a theme a look rather than a lottery.
    // A video remembered from a desktop that plays them is no choice on one
    // that cannot, but it stays on record for when that desktop is back.
    let remembered = background::remembered(&request.state_dir, name);
    let usable = remembered
        .clone()
        .filter(|path| media == Media::ImagesAndVideos || !background::is_video(path));
    let chosen = match usable {
        Some(remembered) => remembered,
        None => {
            // The first apply of a theme settles its wallpaper: what is
            // already showing when it belongs to this theme, else the first
            // image. Never an advance: applying is also what a boot and a
            // shell switch do, and neither should shuffle the desktop.
            // Moving through the images is what `backgrounds next` is for.
            let showing = background::current(&link_path).filter(|s| images.contains(s));
            let Some(settled) = showing.or_else(|| images.first().cloned()) else {
                return Ok(None);
            };
            if remembered.is_none() {
                let _ = background::remember(&request.state_dir, name, &settled);
            }
            settled
        }
    };
    background::link(&link_path, &chosen)?;
    Ok(Some(chosen))
}

/// Render every plugin against the theme that was just applied.
///
/// Plugins reach applications that read neither the palette nor the generated
/// files, so they run after the swap and read the palette from what landed.
fn run_plugins(
    request: &Request,
    target: &Path,
    exec: &dyn Executor,
) -> Result<Vec<plugin::Applied>, ApplyError> {
    if request.plugin_dirs.is_empty() {
        return Ok(Vec::new());
    }
    let plugins = plugin::discover(&request.plugin_dirs).map_err(ApplyError::Plugin)?;
    if plugins.is_empty() {
        return Ok(Vec::new());
    }

    let (palette, _) = load_palette(target)?;
    let mut store = crate::snapshot::Store::open(&request.state_dir.join("ownership"))?;

    // One broken plugin does not silence the others: the theme is already on
    // disk by now, so each failure is reported on its own plugin and the rest
    // still run, the same tolerance the hooks get.
    Ok(plugins
        .iter()
        .map(
            |p| match plugin::apply(p, &palette, &request.home, Some(&mut store), exec) {
                Ok(applied) => applied,
                Err(error) => plugin::Applied {
                    id: p.manifest.id.clone(),
                    skipped: Some(error.to_string()),
                    ..Default::default()
                },
            },
        )
        .collect())
}

/// Run the retint hooks for applications that read neither the palette nor the
/// generated files.
///
/// A hook that cannot start is skipped rather than fatal: the theme is already
/// on disk, and losing it because one editor is absent would be worse.
fn run_hooks(exec: &dyn Executor, hooks: &[String]) -> Vec<String> {
    hooks
        .iter()
        .filter(|hook| !hook.trim().is_empty())
        .filter_map(|hook| {
            let mut words = hook.split_whitespace();
            let program = words.next()?;
            let args: Vec<String> = words.map(str::to_owned).collect();
            exec.run(program, &args).ok().map(|()| hook.clone())
        })
        .collect()
}

/// Replace `target` with `staging`.
///
/// Directories cannot be renamed over a non-empty directory, so the previous
/// theme moves aside first and is removed once the new one is in place.
fn swap(staging: &Path, target: &Path) -> Result<(), IoError> {
    let parent = target
        .parent()
        .ok_or_else(|| IoError::NoParent(target.into()))?;
    std::fs::create_dir_all(parent).map_err(|e| IoError::Write(parent.into(), e))?;

    let previous = target.with_file_name(format!("theme.previous.{}", std::process::id()));
    let had_previous = target.exists();
    if had_previous {
        std::fs::rename(target, &previous).map_err(|e| IoError::Write(target.into(), e))?;
    }

    match std::fs::rename(staging, target) {
        Ok(()) => {
            if had_previous {
                let _ = std::fs::remove_dir_all(&previous);
            }
            Ok(())
        }
        Err(error) => {
            // Put the old theme back rather than leaving the desktop with none.
            if had_previous {
                let _ = std::fs::rename(&previous, target);
            }
            Err(IoError::Write(target.into(), error))
        }
    }
}

/// Hand the new theme to the running desktop, in whatever form it wants it.
fn notify(
    desktop: Desktop,
    target: &Path,
    shell_config: Option<&Path>,
    exec: &dyn Executor,
) -> Result<(), ApplyError> {
    let read = |name: &str| std::fs::read(target.join(name)).ok();
    let payload = Payload {
        colors: read(PALETTE_FILE),
        shell: read(SHELL_FILE),
        shell_config: shell_config.map(Path::to_path_buf),
    };

    desktop.reload(exec, &payload)?;
    Ok(())
}

/// Remove staging directories a crashed apply left behind.
///
/// Each carries the pid that made it; one whose process is gone belongs to
/// nobody. A live pid's directory is left alone, so a concurrent apply is
/// never disturbed. Best effort: a leftover is clutter, not a failure.
fn sweep_stale_staging(current: &Path) {
    let Ok(entries) = std::fs::read_dir(current) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stale = ["next-theme.", "theme.previous."]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix))
            .and_then(|pid| pid.parse::<u32>().ok())
            .is_some_and(|pid| !Path::new(&format!("/proc/{pid}")).exists());
        if stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Copy `from` into `to`, overwriting files that already exist.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), IoError> {
    std::fs::create_dir_all(to).map_err(|e| IoError::Write(to.into(), e))?;

    let entries = std::fs::read_dir(from).map_err(|e| IoError::Read(from.into(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| IoError::Read(from.into(), e))?;
        // A clone's history and hooks are not part of the theme, and the
        // gate never judged them.
        if crate::validate::is_repository_metadata(&entry.file_name()) {
            continue;
        }
        let source = entry.path();
        let destination = to.join(entry.file_name());

        let kind = entry
            .file_type()
            .map_err(|e| IoError::Read(source.clone(), e))?;
        if kind.is_dir() {
            copy_tree(&source, &destination)?;
        } else {
            std::fs::copy(&source, &destination)
                .map_err(|e| IoError::Write(destination.clone(), e))?;
            // What riso writes belongs to the user. A theme shipped by a
            // package manager can be read-only, the Nix store above all, and
            // fs::copy carries that along: normalize, or the generated tree
            // cannot be edited or cleanly replaced.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&destination, std::fs::Permissions::from_mode(0o644));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reload::RecordingExecutor;

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        system: PathBuf,
        user: PathBuf,
        templates: PathBuf,
        state: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(
            &root.join("system/tokyo-night/colors.toml"),
            "background = \"#1a1b26\"\nforeground = \"#a9b1d6\"\n",
        );
        write(
            &root.join("templates/app.conf.tpl"),
            "bg={{ background }}\n",
        );
        Fixture {
            system: root.join("system"),
            user: root.join("user"),
            templates: root.join("templates"),
            state: root.join("state"),
            _dir: dir,
        }
    }

    fn request(f: &Fixture, name: &str) -> Request {
        Request {
            name: name.to_owned(),
            theme_dirs: vec![f.system.clone(), f.user.clone()],
            template_dirs: vec![f.templates.clone()],
            state_dir: f.state.clone(),
            background_dirs: Vec::new(),
            hooks: Vec::new(),
            parts: Parts::default(),
            // The fixture asserts on its own templates, so the built-ins would
            // only add noise.
            builtin_templates: false,
            plugin_dirs: Vec::new(),
            home: f.state.clone(),
            desktop: Desktop::Omarchy,
            shell_config: None,
            skip_reload: false,
            painter: None,
            background_mode: Mode::default(),
        }
    }

    #[test]
    fn copied_files_are_writable_even_from_a_read_only_source() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("store/theme");
        write(&source.join("colors.toml"), "background = \"#000000\"\n");
        std::fs::set_permissions(
            source.join("colors.toml"),
            std::fs::Permissions::from_mode(0o444),
        )
        .expect("chmod");

        let out = dir.path().join("out");
        copy_tree(&source, &out).expect("copy");

        let mode = std::fs::metadata(out.join("colors.toml"))
            .expect("stat")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644, "store permissions must not propagate");
    }

    #[test]
    fn renders_and_swaps_the_theme_in() {
        let f = fixture();
        let recorder = RecordingExecutor::default();

        let applied = apply(&request(&f, "Tokyo Night"), &recorder).expect("apply");

        assert_eq!(applied.name, "tokyo-night");
        assert_eq!(
            std::fs::read_to_string(applied.target.join("app.conf")).expect("read"),
            "bg=#1a1b26\n"
        );
        assert_eq!(
            std::fs::read_to_string(f.state.join("current/theme.name")).expect("read"),
            "tokyo-night\n"
        );
    }

    #[test]
    fn a_desktop_that_cannot_be_told_does_not_stop_the_rest() {
        /// No hyprctl on the PATH: spawning it fails, everything else runs.
        #[derive(Default)]
        struct NoHyprctl(RecordingExecutor);
        impl Executor for NoHyprctl {
            fn run(&self, program: &str, args: &[String]) -> Result<(), ReloadError> {
                if program == "hyprctl" {
                    return Err(ReloadError::Spawn(
                        program.to_owned(),
                        std::io::Error::from(std::io::ErrorKind::NotFound),
                    ));
                }
                self.0.run(program, args)
            }
            fn capture(&self, program: &str, args: &[String]) -> Result<String, ReloadError> {
                self.0.capture(program, args)
            }
        }
        let f = fixture();
        write(&f.system.join("tokyo-night/backgrounds/1-night.png"), "png");
        let mut request = request(&f, "tokyo-night");
        request.desktop = Desktop::Hyprland;
        request.painter = Some(Painter {
            command: "viewer \"$1\"".to_owned(),
            videos: false,
        });
        request.hooks = vec!["retint-editor".to_owned()];
        let exec = NoHyprctl::default();

        let applied = apply(&request, &exec).expect("the theme is in place");

        assert!(applied.reload_error.is_some());
        let calls = exec.0.calls();
        assert!(
            calls.iter().any(|c| c.starts_with("sh -c viewer")),
            "{calls:?}"
        );
        assert_eq!(applied.hooks_run, ["retint-editor"]);
    }

    #[test]
    fn a_theme_switch_hands_over_wallpaper_and_runs_the_retint_hooks() {
        let f = fixture();
        write(&f.system.join("tokyo-night/backgrounds/1-night.png"), "png");
        let recorder = RecordingExecutor::default();

        let applied = apply(&request(&f, "tokyo-night"), &recorder).expect("apply");

        assert!(applied.background.is_some());
        let calls = recorder.calls();
        assert!(
            calls.iter().any(|c| c.contains("background set")),
            "the shell was never told about the wallpaper: {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|c| c.trim_end() == "omarchy-restart-terminal"),
            "the retint hooks did not run: {calls:?}"
        );
    }

    #[test]
    fn a_theme_comes_back_to_the_wallpaper_it_was_left_on() {
        let f = fixture();
        for name in ["1-night.png", "2-dawn.png", "3-dusk.png"] {
            write(&f.system.join("tokyo-night/backgrounds").join(name), "png");
        }
        let chosen = f.state.join("current/theme/backgrounds/3-dusk.png");

        // First apply settles on the first image, nothing being on show.
        let first = apply(&request(&f, "tokyo-night"), &RecordingExecutor::default())
            .expect("apply")
            .background
            .expect("a background");
        assert!(first.ends_with("1-night.png"), "{}", first.display());

        // Re-applying is what a shell switch does, and it must not shuffle.
        let unchanged = apply(&request(&f, "tokyo-night"), &RecordingExecutor::default())
            .expect("apply")
            .background
            .expect("a background");
        assert_eq!(unchanged, first, "re-applying moved the wallpaper");

        background::remember(&f.state, "tokyo-night", &chosen).expect("remember");

        // A later choice replaces it.
        let again = apply(&request(&f, "tokyo-night"), &RecordingExecutor::default())
            .expect("apply")
            .background
            .expect("a background");
        assert_eq!(again, chosen);
    }

    #[test]
    fn a_clones_repository_metadata_stays_out_of_the_applied_theme() {
        let f = fixture();
        write(
            &f.system.join("tokyo-night/.git/hooks/post-checkout"),
            "#!/bin/sh\n",
        );
        write(&f.system.join("tokyo-night/.gitignore"), "*.swp\n");

        apply(&request(&f, "tokyo-night"), &RecordingExecutor::default()).expect("apply");

        let applied = f.state.join("current/theme");
        assert!(applied.join("colors.toml").is_file());
        assert!(
            !applied.join(".git").exists(),
            "the clone's history was copied"
        );
        assert!(!applied.join(".gitignore").exists());
    }

    #[test]
    fn a_palette_derived_from_alacritty_toml_is_written_for_the_shell() {
        let f = fixture();
        write(&f.system.join("legacy/alacritty.toml"), ALACRITTY);

        apply(&request(&f, "legacy"), &RecordingExecutor::default()).expect("apply");

        let colors = std::fs::read_to_string(f.state.join("current/theme/colors.toml"))
            .expect("colors.toml written");
        assert!(colors.contains("accent = \"#0000ff\""), "{colors}");
    }

    const ALACRITTY: &str = "[colors.normal]\nblack = \"#111111\"\nred = \"#ff0000\"\ngreen = \"#00ff00\"\nyellow = \"#ffff00\"\nblue = \"#0000ff\"\nmagenta = \"#ff00ff\"\ncyan = \"#00ffff\"\nwhite = \"#eeeeee\"\n";

    #[test]
    fn backgrounds_from_a_tree_beneath_the_theme_join_it_and_lose_to_its_own() {
        let f = fixture();
        let packaged = f.system.with_file_name("packaged");
        write(
            &packaged.join("tokyo-night/backgrounds/1-night.png"),
            "packaged",
        );
        write(
            &packaged.join("tokyo-night/backgrounds/2-dawn.png"),
            "packaged",
        );
        for nested in ["loops", "intros"] {
            write(
                &packaged.join(format!("tokyo-night/backgrounds/{nested}/2-dawn.mp4")),
                "packaged",
            );
        }
        write(&f.system.join("tokyo-night/backgrounds/1-night.png"), "own");
        let mut request = request(&f, "tokyo-night");
        request.theme_dirs.insert(0, packaged);

        let applied = apply(&request, &RecordingExecutor::default()).expect("apply");

        let backgrounds = f.state.join("current/theme/backgrounds");
        assert_eq!(applied.background, Some(backgrounds.join("1-night.png")));
        assert!(backgrounds.join("2-dawn.png").is_file());
        assert!(backgrounds.join("loops/2-dawn.mp4").is_file());
        assert!(backgrounds.join("intros/2-dawn.mp4").is_file());
        assert_eq!(
            std::fs::read_to_string(backgrounds.join("1-night.png")).expect("read"),
            "own"
        );
    }

    #[test]
    fn a_video_is_a_wallpaper_only_on_a_desktop_that_plays_it() {
        let f = fixture();
        write(&f.system.join("tokyo-night/backgrounds/1-loop.mp4"), "mp4");
        write(&f.system.join("tokyo-night/backgrounds/2-still.png"), "png");
        let video = f.state.join("current/theme/backgrounds/1-loop.mp4");

        let mut request = request(&f, "tokyo-night");
        let applied = apply(&request, &RecordingExecutor::default()).expect("apply");
        assert_eq!(applied.background.as_ref(), Some(&video));

        // The video stays remembered, but Hyprland alone has nothing to play it.
        request.desktop = Desktop::Hyprland;
        let applied = apply(&request, &RecordingExecutor::default()).expect("apply");
        let chosen = applied.background.expect("a background");
        assert!(chosen.ends_with("2-still.png"), "{}", chosen.display());

        request.desktop = Desktop::Omarchy;
        let applied = apply(&request, &RecordingExecutor::default()).expect("apply");
        assert_eq!(applied.background, Some(video), "the video was forgotten");
    }

    #[test]
    fn a_painter_that_plays_videos_gets_them_on_any_desktop() {
        let f = fixture();
        write(&f.system.join("tokyo-night/backgrounds/1-loop.mp4"), "mp4");
        let mut request = request(&f, "tokyo-night");
        request.desktop = Desktop::Hyprland;
        request.painter = Some(Painter {
            command: "player \"$1\"".to_owned(),
            videos: true,
        });
        request.background_mode = Mode::Tile;
        let recorder = RecordingExecutor::default();

        let applied = apply(&request, &recorder).expect("apply");

        let video = f.state.join("current/theme/backgrounds/1-loop.mp4");
        assert_eq!(applied.background.as_ref(), Some(&video));
        let painted = format!("sh -c player \"$1\" riso {} tile", video.display());
        assert!(
            recorder.calls().contains(&painted),
            "the painter was not run: {:?}",
            recorder.calls()
        );
    }

    #[test]
    fn first_apply_keeps_the_wallpaper_already_on_show() {
        let f = fixture();
        for name in ["1-night.png", "2-dawn.png"] {
            write(&f.system.join("tokyo-night/backgrounds").join(name), "png");
        }
        // What a boot finds: the link points at an image of this theme in
        // the rendered state, but no choice is on record yet.
        let showing = f.state.join("current/theme/backgrounds/2-dawn.png");
        let link = f.state.join("current/background");
        std::fs::create_dir_all(link.parent().unwrap()).expect("mkdir");
        background::link(&link, &showing).expect("link");

        let applied = apply(&request(&f, "tokyo-night"), &RecordingExecutor::default())
            .expect("apply")
            .background
            .expect("a background");
        assert!(
            applied.ends_with("2-dawn.png"),
            "the boot shuffled the wallpaper: {}",
            applied.display()
        );
    }

    #[test]
    fn a_remembered_wallpaper_that_is_gone_does_not_strand_the_theme() {
        let f = fixture();
        write(&f.system.join("tokyo-night/backgrounds/1-night.png"), "png");
        background::remember(&f.state, "tokyo-night", Path::new("/gone/never-was.png"))
            .expect("remember");

        let applied = apply(&request(&f, "tokyo-night"), &RecordingExecutor::default())
            .expect("apply")
            .background
            .expect("a background");
        assert!(applied.ends_with("1-night.png"), "{}", applied.display());
    }

    #[test]
    fn leaves_no_staging_directory_behind() {
        let f = fixture();
        apply(&request(&f, "tokyo-night"), &RecordingExecutor::default()).expect("apply");

        let leftovers: Vec<_> = std::fs::read_dir(f.state.join("current"))
            .expect("readdir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("next-theme") || name.starts_with("theme.previous"))
            .collect();
        assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
    }

    #[test]
    fn a_user_theme_overlays_the_shipped_one() {
        let f = fixture();
        // Same name, and it hand-writes the file the template would generate.
        write(&f.user.join("tokyo-night/app.conf"), "hand written\n");

        let applied =
            apply(&request(&f, "tokyo-night"), &RecordingExecutor::default()).expect("apply");

        assert_eq!(applied.sources.len(), 2, "both directories contribute");
        assert_eq!(
            std::fs::read_to_string(applied.target.join("app.conf")).expect("read"),
            "hand written\n"
        );
    }

    #[test]
    fn applying_twice_replaces_the_previous_theme() {
        let f = fixture();
        write(
            &f.system.join("other/colors.toml"),
            "background = \"#ffffff\"\n",
        );

        apply(&request(&f, "tokyo-night"), &RecordingExecutor::default()).expect("first");
        let applied = apply(&request(&f, "other"), &RecordingExecutor::default()).expect("second");

        assert_eq!(
            std::fs::read_to_string(applied.target.join("app.conf")).expect("read"),
            "bg=#ffffff\n"
        );
        assert_eq!(
            std::fs::read_to_string(f.state.join("current/theme.name")).expect("read"),
            "other\n"
        );
    }

    #[test]
    fn hands_the_palette_to_the_running_desktop() {
        let f = fixture();
        let recorder = RecordingExecutor::default();

        apply(&request(&f, "tokyo-night"), &recorder).expect("apply");

        let calls = recorder.calls();
        assert!(
            calls[0].starts_with("omarchy-shell shell applyTheme "),
            "the palette handover must come first: {}",
            calls[0]
        );
        // colors.toml is copied from the theme, so its payload is never empty.
        let payloads: Vec<&str> = calls[0].split(' ').skip(3).collect();
        assert!(
            !payloads[0].is_empty(),
            "colors payload must carry the palette"
        );
    }

    #[test]
    fn skip_reload_touches_nothing_external() {
        let f = fixture();
        let recorder = RecordingExecutor::default();
        let mut req = request(&f, "tokyo-night");
        req.skip_reload = true;

        apply(&req, &recorder).expect("apply");

        assert!(recorder.calls().is_empty());
    }

    #[test]
    fn an_unknown_theme_is_an_error_that_names_it() {
        let f = fixture();
        let error =
            apply(&request(&f, "Nope"), &RecordingExecutor::default()).expect_err("should fail");
        assert!(matches!(error, ApplyError::NotFound(name) if name == "nope"));
    }

    #[test]
    fn a_failed_render_leaves_the_previous_theme_in_place() {
        let f = fixture();
        apply(&request(&f, "tokyo-night"), &RecordingExecutor::default()).expect("first");

        // A theme whose directory exists but carries no palette cannot render.
        std::fs::create_dir_all(f.system.join("broken")).expect("mkdir");
        let failed = apply(&request(&f, "broken"), &RecordingExecutor::default());

        assert!(failed.is_err());
        assert_eq!(
            std::fs::read_to_string(f.state.join("current/theme/app.conf")).expect("read"),
            "bg=#1a1b26\n",
            "the working theme must survive a failed apply"
        );
    }
}
