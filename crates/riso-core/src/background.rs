//! Choosing the desktop background that belongs to a theme.
//!
//! A theme ships a directory of images and the user may add more. Selection
//! cycles: applying the same theme twice moves to the next image, which is how
//! one theme offers several looks without becoming several themes.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::config::Config;
use crate::desktop::{Desktop, ModeDelivery};
use crate::error::IoError;
use crate::reload::{Executor, ReloadError};

const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp"];
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi"];

/// Which kinds of file may become the wallpaper.
///
/// A video is only a candidate where something on the desktop can play it;
/// anywhere else it would leave the screen blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Images,
    ImagesAndVideos,
}

impl Media {
    /// What the session can show, once a painter of the user's own is
    /// counted alongside the desktop.
    pub fn with(self, painter: Option<&Painter>) -> Self {
        match painter {
            Some(painter) if painter.videos => Self::ImagesAndVideos,
            _ => self,
        }
    }

    /// Whether `path` is a file of a kind this allows.
    pub fn accepts(self, path: &Path) -> bool {
        has_extension(path, IMAGE_EXTENSIONS) || (self == Self::ImagesAndVideos && is_video(path))
    }
}

/// Directory under the state tree holding one file per theme.
const CHOICES_DIR: &str = "backgrounds";

/// File under the state tree recording the scaling mode.
const MODE_FILE: &str = "current/background.mode";

/// How a wallpaper is scaled to the screen: the five modes of swaybg, which
/// most wallpaper daemons share.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// Cover the screen, cropping what overflows.
    #[default]
    Fill,
    /// Show the whole image, letterboxed.
    Fit,
    /// Native size, centred.
    Center,
    /// The screen's exact size, aspect ratio ignored.
    Stretch,
    /// Native size, repeated.
    Tile,
}

impl Mode {
    pub const NAMES: [&'static str; 5] = ["fill", "fit", "center", "stretch", "tile"];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Fit => "fit",
            Self::Center => "center",
            Self::Stretch => "stretch",
            Self::Tile => "tile",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "fill" => Some(Self::Fill),
            "fit" => Some(Self::Fit),
            "center" => Some(Self::Center),
            "stretch" => Some(Self::Stretch),
            "tile" => Some(Self::Tile),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
pub enum ModeError {
    #[error("{0}: '{1}' is not a background mode; riso backgrounds mode sets one")]
    Unknown(PathBuf, String),
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("the background mode did not reach the desktop: {0}")]
    Deliver(#[from] ReloadError),
}

/// The scaling mode on record, `fill` when none was ever chosen.
///
/// A value riso did not write is an error rather than a silent `fill`, so
/// a hand edit gone wrong is heard about.
pub fn mode(state: &Path) -> Result<Mode, ModeError> {
    Ok(recorded(state)?.0)
}

/// The mode on record and whether it still has to reach the desktop.
///
/// A pending mark names the mode the user asked for, which wins over the
/// mode file: writing the mark is what records a change, so riso stopping
/// before the mode file is written loses nothing. A blank mark leaves the
/// mode to the mode file.
fn recorded(state: &Path) -> Result<(Mode, bool), ModeError> {
    let pending = state.join(MODE_PENDING_FILE);
    let Some(text) = read_if_present(&pending)? else {
        return Ok((mode_file(state)?, false));
    };
    match parse_mode(&pending, &text)? {
        Some(mode) => Ok((mode, true)),
        None => Ok((mode_file(state)?, true)),
    }
}

/// The mode in the mode file, `fill` when it is absent or blank.
fn mode_file(state: &Path) -> Result<Mode, ModeError> {
    let path = state.join(MODE_FILE);
    let text = read_if_present(&path)?.unwrap_or_default();
    Ok(parse_mode(&path, &text)?.unwrap_or_default())
}

/// The mode named in `text`, read from `path`; `None` when it is blank.
fn parse_mode(path: &Path, text: &str) -> Result<Option<Mode>, ModeError> {
    match text.trim() {
        "" => Ok(None),
        name => Mode::from_name(name)
            .map(Some)
            .ok_or_else(|| ModeError::Unknown(path.into(), name.to_owned())),
    }
}

fn read_if_present(path: &Path) -> Result<Option<String>, IoError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(IoError::Read(path.into(), e)),
    }
}

