//! Turning a theme directory into the files the desktop reads.
//!
//! The precedence rule is the whole point: a file already present in the output
//! is never overwritten by a template. That is what lets a theme hand-write one
//! file and let every other one be generated.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::atomic::write_atomic;
use crate::error::IoError;
use crate::palette::{Palette, Warning};
use crate::template;

const PALETTE_FILE: &str = "colors.toml";
const LIGHT_MODE_MARKER: &str = "light.mode";
const TEMPLATE_EXTENSION: &str = "tpl";

/// What happened to one output file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Rendered {
        template: PathBuf,
        target: PathBuf,
    },
    /// The target already existed, so the template did not run.
    Kept {
        target: PathBuf,
        template: PathBuf,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub outcomes: Vec<Outcome>,
    pub warnings: Vec<Warning>,
    /// Section override files that were folded into `shell.toml`.
    pub section_overrides: Vec<PathBuf>,
}

impl Report {
    pub fn rendered(&self) -> impl Iterator<Item = &Outcome> {
        self.outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::Rendered { .. }))
    }

    pub fn kept(&self) -> impl Iterator<Item = &Outcome> {
        self.outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::Kept { .. }))
    }
}

/// Read and resolve `colors.toml` from a theme directory.
pub fn load_palette(theme_dir: &Path) -> Result<(Palette, Vec<Warning>), IoError> {
    let path = theme_dir.join(PALETTE_FILE);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        // A theme can carry its palette as a terminal config alone; the
        // derivation mirrors Omarchy's, so both pipelines see one palette.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let fallback = theme_dir.join("alacritty.toml");
            std::fs::read_to_string(&fallback)
                .ok()
                .and_then(|text| crate::alacritty::derive_palette(&text))
                .ok_or(IoError::Read(path.clone(), e))?
        }
        Err(e) => return Err(IoError::Read(path.clone(), e)),
    };

    let (palette, mut warnings) = Palette::parse(&raw);
    let (palette, resolution_warnings) =
        palette.resolve(theme_dir.join(LIGHT_MODE_MARKER).exists());
    warnings.extend(resolution_warnings);

    Ok((palette, warnings))
}

/// How a render should behave.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Searched in order; the first to claim an output name wins.
    pub template_dirs: Vec<PathBuf>,
    /// Restrict rendering to these output names. Empty renders everything.
    pub only: Vec<String>,
    /// Report what would be written without writing it.
    pub dry_run: bool,
    /// Fall back to the templates compiled into the binary.
    pub builtin: bool,
    /// The theme's own directory, when the output may hold files from an
    /// earlier render: only a file the theme carries outranks a template.
    /// Without it, every file already in the output is the theme's.
    pub theme_dir: Option<PathBuf>,
}

impl Options {
    /// Everything riso knows how to render, written to disk.
    pub fn all(template_dirs: Vec<PathBuf>) -> Self {
        Self {
            template_dirs,
            builtin: true,
            ..Default::default()
        }
    }
}

/// Render templates into `out_dir`.
///
/// Precedence runs from strongest to weakest: a file already in `out_dir`,
/// then each template directory in turn, then the built-ins. A desktop that
/// ships its own templates therefore keeps its own look, and the built-ins
/// only fill what nothing else claimed.
pub fn render_theme(
    palette: &Palette,
    out_dir: &Path,
    options: &Options,
) -> Result<Report, IoError> {
    let mut report = Report::default();
    let mut claimed: BTreeMap<String, ()> = BTreeMap::new();

    for dir in &options.template_dirs {
        for path in templates_in(dir)? {
            let Some(name) = output_name(&path) else {
                continue;
            };
            if skip(&name, options, &claimed) {
                continue;
            }
            claimed.insert(name.clone(), ());

            let target = out_dir.join(&name);
            if is_own(&target, &name, options) {
                report.outcomes.push(Outcome::Kept {
                    target,
                    template: path,
                });
                continue;
            }

            let source =
                std::fs::read_to_string(&path).map_err(|e| IoError::Read(path.clone(), e))?;
            write_rendered(&mut report, palette, &source, path, target, options)?;
        }
    }

    if options.builtin {
        for template in crate::builtin::TEMPLATES {
            let name = template.name.to_owned();
            if skip(&name, options, &claimed) {
                continue;
            }
            claimed.insert(name.clone(), ());

            let target = out_dir.join(&name);
            if is_own(&target, &name, options) {
                report.outcomes.push(Outcome::Kept {
                    target,
                    template: PathBuf::from(format!("<built-in>/{name}")),
                });
                continue;
            }

            write_rendered(
                &mut report,
                palette,
                template.source,
                PathBuf::from(format!("<built-in>/{name}")),
                target,
                options,
            )?;
        }
    }

    // Section overrides run last: they edit the shell.toml the loop just wrote.
    if !options.dry_run {
        report.section_overrides = crate::section::apply_overrides(out_dir)?;
    }

    Ok(report)
}

/// Whether the theme carries `name` itself, which no template overrides.
fn is_own(target: &Path, name: &str, options: &Options) -> bool {
    match &options.theme_dir {
        Some(theme) => theme.join(name).exists(),
        None => target.exists(),
    }
}

fn skip(name: &String, options: &Options, claimed: &BTreeMap<String, ()>) -> bool {
    (!options.only.is_empty() && !options.only.contains(name)) || claimed.contains_key(name)
}

