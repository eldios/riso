//! The catalog index URL: a default every command that reads the catalog
//! lets the command line replace.

use crate::common::{err, out, Sandbox};

const COMMANDS: &[&[&str]] = &[
    &["theme", "install"],
    &["theme", "update"],
    &["config", "check"],
    &["carousel-data", "catalog"],
];

#[test]
fn every_command_that_reads_the_catalog_takes_the_same_option() {
    let sb = Sandbox::new();
    let mut helps = Vec::new();
    for command in COMMANDS {
        let run = sb.riso(&[command, &["--help"][..]].concat());
        assert!(run.status.success(), "stderr: {}", err(&run));
        let help = out(&run);
        // Column padding follows each command's longest flag; the words
        // are what must match.
        let line = help
            .lines()
            .find(|l| l.contains("--catalog <URL>"))
            .unwrap_or_else(|| panic!("{command:?} has no --catalog: {help}"))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        helps.push(line);
    }
    assert!(
        helps.windows(2).all(|pair| pair[0] == pair[1]),
        "the help differs: {helps:#?}"
    );
}

#[test]
fn the_pickers_read_the_catalog_the_option_names() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[{"name":"mirrored","repo":"https://example.invalid/m.git"}]}"#,
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("mirrored"), "stdout: {}", out(&run));
}

#[test]
fn config_check_probes_the_catalog_the_option_names() {
    let sb = Sandbox::new();
    let url = "file:///nonexistent/riso-index.json";

    let run = sb.riso(&["config", "check", "catalog", "--catalog", url, "-o", "json"]);

    assert!(out(&run).contains(url), "stdout: {}", out(&run));
    assert!(
        !out(&run).contains("catalog.riso.re"),
        "stdout: {}",
        out(&run)
    );
}