/// Record `mode` as the one wallpapers are drawn with.
fn set_mode(state: &Path, mode: Mode) -> Result<(), IoError> {
    crate::atomic::write_atomic(&state.join(MODE_FILE), &format!("{}\n", mode.name()))
}

/// Present, naming the mode, while the recorded mode has not reached the
/// desktop's own wallpaper drawing: set with `--no-reload`, with no
/// Noctalia running, or refused by one.
const MODE_PENDING_FILE: &str = "current/background.mode.pending";

/// Held while the mode is recorded, or read and handed to the desktop.
/// Without it a delivery finishing late could mark a newer mode delivered.
/// The painter runs after it is released: a `background-command` may run
/// riso itself.
const MODE_LOCK_FILE: &str = "current/background.mode.lock";

/// What draws the wallpaper on a redraw: the desktop, and the user's own
/// painter with the image it is to draw.
pub struct Redraw<'a> {
    pub desktop: Desktop,
    pub exec: &'a dyn Executor,
    pub painter: Option<(&'a Painter, &'a Path)>,
}

/// How each part of a redraw failed. Every part is tried regardless.
#[derive(Debug, Default)]
pub struct Redrawn {
    pub mode_error: Option<ModeError>,
    pub painter_error: Option<ReloadError>,
}

impl Redrawn {
    /// A redraw that stopped before drawing: without a mode there is
    /// nothing to hand the painter.
    fn failed(error: ModeError) -> Self {
        Self {
            mode_error: Some(error),
            painter_error: None,
        }
    }
}

/// Record `mode` and, when `to` is given, draw the wallpaper with it.
/// Only a failure to record is an error here.
pub fn change_mode(state: &Path, mode: Mode, to: Option<Redraw>) -> Result<Redrawn, IoError> {
    let lock = lock_mode(state)?;
    set_mode_pending(state, Some(mode))?;
    set_mode(state, mode)?;
    let Some(to) = to else {
        return Ok(Redrawn::default());
    };
    let mode_error = deliver_locked(to.desktop, to.exec, state, mode).err();
    drop(lock);
    Ok(paint(mode, mode_error, &to))
}

/// Draw the wallpaper with the mode on record, handing it to the desktop
/// too when an earlier change has not arrived: the desktop keeps a mode of
/// its own, so riso hands it one only when the user asked for a change.
///
/// The mode is read once, under the lock, so the desktop and the painter
/// get the same one.
pub fn redraw(state: &Path, to: &Redraw) -> Redrawn {
    let lock = match lock_mode(state) {
        Ok(lock) => lock,
        Err(e) => return Redrawn::failed(e.into()),
    };
    let (mode, pending) = match recorded(state) {
        Ok(recorded) => recorded,
        Err(e) => return Redrawn::failed(e),
    };
    let mode_error = pending
        .then(|| deliver_locked(to.desktop, to.exec, state, mode).err())
        .flatten();
    drop(lock);
    paint(mode, mode_error, to)
}

/// Hand `mode` to the painter, once the mode lock is released.
fn paint(mode: Mode, mode_error: Option<ModeError>, to: &Redraw) -> Redrawn {
    let painter_error = to
        .painter
        .and_then(|(painter, image)| painter.paint(to.exec, image, mode).err());
    Redrawn {
        mode_error,
        painter_error,
    }
}

/// Hand `desktop` the mode, clearing the pending mark only once it is
/// confirmed and the mode file holds it. The caller holds the mode lock.
fn deliver_locked(
    desktop: Desktop,
    exec: &dyn Executor,
    state: &Path,
    mode: Mode,
) -> Result<(), ModeError> {
    if desktop.set_background_mode(exec, mode)? == ModeDelivery::Delivered {
        set_mode(state, mode)?;
        set_mode_pending(state, None)?;
    }
    Ok(())
}

