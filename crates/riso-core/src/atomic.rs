//! Atomic file replacement.
//!
//! Consumers watch these files and reload on change, so a half-written file is
//! a visible glitch. Writing beside the target and renaming makes the swap a
//! single filesystem operation.

use std::path::{Path, PathBuf};

use crate::error::IoError;

pub fn write_atomic(target: &Path, contents: &str) -> Result<(), IoError> {
    write_atomic_bytes(target, contents.as_bytes())
}

pub fn write_atomic_bytes(target: &Path, contents: &[u8]) -> Result<(), IoError> {
    let temporary = temporary_beside(target, contents)?;

    // Same directory, so the rename cannot cross a filesystem boundary.
    match std::fs::rename(&temporary, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(IoError::Write(target.into(), error))
        }
    }
}

/// Publish `contents` at `target` only if nothing is there yet: a file that
/// appeared after the caller looked is never replaced.
pub fn create_new(target: &Path, contents: &str) -> Result<(), IoError> {
    let temporary = temporary_beside(target, contents.as_bytes())?;
    // link(2) fails with EEXIST instead of replacing, unlike rename(2).
    let linked = std::fs::hard_link(&temporary, target);
    let _ = std::fs::remove_file(&temporary);
    linked.map_err(|e| IoError::Write(target.into(), e))
}

/// Replace the file that was read, as `read` and `found` describe it, with
/// `contents`. The swap fails when `target` is gone, and is undone when what
/// it took out is not that file with those bytes, so an edit never recreates
/// a removed file or drops one saved in the meantime, in place or not.
pub fn replace_existing(
    target: &Path,
    contents: &str,
    read: &std::fs::Metadata,
    found: &[u8],
) -> Result<(), IoError> {
    let temporary = temporary_beside(target, contents.as_bytes())?;
    let fail = |error: std::io::Error| {
        let _ = std::fs::remove_file(&temporary);
        Err(IoError::Write(target.into(), error))
    };
    let ours = match std::fs::symlink_metadata(&temporary) {
        Ok(meta) => meta,
        Err(error) => return fail(error),
    };
    if let Err(error) = exchange(&temporary, target) {
        return fail(error);
    }
    // The temporary name now holds what was at `target`.
    if is_file_with(&temporary, read, found) {
        let _ = std::fs::remove_file(&temporary);
        return Ok(());
    }
    Err(IoError::Write(
        target.into(),
        undo_exchange(target, &temporary, &ours, contents.as_bytes()),
    ))
}

/// Swap back what an exchange took out of `target`, now at `temporary`, but
/// only while `target` still holds riso's file (`ours`, holding `written`): a
/// version saved there after the exchange stays at the path.
fn undo_exchange(
    target: &Path,
    temporary: &Path,
    ours: &std::fs::Metadata,
    written: &[u8],
) -> std::io::Error {
    if is_file_with(target, ours, written)
        && exchange(temporary, target).is_ok()
        && is_file_with(temporary, ours, written)
    {
        let _ = std::fs::remove_file(temporary);
        return std::io::Error::other("changed since it was read; nothing written");
    }
    // Which version sits where can no longer be confirmed: keep both.
    std::io::Error::other(format!(
        "changed while being written; the other version is kept at {}",
        temporary.display()
    ))
}

/// Whether `path` is the very file `meta` describes, holding exactly `bytes`.
fn is_file_with(path: &Path, meta: &std::fs::Metadata, bytes: &[u8]) -> bool {
    use std::os::unix::fs::MetadataExt;

    let same = matches!(
        std::fs::symlink_metadata(path),
        Ok(m) if m.dev() == meta.dev() && m.ino() == meta.ino()
    );
    same && std::fs::read(path).is_ok_and(|now| now == bytes)
}

/// Atomically swap two paths; fails when either is missing.
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;

    let a = std::ffi::CString::new(a.as_os_str().as_bytes())?;
    let b = std::ffi::CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both pointers come from live CStrings that outlast the call,
    // and renameat2 only reads them.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn temporary_beside(target: &Path, contents: &[u8]) -> Result<PathBuf, IoError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| IoError::NoParent(target.into()))?;
    std::fs::create_dir_all(parent).map_err(|e| IoError::Write(parent.into(), e))?;
    write_temporary(target, contents)
}