fn write_rendered(
    report: &mut Report,
    palette: &Palette,
    source: &str,
    template: PathBuf,
    target: PathBuf,
    options: &Options,
) -> Result<(), IoError> {
    let rendered = template::render(source, palette);
    if !options.dry_run {
        write_atomic(&target, &rendered)?;
    }
    report.outcomes.push(Outcome::Rendered { template, target });
    Ok(())
}

/// Templates in a directory, sorted so a run is reproducible.
///
/// A missing directory is empty rather than an error: the user template
/// directory is optional by design.
fn templates_in(dir: &Path) -> Result<Vec<PathBuf>, IoError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(IoError::Read(dir.into(), e)),
    };

    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == TEMPLATE_EXTENSION)
        })
        .collect();
    paths.sort();
    Ok(paths)
}

/// `foo.conf.tpl` produces `foo.conf`.
fn output_name(template: &Path) -> Option<String> {
    Some(template.file_stem()?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        let (palette, _) = Palette::parse("background = \"#1a1b26\"\n");
        let (palette, _) = palette.resolve(false);
        palette
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    #[test]
    fn with_the_theme_named_only_its_own_files_outrank_a_template() {
        let dir = tempfile::tempdir().expect("tempdir");
        let templates = dir.path().join("templates");
        let theme = dir.path().join("theme");
        let out = dir.path().join("out");
        write(&templates.join("app.conf.tpl"), "bg={{ background }}");
        write(&templates.join("own.conf.tpl"), "bg={{ background }}");
        write(&theme.join("own.conf"), "mine");
        // What an earlier render left behind.
        write(&out.join("app.conf"), "bg=#stale");
        let options = Options {
            template_dirs: vec![templates],
            theme_dir: Some(theme),
            dry_run: true,
            ..Default::default()
        };

        let report = render_theme(&palette(), &out, &options).expect("render");

        let rendered: Vec<_> = report.rendered().cloned().collect();
        let kept: Vec<_> = report.kept().cloned().collect();
        assert!(
            matches!(&rendered[..], [Outcome::Rendered { target, .. }] if target.ends_with("app.conf")),
            "{rendered:?}"
        );
        assert!(
            matches!(&kept[..], [Outcome::Kept { target, .. }] if target.ends_with("own.conf")),
            "{kept:?}"
        );
    }

    #[test]
    fn renders_a_template_into_the_output_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let templates = dir.path().join("templates");
        let out = dir.path().join("out");
        write(&templates.join("app.conf.tpl"), "bg={{ background }}");

        let report = render_theme(
            &palette(),
            &out,
            &Options {
                template_dirs: vec![templates],
                ..Default::default()
            },
        )
        .expect("render");

        assert_eq!(
            std::fs::read_to_string(out.join("app.conf")).expect("read"),
            "bg=#1a1b26"
        );
        assert_eq!(report.rendered().count(), 1);
    }

    #[test]
    fn never_overwrites_a_file_the_theme_already_provided() {
        let dir = tempfile::tempdir().expect("tempdir");
        let templates = dir.path().join("templates");
        let out = dir.path().join("out");
        write(&templates.join("app.conf.tpl"), "generated");
        write(&out.join("app.conf"), "hand written");

        let report = render_theme(
            &palette(),
            &out,
            &Options {
                template_dirs: vec![templates],
                ..Default::default()
            },
        )
        .expect("render");

        assert_eq!(
            std::fs::read_to_string(out.join("app.conf")).expect("read"),
            "hand written"
        );
        assert_eq!(report.kept().count(), 1);
        assert_eq!(report.rendered().count(), 0);
    }

    #[test]
    fn an_earlier_directory_claims_the_output_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let user = dir.path().join("user");
        let builtin = dir.path().join("builtin");
        let out = dir.path().join("out");
        write(&user.join("app.conf.tpl"), "from user");
        write(&builtin.join("app.conf.tpl"), "from builtin");

        render_theme(
            &palette(),
            &out,
            &Options {
                template_dirs: vec![user, builtin],
                ..Default::default()
            },
        )
        .expect("render");

        assert_eq!(
            std::fs::read_to_string(out.join("app.conf")).expect("read"),
            "from user"
        );
    }

    #[test]
    fn dry_run_reports_without_writing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let templates = dir.path().join("templates");
        let out = dir.path().join("out");
        write(&templates.join("app.conf.tpl"), "bg={{ background }}");

        let report = render_theme(
            &palette(),
            &out,
            &Options {
                template_dirs: vec![templates],
                dry_run: true,
                ..Default::default()
            },
        )
        .expect("render");

        assert_eq!(report.rendered().count(), 1);
        assert!(!out.join("app.conf").exists());
    }

    #[test]
    fn a_missing_template_directory_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = render_theme(
            &palette(),
            &dir.path().join("out"),
            &Options {
                template_dirs: vec![dir.path().join("absent")],
                ..Default::default()
            },
        )
        .expect("render");
        assert_eq!(report.outcomes.len(), 0);
    }

    #[test]
    fn loads_a_palette_and_honours_the_light_mode_marker() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            &dir.path().join("colors.toml"),
            "background = \"#000000\"\n",
        );
        let (palette, _) = load_palette(dir.path()).expect("load");
        assert_eq!(palette.get("mode").as_deref(), Some("dark"));

        write(&dir.path().join("light.mode"), "");
        let (palette, _) = load_palette(dir.path()).expect("load");
        assert_eq!(palette.get("mode").as_deref(), Some("light"));
    }
}
