//! Rules that span the workspace sources rather than one function.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// Where the workspace keeps Rust sources. Build output, dependencies and generated files are skipped by name.
const SOURCE_DIRECTORIES: &[&str] = &[
    "protocol-rust",
    "server-rust",
    "desktop-rust",
    "crates",
    "apps/desktop/src-tauri",
    "tools/bootstrap",
    "tools/release-signing",
    "tools/backup",
    "tools/loadgen",
];
const SKIPPED_DIRECTORIES: &[&str] = &["target", "node_modules", ".git", "gen"];

fn rust_sources(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let skipped = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| SKIPPED_DIRECTORIES.contains(&name));
            if !skipped {
                rust_sources(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// Workspace-relative paths of the Rust sources that contain any of `needles`, except this file,
/// which has to spell the needles out to look for them.
fn sources_mentioning(needles: &[&str]) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    let mut sources = Vec::new();
    for directory in SOURCE_DIRECTORIES {
        rust_sources(&root.join(directory), &mut sources);
    }
    assert!(
        !sources.is_empty(),
        "workspace Rust source list must not be empty"
    );
    let mut hits = Vec::new();
    for path in sources {
        if path.ends_with(file!()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if needles.iter().any(|needle| text.contains(needle)) {
            hits.push(
                path.strip_prefix(root)
                    .expect("source inside the workspace")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    hits.sort();
    hits
}

#[test]
fn only_the_desktop_entry_point_locates_the_signed_in_users_folders() {
    // Every library takes its directories as arguments, so a test can hand it a temporary one
    // and never reaches the real user profile.
    assert_eq!(
        sources_mentioning(&[
            "LOCALAPPDATA",
            "LOCAL_APP_DATA",
            "data_local_dir",
            "config_dir",
            "home_dir",
        ]),
        ["apps/desktop/src-tauri/src/main.rs"]
    );
}

#[test]
fn no_rust_source_switches_certificate_checks_off() {
    assert_eq!(
        sources_mentioning(&[
            "danger_accept_invalid_certs",
            "danger_accept_invalid_hostnames",
            "danger_use_self_signed_certificate",
            "dangerous(",
        ]),
        Vec::<String>::new()
    );
}
