//! The theme format, checked against fixed vectors.
//!
//! The vectors under `tests/vectors` are riso's own themes and templates, with
//! the palette and output Omarchy's pipeline produces for them. They pin the
//! format down offline; `just conformance` compares against upstream itself.

use std::path::{Path, PathBuf};

use riso_core::palette::Palette;
use riso_core::template;

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn resolved(theme: &str) -> Palette {
    let source = read(&vectors().join("themes").join(format!("{theme}.toml")));
    let (palette, _) = Palette::parse(&source);
    let (palette, _) = palette.resolve(false);
    palette
}

fn stems(dir: &str, extension: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(vectors().join(dir))
        .unwrap_or_else(|e| panic!("read {dir}: {e}"))
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .strip_suffix(extension)
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

fn themes() -> Vec<String> {
    let names = stems("themes", ".toml");
    assert!(names.len() >= 3, "expected every theme vector: {names:?}");
    names
}

fn template(name: &str) -> String {
    read(&vectors().join("templates").join(format!("{name}.tpl")))
}

/// Every key the vector lists must resolve to the same value.
///
/// Containment rather than equality: riso adds typography keys that upstream
/// keeps outside the theme, so its palette is a superset.
#[test]
fn resolves_every_palette_vector() {
    for theme in themes() {
        let expected = read(&vectors().join("palette").join(format!("{theme}.tsv")));
        let palette = resolved(&theme);

        for line in expected.lines() {
            let (key, value) = line.split_once('\t').expect("key<TAB>value");
            assert_eq!(
                palette.get(key).as_deref(),
                Some(value),
                "{theme}: key '{key}'"
            );
        }
    }
}

#[test]
fn renders_every_template_vector() {
    for theme in themes() {
        let palette = resolved(&theme);
        for name in stems("templates", ".tpl") {
            let expected = read(&vectors().join("rendered").join(&theme).join(&name));
            let actual = template::render(&template(&name), &palette);

            assert_eq!(actual, expected, "render mismatch for {name} on {theme}");
        }
    }
}

/// A leftover `{{ ... }}` in a generated file is a hole the desktop would show.
#[test]
fn leaves_no_placeholder_behind_in_the_dialect_vector() {
    for theme in themes() {
        let rendered = template::render(&template("dialect.conf"), &resolved(&theme));
        assert!(
            !rendered.contains("{{"),
            "unresolved placeholder for {theme}:\n{rendered}"
        );
    }
}

/// A theme without an accent takes it from color4, itself filled from blue.
#[test]
fn an_undeclared_accent_comes_from_color4() {
    assert_eq!(
        resolved("terminal").get("accent").as_deref(),
        Some("#61afef")
    );
    assert_eq!(resolved("paper").get("accent").as_deref(), Some("#3d6a9e"));
    assert_eq!(resolved("harbor").get("accent").as_deref(), Some("#e0a458"));
}

/// The keys riso adds on top, which upstream has no equivalent for.
#[test]
fn adds_typography_keys_upstream_leaves_out() {
    let palette = resolved("harbor");

    for key in ["font_mono", "font_ui", "font_size"] {
        assert!(
            palette.non_empty(key).is_some(),
            "'{key}' should resolve to a usable default"
        );
    }
}