/// Take the mode lock for `state`, waiting for any other riso holding it.
fn lock_mode(state: &Path) -> Result<std::fs::File, IoError> {
    let path = state.join(MODE_LOCK_FILE);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| IoError::Write(parent.into(), e))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| IoError::Write(path.clone(), e))?;
    file.lock().map_err(|e| IoError::Write(path, e))?;
    Ok(file)
}

/// Record the mode that still has to reach the desktop, or that none does.
fn set_mode_pending(state: &Path, pending: Option<Mode>) -> Result<(), IoError> {
    let path = state.join(MODE_PENDING_FILE);
    if let Some(mode) = pending {
        return crate::atomic::write_atomic(&path, &format!("{}\n", mode.name()));
    }
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(IoError::Write(path, e)),
        _ => Ok(()),
    }
}

/// The configuration option a painter comes from, named in its errors.
const COMMAND_OPTION: &str = "background-command";

/// A command of the user's own that draws the wallpaper, from
/// `background-command` in the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Painter {
    pub command: String,
    /// Whether the command plays videos as well as images.
    pub videos: bool,
}

impl Painter {
    /// The configured painter, when there is one.
    pub fn from_config(config: &Config) -> Option<Self> {
        config
            .background_command
            .as_ref()
            .filter(|command| !command.trim().is_empty())
            .map(|command| Self {
                command: command.clone(),
                videos: config.background_command_videos,
            })
    }

    /// Hand the command `image`, or its loop when the command plays videos
    /// and the image has one, and the scaling mode.
    ///
    /// The path is passed as `$1` and the mode as `$2`, never spliced into
    /// the command text, so no file name can change what the shell runs. A
    /// non-zero exit is an error that names the option, not the shell
    /// running it.
    pub fn paint(&self, exec: &dyn Executor, image: &Path, mode: Mode) -> Result<(), ReloadError> {
        let looped = self.videos.then(|| loop_for(image)).flatten();
        let file = looped.as_deref().unwrap_or(image);
        exec.run_checked(
            "sh",
            &[
                "-c".to_owned(),
                self.command.clone(),
                "riso".to_owned(),
                file.to_string_lossy().into_owned(),
                mode.name().to_owned(),
            ],
        )
        .map_err(|error| match error {
            ReloadError::Failed(_, why) => ReloadError::Failed(COMMAND_OPTION.to_owned(), why),
            other => other,
        })
    }
}

/// Wallpapers available for a theme, sorted, from every directory that has
/// any.
pub fn candidates(dirs: &[PathBuf], media: Media) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && media.accepts(path))
        .collect();
    found.sort();
    found
}

/// Directory beside a theme's images holding the video that plays in each
/// image's place, under the image's own name.
const LOOPS_DIR: &str = "loops";

