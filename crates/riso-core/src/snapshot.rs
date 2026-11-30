//! Knowing what riso touched, so it can put everything back.
//!
//! Before writing over a file that was already there, its contents are copied
//! aside and recorded. `restore` puts the copy back byte for byte, and a file
//! riso created is removed rather than emptied.
//!
//! This is what makes uninstalling possible, and uninstalling cleanly is what
//! makes trying the tool reasonable in the first place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic;
use crate::error::IoError;

const REGISTRY_FILE: &str = "ownership.json";
const BACKUP_DIR: &str = "originals";

/// What was at a path before riso first wrote to it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// Copy of the original contents, or `None` when nothing was there.
    pub backup: Option<PathBuf>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Registry {
    entries: BTreeMap<PathBuf, Entry>,
}

/// The record of everything riso owns.
#[derive(Debug)]
pub struct Store {
    root: PathBuf,
    registry: Registry,
}

/// What a restore did to one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restored {
    /// The original contents were put back.
    Contents(PathBuf),
    /// Nothing was there before, so the file was removed.
    Removed(PathBuf),
}

impl Store {
    /// Open the record kept under `root`, creating it if this is the first run.
    pub fn open(root: &Path) -> Result<Self, IoError> {
        std::fs::create_dir_all(root).map_err(|e| IoError::Write(root.into(), e))?;

        let path = root.join(REGISTRY_FILE);
        // Only a missing registry is an empty one: one that cannot be read
        // still names backups, and treating it as empty would forget them.
        let registry = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).map_err(|e| {
                IoError::Read(
                    path.clone(),
                    std::io::Error::new(std::io::ErrorKind::InvalidData, e),
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Registry::default(),
            Err(e) => return Err(IoError::Read(path, e)),
        };

        Ok(Self {
            root: root.to_path_buf(),
            registry,
        })
    }

    /// Record what is at `target` before anything writes over it.
    ///
    /// Idempotent, and deliberately so: the first capture is the one that
    /// holds the state from before riso existed. A later one would record
    /// riso's own output as if it were the user's.
    pub fn capture(&mut self, target: &Path) -> Result<(), IoError> {
        if self.registry.entries.contains_key(target) {
            return Ok(());
        }

        let entry = if target.exists() {
            let backup = self.backup_path(target);
            let dir = backup.parent().expect("backup path has a parent");
            std::fs::create_dir_all(dir).map_err(|e| IoError::Write(dir.into(), e))?;
            std::fs::copy(target, &backup).map_err(|e| IoError::Write(backup.clone(), e))?;
            Entry {
                backup: Some(backup),
            }
        } else {
            Entry { backup: None }
        };

        self.registry.entries.insert(target.to_path_buf(), entry);
        self.persist()
    }

    /// Drop the record of `target` and its copy, for a capture whose write
    /// never happened: a record of "nothing was there" would let a restore
    /// remove whatever the user puts there later.
    pub fn forget(&mut self, target: &Path) -> Result<(), IoError> {
        let Some(entry) = self.registry.entries.remove(target) else {
            return Ok(());
        };
        if let Err(error) = self.persist() {
            self.registry.entries.insert(target.to_path_buf(), entry);
            return Err(error);
        }
        if let Some(backup) = &entry.backup {
            let _ = std::fs::remove_file(backup);
        }
        Ok(())
    }

    /// Put `target` back the way it was found.
    pub fn restore(&mut self, target: &Path) -> Result<Option<Restored>, IoError> {
        let Some(entry) = self.registry.entries.get(target).cloned() else {
            return Ok(None);
        };

        // exists() follows symlinks, so a dangling one reads as absent:
        // judge presence by the entry itself, and never write through a
        // link something else planted at the path.
        let present = std::fs::symlink_metadata(target).is_ok();
        let is_symlink = std::fs::symlink_metadata(target)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let outcome = match &entry.backup {
            Some(backup) => {
                if is_symlink {
                    std::fs::remove_file(target).map_err(|e| IoError::Write(target.into(), e))?;
                }
                std::fs::copy(backup, target).map_err(|e| IoError::Write(target.into(), e))?;
                Restored::Contents(target.to_path_buf())
            }
            None => {
                if present {
                    std::fs::remove_file(target).map_err(|e| IoError::Write(target.into(), e))?;
                }
                Restored::Removed(target.to_path_buf())
            }
        };

        // The copy goes only once the registry no longer names it, so a
        // registry that cannot be written leaves a restore that can be rerun.
        self.registry.entries.remove(target);
        if let Err(error) = self.persist() {
            self.registry.entries.insert(target.to_path_buf(), entry);
            return Err(error);
        }
        if let Some(backup) = &entry.backup {
            let _ = std::fs::remove_file(backup);
        }
        Ok(Some(outcome))
    }

    /// Put everything back, deepest path first so directories empty out from
    /// the inside.
    pub fn restore_all(&mut self) -> Result<Vec<Restored>, IoError> {
        let mut targets: Vec<PathBuf> = self.registry.entries.keys().cloned().collect();
        targets.sort_by_key(|path| std::cmp::Reverse(path.components().count()));

        let mut done = Vec::new();
        for target in targets {
            if let Some(outcome) = self.restore(&target)? {
                done.push(outcome);
            }
        }
        Ok(done)
    }

    pub fn owns(&self, target: &Path) -> bool {
        self.registry.entries.contains_key(target)
    }

    pub fn targets(&self) -> impl Iterator<Item = &PathBuf> {
        self.registry.entries.keys()
    }

    pub fn is_empty(&self) -> bool {
        self.registry.entries.is_empty()
    }

    fn persist(&self) -> Result<(), IoError> {
        let path = self.root.join(REGISTRY_FILE);
        // A serialization failure must not write: an empty registry would
        // silently forget every backup this store exists to remember.
        let raw = serde_json::to_string_pretty(&self.registry).map_err(|e| {
            IoError::Write(
                path.clone(),
                std::io::Error::new(std::io::ErrorKind::InvalidData, e),
            )
        })?;
        write_atomic(&path, &raw)
    }

    /// A backup name derived from the full path, so two files with the same
    /// name in different directories cannot overwrite each other's copy.
    /// Flattening is not one to one (`a/b` and `a%b` meet), so a name a
    /// copy already holds gets a numeric suffix.
    fn backup_path(&self, target: &Path) -> PathBuf {
        let flattened: String = target
            .to_string_lossy()
            .chars()
            .map(|c| if c == '/' { '%' } else { c })
            .collect();
        let base = self
            .root
            .join(BACKUP_DIR)
            .join(flattened.trim_start_matches('%'));
        let taken = |path: &Path| {
            path.exists()
                || self
                    .registry
                    .entries
                    .values()
                    .any(|entry| entry.backup.as_deref() == Some(path))
        };
        let mut candidate = base.clone();
        let mut n = 1;
        while taken(&candidate) {
            candidate = PathBuf::from(format!("{}.{n}", base.display()));
            n += 1;
        }
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_removes_a_dangling_symlink_captured_as_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&dir.path().join("ownership")).expect("store");
        let target = dir.path().join("palettes/riso.json");
        store.capture(&target).expect("capture");
        std::fs::create_dir_all(target.parent().unwrap()).expect("mkdir");
        std::os::unix::fs::symlink("/nowhere/noctalia.json", &target).expect("symlink");

        store.restore(&target).expect("restore");
        assert!(std::fs::symlink_metadata(&target).is_err());
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    #[test]
    fn puts_a_preexisting_file_back_byte_for_byte() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("app.conf");
        let original = "# hand written, with comments\nkey = value\n";
        write(&target, original);

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&target).expect("capture");
        std::fs::write(&target, "GENERATED").expect("overwrite");

