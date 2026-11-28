//! Choosing the desktop background that belongs to a theme.
//!
//! A theme ships a directory of images and the user may add more. Selection
//! cycles: applying the same theme twice moves to the next image, which is how
//! one theme offers several looks without becoming several themes.

use std::path::{Path, PathBuf};

use crate::config::Config;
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
    /// and the image has one.
    ///
    /// The path is passed as `$1`, never spliced into the command text, so
    /// no file name can change what the shell runs. A non-zero exit is an
    /// error that names the option, not the shell running it.
    pub fn paint(&self, exec: &dyn Executor, image: &Path) -> Result<(), ReloadError> {
        let looped = self.videos.then(|| loop_for(image)).flatten();
        let file = looped.as_deref().unwrap_or(image);
        exec.run_checked(
            "sh",
            &[
                "-c".to_owned(),
                self.command.clone(),
                "riso".to_owned(),
                file.to_string_lossy().into_owned(),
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
    fn runs_the_command_through_sh_with_the_file_last() {
        let recorder = crate::reload::RecordingExecutor::default();
        painter("player \"$1\"", true)
            .expect("painter")
            .paint(&recorder, Path::new("/b/a; rm -rf ~.mp4"))
            .expect("paint");
        assert_eq!(
            recorder.calls(),
            ["sh -c player \"$1\" riso /b/a; rm -rf ~.mp4"]
        );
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
                .paint(&recorder, &image)
                .expect("paint");
            assert_eq!(
                recorder.calls(),
                [format!("sh -c player \"$1\" riso {}", expected.display())]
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
