use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;
use lan_chat_client_core::Edition;

pub const ONLINE_PRODUCT_NAME: &str = "LetsChat";
pub const ONLINE_LEGACY_DATA_DIR_NAME: &str = "LAN Chat Online";
pub const LAN_PRODUCT_NAME: &str = "LAN Chat";

pub fn edition_display_name(edition: Edition) -> &'static str {
    match edition {
        Edition::Online => ONLINE_PRODUCT_NAME,
        Edition::Lan => LAN_PRODUCT_NAME,
    }
}

/// Resolves the per-edition data directory under `%LOCALAPPDATA%\DUSK1NG\` (or platform equivalent).
/// For the Online edition (rebranded from `LAN Chat Online` to `LetsChat`), smoothly migrates any
/// legacy data directory without ever deleting user data on failure or overwriting newer files.
pub fn resolve_edition_data_dir(base: &Path, edition: Edition) -> Result<PathBuf> {
    let vendor = base.join("DUSK1NG");
    let target = vendor.join(edition_display_name(edition));
    if edition != Edition::Online {
        return Ok(target);
    }
    let legacy = vendor.join(ONLINE_LEGACY_DATA_DIR_NAME);
    migrate_legacy_data_dir(&legacy, &target)
}

pub fn migrate_legacy_data_dir(legacy: &Path, target: &Path) -> Result<PathBuf> {
    if !legacy.exists() {
        return Ok(target.to_path_buf());
    }
    if !target.exists() {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::rename(legacy, target).is_ok() {
            return Ok(target.to_path_buf());
        }
        if copy_missing_entries(legacy, target).is_ok() {
            return Ok(target.to_path_buf());
        }
        // If both rename and copy fail (e.g. strict file lock), continue reading legacy directly
        // rather than blocking startup or creating an empty profile.
        return Ok(legacy.to_path_buf());
    }
    // Both directories exist: merge any missing historical files from legacy into target without
    // overwriting existing newer files and without deleting the legacy directory.
    let _ = copy_missing_entries(legacy, target);
    Ok(target.to_path_buf())
}

fn copy_missing_entries(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_missing_entries(&from, &to)?;
        } else if file_type.is_file() && !to.exists() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_base(tag: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "letschat-migration-{tag}-{}-{unique:x}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_online_install_uses_letschat_data_dir() {
        let base = scratch_base("fresh");
        let resolved = resolve_edition_data_dir(&base, Edition::Online).unwrap();
        assert_eq!(resolved, base.join("DUSK1NG").join("LetsChat"));
        assert!(!base.join("DUSK1NG").join("LAN Chat Online").exists());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_online_data_dir_migrates_atomically_preserving_all_files() {
        let base = scratch_base("atomic");
        let legacy = base.join("DUSK1NG").join("LAN Chat Online");
        fs::create_dir_all(legacy.join(".files")).unwrap();
        fs::create_dir_all(legacy.join("mls")).unwrap();
        fs::write(legacy.join("client.db"), b"sqlite-history-bytes").unwrap();
        fs::write(legacy.join("client.db-wal"), b"wal-bytes").unwrap();
        fs::write(legacy.join(".files").join("a1.bin"), b"attachment").unwrap();
        fs::write(legacy.join("mls").join("keys.bin"), b"mls-secret").unwrap();

        let resolved = resolve_edition_data_dir(&base, Edition::Online).unwrap();
        let expected = base.join("DUSK1NG").join("LetsChat");
        assert_eq!(resolved, expected);
        assert_eq!(fs::read(expected.join("client.db")).unwrap(), b"sqlite-history-bytes");
        assert_eq!(fs::read(expected.join("client.db-wal")).unwrap(), b"wal-bytes");
        assert_eq!(fs::read(expected.join(".files").join("a1.bin")).unwrap(), b"attachment");
        assert_eq!(fs::read(expected.join("mls").join("keys.bin")).unwrap(), b"mls-secret");
        assert!(!legacy.exists(), "atomic rename moved the legacy folder cleanly");

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn partial_target_merges_missing_legacy_files_without_overwriting_or_deleting_legacy() {
        let base = scratch_base("merge");
        let legacy = base.join("DUSK1NG").join("LAN Chat Online");
        let target = base.join("DUSK1NG").join("LetsChat");
        fs::create_dir_all(legacy.join("mls")).unwrap();
        fs::create_dir_all(&target).unwrap();

        fs::write(legacy.join("client.db"), b"old-db").unwrap();
        fs::write(legacy.join("mls").join("keys.bin"), b"legacy-mls-key").unwrap();
        fs::write(target.join("client.db"), b"newer-db").unwrap();

        let resolved = resolve_edition_data_dir(&base, Edition::Online).unwrap();
        assert_eq!(resolved, target);
        assert_eq!(
            fs::read(target.join("client.db")).unwrap(),
            b"newer-db",
            "existing files in target must never be overwritten"
        );
        assert_eq!(
            fs::read(target.join("mls").join("keys.bin")).unwrap(),
            b"legacy-mls-key",
            "missing legacy files must be merged into target"
        );
        assert!(
            legacy.join("client.db").exists(),
            "legacy data must never be silently deleted during merge"
        );

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn lan_edition_keeps_its_existing_data_dir_unchanged() {
        let base = scratch_base("lan");
        let resolved = resolve_edition_data_dir(&base, Edition::Lan).unwrap();
        assert_eq!(resolved, base.join("DUSK1NG").join("LAN Chat"));
        assert_eq!(edition_display_name(Edition::Lan), "LAN Chat");
        assert_eq!(edition_display_name(Edition::Online), "LetsChat");
        let _ = fs::remove_dir_all(base);
    }
}