/// Write `contents` to a new sibling of `target` and return its path.
///
/// The file is created exclusively, so neither a concurrent write nor a link
/// planted at the name can be written through. A file being replaced lends
/// its permissions before any content lands, so a private file never turns
/// readable for a moment, or for good.
fn write_temporary(target: &Path, contents: &[u8]) -> Result<PathBuf, IoError> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let replaced = std::fs::metadata(target).ok().map(|m| m.permissions());
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "riso".to_owned());
    let mut attempt = 0u32;
    let (path, mut file) = loop {
        // Keeping the full name keeps `gtk.css` and `gtk.ini` apart; the pid
        // and the attempt keep concurrent writers apart.
        let path =
            target.with_file_name(format!(".{name}.{}.{attempt}.riso-tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        if replaced.is_some() {
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => {
                attempt += 1;
            }
            Err(e) => return Err(IoError::Write(path, e)),
        }
    };
    let written = (|| {
        if let Some(permissions) = &replaced {
            file.set_permissions(std::fs::Permissions::from_mode(permissions.mode() & 0o7777))?;
        }
        file.write_all(contents)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(IoError::Write(path, e));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_new_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("out.css");
        write_atomic(&target, "ciao").expect("write");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "ciao");
    }

    #[test]
    fn replaces_an_existing_file_leaving_nothing_behind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("out.css");
        std::fs::write(&target, "old").expect("seed");
        write_atomic(&target, "new").expect("write");

        assert_eq!(std::fs::read_to_string(&target).expect("read"), "new");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("readdir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name() != std::ffi::OsStr::new("out.css"))
            .collect();
        assert!(leftovers.is_empty(), "no temporary file may survive");
    }

    #[test]
    fn keeps_the_permissions_of_the_file_it_replaces() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("private.conf");
        std::fs::write(&target, "old").expect("seed");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).expect("chmod");

        write_atomic(&target, "new").expect("write");

        let mode = std::fs::metadata(&target)
            .expect("stat")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn never_writes_through_a_link_planted_at_a_temporary_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, "untouched").expect("seed");
        let target = dir.path().join("out.css");
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(".out.css.riso-tmp"))
            .expect("symlink");

        write_atomic(&target, "new").expect("write");

        assert_eq!(std::fs::read_to_string(&target).expect("read"), "new");
        assert_eq!(
            std::fs::read_to_string(&elsewhere).expect("read"),
            "untouched"
        );
    }

    #[test]
    fn creates_missing_parent_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("a/b/out.css");
        write_atomic(&target, "x").expect("write");
        assert!(target.exists());
    }

    #[test]
    fn keeps_siblings_that_differ_only_by_extension_apart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let css = dir.path().join("gtk.css");
        let ini = dir.path().join("gtk.ini");
        write_atomic(&css, "css").expect("write css");
        write_atomic(&ini, "ini").expect("write ini");
        assert_eq!(std::fs::read_to_string(&css).expect("read"), "css");
        assert_eq!(std::fs::read_to_string(&ini).expect("read"), "ini");
    }

    fn only_the_target_is_left(dir: &Path) {
        let names: Vec<_> = std::fs::read_dir(dir)
            .expect("readdir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn create_new_never_replaces_a_file_that_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("kitty.conf");
        std::fs::write(&target, "mine").expect("seed");

        let error = create_new(&target, "riso").expect_err("exists");
        assert!(error.to_string().contains("exists"), "{error}");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "mine");
        only_the_target_is_left(dir.path());

        let fresh = dir.path().join("sub/new.conf");
        create_new(&fresh, "riso").expect("create");
        assert_eq!(std::fs::read_to_string(&fresh).expect("read"), "riso");
    }

    #[test]
    fn replace_existing_swaps_in_the_new_contents() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        std::fs::write(&target, "old").expect("seed");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let read = std::fs::metadata(&target).expect("stat");

        replace_existing(&target, "new", &read, b"old").expect("replace");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "new");
        let mode = std::fs::metadata(&target)
            .expect("stat")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        only_the_target_is_left(dir.path());
    }

    #[test]
    fn replace_existing_never_recreates_a_removed_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        std::fs::write(&target, "old").expect("seed");
        let read = std::fs::metadata(&target).expect("stat");
        std::fs::remove_file(&target).expect("rm");

        replace_existing(&target, "new", &read, b"old").expect_err("gone");
        let left: Vec<_> = std::fs::read_dir(dir.path()).expect("readdir").collect();
        assert!(left.is_empty(), "nothing may appear");
    }

    #[test]
    fn replace_existing_keeps_a_file_saved_after_the_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        std::fs::write(&target, "old").expect("seed");
        let read = std::fs::metadata(&target).expect("stat");
        // An editor saving by rename puts a new file at the path.
        write_atomic(&target, "saved meanwhile").expect("save");

        let error = replace_existing(&target, "new", &read, b"old").expect_err("changed");
        assert!(error.to_string().contains("changed since"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&target).expect("read"),
            "saved meanwhile"
        );
        only_the_target_is_left(dir.path());
    }

    #[test]
    fn undoing_an_exchange_keeps_a_version_saved_after_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        let temporary = dir.path().join(".hyprland.lua.riso-tmp");
        // After the exchange: riso's file at the path, the user's at the
        // temporary name. Then an editor saves a third version by rename.
        std::fs::write(&target, "riso").expect("ours");
        let ours = std::fs::metadata(&target).expect("stat");
        std::fs::write(&temporary, "v2").expect("theirs");
        write_atomic(&target, "v3").expect("save");

        let error = undo_exchange(&target, &temporary, &ours, b"riso");
        assert!(error.to_string().contains("kept at"), "{error}");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "v3");
        assert_eq!(std::fs::read_to_string(&temporary).expect("read"), "v2");
    }

    #[test]
    fn undoing_an_exchange_puts_the_read_file_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        let temporary = dir.path().join(".hyprland.lua.riso-tmp");
        std::fs::write(&target, "riso").expect("ours");
        let ours = std::fs::metadata(&target).expect("stat");
        std::fs::write(&temporary, "v2").expect("theirs");

        let error = undo_exchange(&target, &temporary, &ours, b"riso");
        assert!(error.to_string().contains("changed since"), "{error}");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "v2");
        only_the_target_is_left(dir.path());
    }

    #[test]
    fn replace_existing_keeps_a_save_made_in_place_after_the_read() {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("hyprland.lua");
        std::fs::write(&target, "-- v1\n").expect("seed");
        let read = std::fs::metadata(&target).expect("stat");
        // Same inode, new bytes: an editor writing the file in place.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&target)
            .expect("open");
        file.write_all(b"-- v2 user save\n").expect("save");
        drop(file);

        let error = replace_existing(&target, "-- v1\nriso\n", &read, b"-- v1\n")
            .expect_err("changed in place");
        assert!(error.to_string().contains("changed since"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&target).expect("read"),
            "-- v2 user save\n"
        );
        only_the_target_is_left(dir.path());
    }
}
