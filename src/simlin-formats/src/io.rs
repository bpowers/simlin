// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Write `contents` to `path` atomically via a sibling temp file.
///
/// Creates `{path}.new` exclusively, fsyncs the file, renames over the target,
/// then best-effort fsyncs the parent directory for durability. An existing
/// sibling is left untouched. If a later step fails, the new file is removed.
pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut tmp_name = OsString::from(path.as_os_str());
    tmp_name.push(".new");
    let tmp_path = Path::new(&tmp_name);

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() => {
                // Start private. The process umask would strip permissions if we
                // relied on the creation mode alone for the replacement.
                options.mode(0o600);
                Some(fs::Permissions::from_mode(
                    metadata.permissions().mode() & 0o777,
                ))
            }
            Ok(_) => None,
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        }
    };
    #[cfg(not(unix))]
    let permissions = None;
    let file = options.open(tmp_path)?;

    let result = write_and_rename(file, tmp_path, path, contents, permissions);
    if result.is_err() {
        let _ = fs::remove_file(tmp_path);
    }
    result
}

fn write_and_rename(
    mut file: fs::File,
    tmp: &Path,
    target: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    file.write_all(contents)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.sync_all()?;
    // Close the fd before renaming, as Windows can reject renames of open files.
    drop(file);
    fs::rename(tmp, target)?;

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

    #[test]
    fn temp_file_cleaned_up_after_success() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("output.txt");

        atomic_write(&target, b"data").unwrap();

        let mut tmp_name = OsString::from(target.as_os_str());
        tmp_name.push(".new");
        let tmp_path = Path::new(&tmp_name);
        assert!(
            !tmp_path.exists(),
            "temp file should be removed after successful write"
        );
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

    #[cfg(unix)]
    #[test]
    fn overwriting_a_shared_file_keeps_group_write_access() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("shared.txt");
        fs::write(&target, b"old content").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o664)).unwrap();

        atomic_write(&target, b"new content").unwrap();

        assert_eq!(
            fs::metadata(target).unwrap().permissions().mode() & 0o777,
            0o664
        );
    }

    #[cfg(unix)]
    #[test]
    fn overwriting_a_private_file_preserves_its_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("output.txt");
        fs::write(&target, b"old content").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();

        atomic_write(&target, b"new content").unwrap();
        assert_eq!(
            fs::metadata(target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn leaves_an_existing_temporary_sibling_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("output.txt");
        let sibling = dir.path().join("output.txt.new");
        fs::write(&target, b"old content").unwrap();
        fs::write(&sibling, b"unrelated file").unwrap();

        let error = atomic_write(&target, b"new content").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"old content");
        assert_eq!(fs::read(&sibling).unwrap(), b"unrelated file");
    }

    #[test]
    fn removes_its_temporary_file_on_rename_error() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("existing");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("child"), b"keep me").unwrap();

        assert!(atomic_write(&target, b"new content").is_err());
        assert_eq!(fs::read(target.join("child")).unwrap(), b"keep me");
        assert!(!dir.path().join("existing.new").exists());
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
