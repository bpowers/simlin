// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const MODEL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test/lookup_minimal/lookup_minimal.xmile"
);

fn run(subcommand: &str, path: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_simlin"));
    command.args([subcommand, MODEL]);
    if let Some(path) = path {
        command.arg("-o").arg(path);
    }
    command.output().unwrap()
}

fn assert_write_error(subcommand: &str, path: &Path) {
    let result = run(subcommand, Some(path));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{subcommand}: {stderr}");
    assert!(stderr.contains("error writing"), "{subcommand}: {stderr}");
    assert!(
        stderr.contains(&*path.to_string_lossy()),
        "{subcommand}: {stderr}"
    );
    assert!(result.stdout.is_empty(), "{subcommand}: {result:?}");
}

#[test]
fn convert_reports_the_output_path_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    assert_write_error("convert", dir.path());
}

#[test]
fn equations_reports_the_output_path_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    assert_write_error("equations", dir.path());
}

#[test]
fn render_reports_the_output_path_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    assert_write_error("render", dir.path());
}

#[test]
fn each_output_file_matches_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    for subcommand in ["convert", "equations", "render"] {
        let stdout = run(subcommand, None);
        assert!(stdout.status.success(), "{subcommand}: {stdout:?}");
        assert!(!stdout.stdout.is_empty(), "{subcommand}: {stdout:?}");

        fs::write(&path, "original output").unwrap();
        let file = run(subcommand, Some(&path));
        assert!(file.status.success(), "{subcommand}: {file:?}");
        assert!(file.stdout.is_empty(), "{subcommand}: {file:?}");
        assert_eq!(fs::read(&path).unwrap(), stdout.stdout, "{subcommand}");
    }
}

#[test]
fn a_conflicting_temporary_file_preserves_both_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    let sibling = dir.path().join("output.new");
    fs::write(&path, "original output").unwrap();
    fs::write(&sibling, "unrelated file").unwrap();

    assert_write_error("convert", &path);
    assert_eq!(fs::read_to_string(&path).unwrap(), "original output");
    assert_eq!(fs::read_to_string(&sibling).unwrap(), "unrelated file");
}

#[cfg(unix)]
#[test]
fn an_existing_read_only_file_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    fs::write(&path, "original output").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    // Privileged users can open these files for writing.
    if fs::OpenOptions::new().write(true).open(&path).is_err() {
        assert_write_error("convert", &path);
        assert_eq!(fs::read_to_string(path).unwrap(), "original output");
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_regular_file_is_written_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("output");
    let sibling = dir.path().join("output.new");
    let path = dir.path().join("link");
    fs::write(&target, "original output").unwrap();
    fs::write(&sibling, "unrelated file").unwrap();
    std::os::unix::fs::symlink("output", &path).unwrap();

    assert_write_error("convert", &path);
    assert_eq!(fs::read_to_string(&target).unwrap(), "original output");
    assert_eq!(fs::read_to_string(&sibling).unwrap(), "unrelated file");

    fs::remove_file(sibling).unwrap();
    let stdout = run("convert", None);
    assert!(stdout.status.success(), "{stdout:?}");
    let result = run("convert", Some(&path));
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(target).unwrap(), stdout.stdout);
    assert_eq!(fs::read_link(path).unwrap(), Path::new("output"));
}

#[cfg(unix)]
#[test]
fn standard_output_and_device_paths_are_supported() {
    let stdout = run("convert", None);
    assert!(stdout.status.success(), "{stdout:?}");

    let explicit_stdout = run("convert", Some(Path::new("/dev/stdout")));
    assert!(explicit_stdout.status.success(), "{explicit_stdout:?}");
    assert_eq!(explicit_stdout.stdout, stdout.stdout);

    let dir = tempfile::tempdir().unwrap();
    let device = dir.path().join("sink");
    std::os::unix::fs::symlink("/dev/null", &device).unwrap();
    let result = run("convert", Some(&device));
    assert!(result.status.success(), "{result:?}");
    assert!(result.stdout.is_empty(), "{result:?}");
    assert_eq!(fs::read_link(device).unwrap(), Path::new("/dev/null"));
}

#[cfg(unix)]
#[test]
fn a_closed_stdout_pipe_reports_the_write_error() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let result = Command::new(env!("CARGO_BIN_EXE_simlin"))
        .args(["convert", MODEL])
        .stdout(writer)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error writing to stdout"), "{stderr}");
}
