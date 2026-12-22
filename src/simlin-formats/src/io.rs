// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Write `contents` to `path` whole or not at all: to a new file beside it, which
/// then takes its name and its permissions. One that is not to be written to is left
/// alone, though a rename over it would succeed.
///
/// On Unix the rename is atomic. On Windows `fs::rename` does not overwrite an
/// existing file, so the target is removed first; there is a brief window where
/// neither file exists. This is a known Windows limitation -- true atomic
/// replacement requires `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`, which std
/// does not expose.
pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let permissions = match fs::metadata(path) {
        Ok(had) if had.permissions().readonly() => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file is read-only",
            ));
        }
        Ok(had) => Some(had.permissions()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let (file, beside) = new_file_beside(path)?;
    let result = write_and_rename(file, &beside, path, contents, permissions);
    if result.is_err() {
        let _ = fs::remove_file(&beside);
    }
    result
}

/// A file that was not there before, in the folder of `path`.
fn new_file_beside(path: &Path) -> io::Result<(fs::File, PathBuf)> {
    let mut n = 0;
    loop {
        let mut name = OsString::from(".");
        name.push(path.file_name().unwrap_or_default());
        name.push(format!(".{n}.tmp"));
        let beside = path.with_file_name(name);
        match fs::File::create_new(&beside) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => n += 1,
            file => return Ok((file?, beside)),
        }
    }
}

fn write_and_rename(
    mut file: fs::File,
    beside: &Path,
    target: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    file.write_all(contents)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    // On disk, and closed, before the rename: one of an open file can fail on Windows.
    file.sync_all()?;
    drop(file);

    #[cfg(target_os = "windows")]
    {
        let _ = fs::remove_file(target);
    }

    fs::rename(beside, target)?;

    // Best-effort fsync on parent directory for rename durability.
    if let Some(parent) = target.parent()
        && let Ok(dir) = fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn writes_correct_content() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("output.txt");
        let content = b"hello, world";

        atomic_write(&target, content).unwrap();

        let read_back = fs::read(&target).unwrap();
        assert_eq!(read_back, content);
    }

    fn names_in(dir: &Path) -> Vec<OsString> {
        let entries = fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    }

    /// Nothing is left beside the file, and what was there of the names that a new
    /// file would have is left alone.
    #[test]
    fn what_is_beside_the_file_is_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.mdl");
        for beside in [".a.mdl.0.tmp", "a.mdl.new"] {
            fs::write(dir.path().join(beside), b"theirs").unwrap();
        }
        atomic_write(&target, b"data").unwrap();
        assert_eq!(names_in(dir.path()), [".a.mdl.0.tmp", "a.mdl", "a.mdl.new"]);
        for beside in [".a.mdl.0.tmp", "a.mdl.new"] {
            assert_eq!(fs::read(dir.path().join(beside)).unwrap(), b"theirs");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_keeps_its_permissions_and_a_read_only_one_its_contents() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.mdl");
        fs::write(&target, b"old").unwrap();
        let mode = |mode| fs::set_permissions(&target, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o600);
        atomic_write(&target, b"new").unwrap();
        let now = fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(now & 0o777, 0o600);
        mode(0o444);
        let refused = atomic_write(&target, b"newer").unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(names_in(dir.path()), ["a.mdl"]);
    }

    #[test]
    fn overwrites_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("output.txt");

        fs::write(&target, b"old content").unwrap();
        atomic_write(&target, b"new content").unwrap();

        let read_back = fs::read(&target).unwrap();
        assert_eq!(read_back, b"new content");
    }

    #[test]
    fn returns_error_when_parent_dir_missing() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("nonexistent").join("output.txt");

        let result = atomic_write(&target, b"data");
        assert!(
            result.is_err(),
            "should fail when parent directory does not exist"
        );
    }
}