        let outcome = store.restore(&target).expect("restore");

        assert_eq!(outcome, Some(Restored::Contents(target.clone())));
        assert_eq!(std::fs::read_to_string(&target).expect("read"), original);
    }

    #[test]
    fn removes_a_file_that_was_not_there_before() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("generated.conf");

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&target).expect("capture of an absent file");
        write(&target, "GENERATED");

        let outcome = store.restore(&target).expect("restore");

        assert_eq!(outcome, Some(Restored::Removed(target.clone())));
        assert!(!target.exists());
    }

    #[test]
    fn the_first_capture_is_the_one_that_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("app.conf");
        write(&target, "ORIGINAL");

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&target).expect("first");
        std::fs::write(&target, "FIRST GENERATION").expect("write");
        store.capture(&target).expect("second");

        store.restore(&target).expect("restore");

        assert_eq!(std::fs::read_to_string(&target).expect("read"), "ORIGINAL");
    }

    #[test]
    fn survives_being_reopened() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        let target = dir.path().join("app.conf");
        write(&target, "ORIGINAL");

        let mut store = Store::open(&state).expect("open");
        store.capture(&target).expect("capture");
        drop(store);

        let mut reopened = Store::open(&state).expect("reopen");
        assert!(reopened.owns(&target));
        std::fs::write(&target, "GENERATED").expect("write");
        reopened.restore(&target).expect("restore");

        assert_eq!(std::fs::read_to_string(&target).expect("read"), "ORIGINAL");
    }

    #[test]
    fn files_with_the_same_name_keep_separate_copies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let one = dir.path().join("a/app.conf");
        let two = dir.path().join("b/app.conf");
        write(&one, "ONE");
        write(&two, "TWO");

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&one).expect("capture one");
        store.capture(&two).expect("capture two");
        std::fs::write(&one, "X").expect("write");
        std::fs::write(&two, "Y").expect("write");

        store.restore_all().expect("restore all");

        assert_eq!(std::fs::read_to_string(&one).expect("read"), "ONE");
        assert_eq!(std::fs::read_to_string(&two).expect("read"), "TWO");
    }

    #[test]
    fn paths_that_flatten_alike_keep_separate_copies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("a/b.conf");
        let flat = dir.path().join("a%b.conf");
        write(&nested, "NESTED");
        write(&flat, "FLAT");

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&nested).expect("capture nested");
        store.capture(&flat).expect("capture flat");
        std::fs::write(&nested, "X").expect("write");
        std::fs::write(&flat, "Y").expect("write");

        store.restore_all().expect("restore all");

        assert_eq!(std::fs::read_to_string(&nested).expect("read"), "NESTED");
        assert_eq!(std::fs::read_to_string(&flat).expect("read"), "FLAT");
    }

    #[test]
    fn an_unreadable_registry_is_an_error_not_an_empty_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("state");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join(REGISTRY_FILE), "{ not json").expect("write");

        assert!(Store::open(&root).is_err());
    }

    #[test]
    fn a_backup_outlives_a_registry_that_could_not_be_written() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("app.conf");
        write(&target, "ORIGINAL");
        let root = dir.path().join("state");
        let mut store = Store::open(&root).expect("open");
        store.capture(&target).expect("capture");
        let backup = store.registry.entries[&target]
            .backup
            .clone()
            .expect("backup");

        // The registry sits in the root; the copies live one level down.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let result = store.restore(&target);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        assert!(result.is_err(), "the registry write was expected to fail");
        assert!(
            backup.is_file(),
            "the copy the registry still names is gone"
        );
    }

    #[test]
    fn restore_all_leaves_nothing_owned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let existing = dir.path().join("kept.conf");
        let created = dir.path().join("new.conf");
        write(&existing, "KEEP");

        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&existing).expect("capture");
        store.capture(&created).expect("capture");
        write(&created, "GENERATED");
        std::fs::write(&existing, "GENERATED").expect("write");

        let done = store.restore_all().expect("restore all");

        assert_eq!(done.len(), 2);
        assert!(store.is_empty());
        assert_eq!(std::fs::read_to_string(&existing).expect("read"), "KEEP");
        assert!(!created.exists());
    }

    #[test]
    fn restoring_something_it_never_owned_does_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&dir.path().join("state")).expect("open");
        assert_eq!(
            store.restore(Path::new("/etc/passwd")).expect("restore"),
            None
        );
    }

    #[test]
    fn forget_drops_the_record_and_its_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("kitty.conf");
        std::fs::write(&target, "mine").expect("seed");
        let mut store = Store::open(&dir.path().join("state")).expect("open");
        store.capture(&target).expect("capture");
        let copies = dir.path().join("state").join(BACKUP_DIR);
        assert_eq!(std::fs::read_dir(&copies).expect("copies").count(), 1);

        store.forget(&target).expect("forget");
        assert!(!store.owns(&target));
        assert_eq!(std::fs::read_dir(&copies).expect("copies").count(), 0);
        let mut reopened = Store::open(&dir.path().join("state")).expect("reopen");
        assert_eq!(reopened.restore(&target).expect("restore"), None);
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "mine");
    }
}