/// The loop for `image`: a video in the `loops/` directory beside it with
/// the same name. The first in sorted order when several extensions exist.
pub fn loop_for(image: &Path) -> Option<PathBuf> {
    let stem = image.file_stem()?;
    let dir = image.parent()?.join(LOOPS_DIR);
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.file_stem() == Some(stem) && is_video(path) && path.is_file())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Whether `path` names a video by its extension.
pub fn is_video(path: &Path) -> bool {
    has_extension(path, VIDEO_EXTENSIONS)
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| extensions.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The image to show next, given what is showing now.
///
/// Cycling from the current one is what makes a second apply advance the
/// wallpaper; an unknown current image starts the list over.
pub fn next(images: &[PathBuf], current: Option<&Path>) -> Option<PathBuf> {
    if images.is_empty() {
        return None;
    }
    let index = current
        .and_then(|current| images.iter().position(|image| image == current))
        .map(|position| (position + 1) % images.len())
        .unwrap_or(0);
    images.get(index).cloned()
}

/// Where the chosen wallpaper of a theme is recorded.
///
/// One file per theme, holding a path. A theme the user never chose for has
/// no file, which is what tells the caller to fall back to cycling.
fn memory_path(state: &Path, theme: &str) -> PathBuf {
    state.join(CHOICES_DIR).join(theme)
}

/// The wallpaper this theme was last set to, if it is still there.
///
/// A remembered image that has since been deleted is no answer at all: the
/// caller cycles instead of pointing the desktop at nothing.
pub fn remembered(state: &Path, theme: &str) -> Option<PathBuf> {
    let recorded = std::fs::read_to_string(memory_path(state, theme)).ok()?;
    let path = PathBuf::from(recorded.trim());
    path.is_file().then_some(path)
}

/// Record that this theme is showing `image`.
///
/// Best effort by contract: the wallpaper is already on screen by the time
/// this runs, and failing to write a note is not worth undoing that.
pub fn remember(state: &Path, theme: &str, image: &Path) -> Result<(), IoError> {
    let path = memory_path(state, theme);
    let parent = path
        .parent()
        .ok_or_else(|| IoError::NoParent(path.clone()))?;
    std::fs::create_dir_all(parent).map_err(|e| IoError::Write(parent.into(), e))?;
    crate::atomic::write_atomic(&path, &format!("{}\n", image.display()))
}

/// Point `link` at `target`, replacing whatever it pointed at.
///
/// The link is built beside its destination and renamed over it, so a reader
/// never finds it missing.
pub fn link(link: &Path, target: &Path) -> Result<(), IoError> {
    let parent = link
        .parent()
        .ok_or_else(|| IoError::NoParent(link.into()))?;
    std::fs::create_dir_all(parent).map_err(|e| IoError::Write(parent.into(), e))?;

    let staging = link.with_file_name(format!(
        ".{}.riso-tmp",
        link.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "background".to_owned())
    ));
    let _ = std::fs::remove_file(&staging);

    std::os::unix::fs::symlink(target, &staging).map_err(|e| IoError::Write(staging.clone(), e))?;
    std::fs::rename(&staging, link).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        IoError::Write(link.into(), e)
    })
}

/// What `link` currently points at, if anything.
pub fn current(link: &Path) -> Option<PathBuf> {
    std::fs::read_link(link).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, "").expect("write");
    }

    #[test]
    fn collects_images_from_every_directory_sorted() {
        let dir = tempfile::tempdir().expect("tempdir");
        touch(&dir.path().join("theme/b.png"));
        touch(&dir.path().join("theme/a.jpg"));
        touch(&dir.path().join("user/c.JPEG"));
        touch(&dir.path().join("theme/notes.txt"));

        let found = candidates(
            &[dir.path().join("theme"), dir.path().join("user")],
            Media::Images,
        );

        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.jpg", "b.png", "c.JPEG"]);
    }

    #[test]
    fn a_missing_directory_contributes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(candidates(&[dir.path().join("absent")], Media::Images).is_empty());
    }

    fn painter(command: &str, videos: bool) -> Option<Painter> {
        Painter::from_config(&Config {
            background_command: Some(command.to_owned()),
            background_command_videos: videos,
            ..Config::default()
        })
    }

    #[test]
    fn a_painter_that_plays_videos_makes_them_wallpapers_anywhere() {
        assert_eq!(
            Media::Images.with(painter("player \"$1\"", true).as_ref()),
            Media::ImagesAndVideos
        );
        assert_eq!(
            Media::Images.with(painter("viewer \"$1\"", false).as_ref()),
            Media::Images
        );
        assert_eq!(Media::Images.with(None), Media::Images);
        assert_eq!(
            Media::ImagesAndVideos.with(painter("viewer \"$1\"", false).as_ref()),
            Media::ImagesAndVideos,
            "a still-only painter takes nothing from a desktop that plays videos"
        );
    }

    #[test]
    fn no_command_or_a_blank_one_is_no_painter() {
        assert_eq!(Painter::from_config(&Config::default()), None);
        assert_eq!(painter("  ", true), None);
    }

    #[test]
    fn runs_the_command_through_sh_with_the_file_and_the_mode_last() {
        let recorder = crate::reload::RecordingExecutor::default();
        painter("player \"$1\" \"$2\"", true)
            .expect("painter")
            .paint(&recorder, Path::new("/b/a; rm -rf ~.mp4"), Mode::Tile)
            .expect("paint");
        assert_eq!(
            recorder.calls(),
            ["sh -c player \"$1\" \"$2\" riso /b/a; rm -rf ~.mp4 tile"]
        );
    }

    #[test]
    fn the_mode_reaches_a_real_shell_as_its_second_argument() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        let command = format!("printf '%s|%s' \"$1\" \"$2\" > '{}'", log.display());
        painter(&command, false)
            .expect("painter")
            .paint(
                &crate::reload::ProcessExecutor,
                Path::new("/b/1.png"),
                Mode::Center,
            )
            .expect("paint");
        assert_eq!(
            std::fs::read_to_string(&log).expect("log"),
            "/b/1.png|center"
        );
    }

    #[test]
    fn the_mode_on_record_defaults_to_fill_and_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(mode(dir.path()).expect("mode"), Mode::Fill);
        for name in Mode::NAMES {
            let chosen = Mode::from_name(name).expect("known mode");
            change_mode(dir.path(), chosen, None).expect("set");
            assert_eq!(mode(dir.path()).expect("mode"), chosen);
            assert_eq!(chosen.name(), name);
        }
    }

    #[test]
    fn a_mode_riso_never_wrote_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        touch(&dir.path().join(MODE_FILE));
        assert_eq!(mode(dir.path()).expect("blank"), Mode::Fill);
        std::fs::write(dir.path().join(MODE_FILE), "zoom\n").expect("write");
        let error = mode(dir.path()).expect_err("unknown mode");
        assert!(error.to_string().contains("'zoom'"), "{error}");
    }

    /// A redraw with no painter: only the desktop's part.
    fn redraw_desktop(exec: &dyn Executor, state: &Path) -> Redrawn {
        redraw(
            state,
            &Redraw {
                desktop: Desktop::Hyprland,
                exec,
                painter: None,
            },
        )
    }

    #[test]
    fn a_pending_mode_is_handed_over_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = crate::reload::RecordingExecutor::default();

        assert!(redraw_desktop(&recorder, dir.path()).mode_error.is_none());
        assert!(recorder.calls().is_empty());

        change_mode(dir.path(), Mode::Tile, None).expect("recorded");
        recorder.will_output(&["ok\n"]);
        assert!(redraw_desktop(&recorder, dir.path()).mode_error.is_none());
        assert!(redraw_desktop(&recorder, dir.path()).mode_error.is_none());
        assert_eq!(
            recorder.calls(),
            ["noctalia msg config-set wallpaper.fill_mode \"repeat\""]
        );
    }

    #[test]
    fn an_unconfirmed_delivery_stays_pending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = crate::reload::RecordingExecutor::default();
        let to = Redraw {
            desktop: Desktop::Hyprland,
            exec: &recorder,
            painter: None,
        };
        let redrawn = change_mode(dir.path(), Mode::Stretch, Some(to)).expect("recorded");
        assert!(redrawn.mode_error.is_some(), "no ok reply");
        assert!(dir.path().join(MODE_PENDING_FILE).exists());

        recorder.will_output(&["ok\n"]);
        assert!(redraw_desktop(&recorder, dir.path()).mode_error.is_none());
        assert!(!dir.path().join(MODE_PENDING_FILE).exists());
    }

    #[test]
    fn a_change_stopped_before_the_mode_file_keeps_the_mode_asked_for() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A directory in the mode file's place makes writing it fail,
        // which stands for riso stopping right after the pending mark.
        std::fs::create_dir_all(dir.path().join(MODE_FILE)).expect("mkdir");
        change_mode(dir.path(), Mode::Fit, None).expect_err("mode file not written");
        assert_eq!(recorded(dir.path()).expect("mode"), (Mode::Fit, true));

        std::fs::remove_dir(dir.path().join(MODE_FILE)).expect("rmdir");
        let recorder = crate::reload::RecordingExecutor::default();
        recorder.will_output(&["ok\n"]);
        assert!(redraw_desktop(&recorder, dir.path()).mode_error.is_none());
        assert_eq!(
            recorder.calls(),
            ["noctalia msg config-set wallpaper.fill_mode \"fit\""]
        );
        assert_eq!(recorded(dir.path()).expect("mode"), (Mode::Fit, false));
    }

    #[test]
    fn a_blank_pending_mark_leaves_the_mode_to_the_mode_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("current")).expect("mkdir");
        std::fs::write(dir.path().join(MODE_FILE), "center\n").expect("write");
        std::fs::write(dir.path().join(MODE_PENDING_FILE), "").expect("write");
        assert_eq!(recorded(dir.path()).expect("mode"), (Mode::Center, true));
    }

    /// A painter that runs riso itself to record a mode on the same state.
    struct Nested<'a> {
        state: &'a Path,
    }

    impl Executor for Nested<'_> {
        fn run(&self, _: &str, _: &[String]) -> Result<(), ReloadError> {
            let state = self.state.to_path_buf();
            let nested = std::thread::spawn(move || change_mode(&state, Mode::Fit, None));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !nested.is_finished() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the nested riso waits on a lock its parent holds"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            nested.join().expect("thread").expect("nested recorded");
            Ok(())
        }
        fn capture(&self, _: &str, _: &[String]) -> Result<String, ReloadError> {
            Ok("ok\n".to_owned())
        }
    }

    #[test]
    fn a_painter_may_run_riso_on_the_same_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exec = Nested { state: dir.path() };
        let painter = Painter {
            command: "riso backgrounds mode fit --no-reload".to_owned(),
            videos: false,
        };
        let to = Redraw {
            desktop: Desktop::Hyprland,
            exec: &exec,
            painter: Some((&painter, Path::new("/b/1.png"))),
        };
        let redrawn = redraw(dir.path(), &to);
        assert!(redrawn.mode_error.is_none() && redrawn.painter_error.is_none());
        let redrawn = change_mode(dir.path(), Mode::Tile, Some(to)).expect("recorded");
        assert!(redrawn.mode_error.is_none() && redrawn.painter_error.is_none());
        assert_eq!(recorded(dir.path()).expect("mode"), (Mode::Fit, true));
    }

    /// Records a newer mode from another riso while the first redraw is
    /// still waiting for the desktop's reply.
    struct Interleaving<'a> {
        state: &'a Path,
        calls: std::cell::RefCell<Vec<String>>,
        newer: std::cell::RefCell<Option<std::thread::JoinHandle<Result<Redrawn, IoError>>>>,
    }

    impl Executor for Interleaving<'_> {
        fn run(&self, _: &str, args: &[String]) -> Result<(), ReloadError> {
            self.calls.borrow_mut().push(args.join(" "));
            Ok(())
        }
        fn capture(&self, _: &str, args: &[String]) -> Result<String, ReloadError> {
            self.calls.borrow_mut().push(args.join(" "));
            let mut newer = self.newer.borrow_mut();
            if newer.is_none() {
                let state = self.state.to_path_buf();
                let handle = std::thread::spawn(move || change_mode(&state, Mode::Fit, None));
                std::thread::sleep(std::time::Duration::from_millis(100));
                assert!(!handle.is_finished(), "the newer mode waits for the lock");
                *newer = Some(handle);
            }
            Ok("ok\n".to_owned())
        }
    }

    #[test]
    fn a_mode_recorded_during_a_redraw_waits_for_the_next_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        change_mode(dir.path(), Mode::Tile, None).expect("recorded");
        let exec = Interleaving {
            state: dir.path(),
            calls: Default::default(),
            newer: Default::default(),
        };
        let painter = Painter {
            command: "painter".to_owned(),
            videos: false,
        };
        let to = Redraw {
            desktop: Desktop::Hyprland,
            exec: &exec,
            painter: Some((&painter, Path::new("/b/1.png"))),
        };
        assert!(redraw(dir.path(), &to).mode_error.is_none());
        let newer = exec
            .newer
            .borrow_mut()
            .take()
            .expect("newer change started");
        newer.join().expect("thread").expect("newer recorded");

        assert_eq!(mode(dir.path()).expect("mode"), Mode::Fit);
        assert!(
            dir.path().join(MODE_PENDING_FILE).exists(),
            "fit still pending"
        );
        assert!(redraw(dir.path(), &to).mode_error.is_none());
        assert_eq!(
            *exec.calls.borrow(),
            [
                "msg config-set wallpaper.fill_mode \"repeat\"",
                "-c painter riso /b/1.png tile",
                "msg config-set wallpaper.fill_mode \"fit\"",
                "-c painter riso /b/1.png fit",
            ],
            "the desktop and the painter of one redraw share its mode"
        );
        assert!(!dir.path().join(MODE_PENDING_FILE).exists());
    }

    #[test]
    fn finds_the_loop_named_after_an_image_beside_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let image = dir.path().join("1-road.png");
        touch(&image);
        touch(&dir.path().join("loops/1-road.mp4"));
        touch(&dir.path().join("loops/1-road.txt"));
        touch(&dir.path().join("loops/1-road-night.mp4"));
        touch(&dir.path().join("intros/1-road.mp4"));

        assert_eq!(loop_for(&image), Some(dir.path().join("loops/1-road.mp4")));
        assert_eq!(loop_for(&dir.path().join("loops/1-road.mp4")), None);

        let lone = dir.path().join("2-lone.png");
        touch(&lone);
        assert_eq!(loop_for(&lone), None);
    }

    #[test]
    fn hands_the_loop_only_to_a_command_that_plays_videos() {
        let dir = tempfile::tempdir().expect("tempdir");
        let image = dir.path().join("1-road.png");
        touch(&image);
        let video = dir.path().join("loops/1-road.webm");
        touch(&video);

        for (videos, expected) in [(true, &video), (false, &image)] {
            let recorder = crate::reload::RecordingExecutor::default();
            painter("player \"$1\"", videos)
                .expect("painter")
                .paint(&recorder, &image, Mode::Fill)
                .expect("paint");
            assert_eq!(
                recorder.calls(),
                [format!(
                    "sh -c player \"$1\" riso {} fill",
                    expected.display()
                )]
            );
        }
    }

    #[test]
    fn offers_videos_only_where_they_can_be_played() {
        let dir = tempfile::tempdir().expect("tempdir");
        touch(&dir.path().join("a.png"));
        for name in ["b.mp4", "c.M4V", "d.mov", "e.webm", "f.mkv", "g.avi"] {
            touch(&dir.path().join(name));
        }
        let dirs = [dir.path().to_path_buf()];

        assert_eq!(candidates(&dirs, Media::Images).len(), 1);
        assert_eq!(candidates(&dirs, Media::ImagesAndVideos).len(), 7);
    }

    #[test]
    fn cycles_to_the_following_image() {
        let images: Vec<PathBuf> = ["a.png", "b.png", "c.png"]
            .iter()
            .map(PathBuf::from)
            .collect();

        assert_eq!(
            next(&images, Some(Path::new("a.png"))),
            Some(PathBuf::from("b.png"))
        );
        assert_eq!(
            next(&images, Some(Path::new("c.png"))),
            Some(PathBuf::from("a.png"))
        );
    }

    #[test]
    fn starts_over_when_the_current_image_is_unknown() {
        let images: Vec<PathBuf> = ["a.png", "b.png"].iter().map(PathBuf::from).collect();

        assert_eq!(next(&images, None), Some(PathBuf::from("a.png")));
        assert_eq!(
            next(&images, Some(Path::new("gone.png"))),
            Some(PathBuf::from("a.png"))
        );
    }

    #[test]
    fn offers_nothing_when_the_theme_ships_no_image() {
        assert_eq!(next(&[], None), None);
    }

    #[test]
    fn replaces_an_existing_link_without_a_gap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = dir.path().join("first.png");
        let second = dir.path().join("second.png");
        touch(&first);
        touch(&second);
        let pointer = dir.path().join("state/background");

        link(&pointer, &first).expect("first link");
        assert_eq!(current(&pointer).as_deref(), Some(first.as_path()));

        link(&pointer, &second).expect("second link");
        assert_eq!(current(&pointer).as_deref(), Some(second.as_path()));

        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("state"))
            .expect("readdir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("riso-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "no temporary link may survive");
    }

    #[test]
    fn reports_no_current_image_when_the_link_is_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(current(&dir.path().join("background")), None);
    }
}
