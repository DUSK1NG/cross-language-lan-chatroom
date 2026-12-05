use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

pub const PRODUCT_NAME: &str = "LetsChat";
pub const ONLINE_LEGACY_DATA_DIR_NAME: &str = "LAN Chat Online";
pub const LAN_LEGACY_DATA_DIR_NAME: &str = "LAN Chat";
const INSTANCE_LOCK_NAME: &str = ".letschat.lock";

/// Process-scoped exclusive file lock preventing two LetsChat instances from racing over
/// first-run data directory migration or local SQLite / MLS state.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(base: &Path) -> Result<Self> {
        let vendor = base.join("DUSK1NG");
        fs::create_dir_all(&vendor).context("创建应用数据根目录失败")?;
        let lock_path = vendor.join(INSTANCE_LOCK_NAME);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .context("打开单实例锁文件失败")?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => bail!("LetsChat 已在运行，请勿重复启动"),
            Err(TryLockError::Error(error)) => {
                Err(error).context("获取 LetsChat 单实例锁失败")
            }
        }
    }
}

/// Acquires the single-instance lock BEFORE running any data migration so two concurrent
/// launches can never race while merging legacy directories into the unified `LetsChat` folder.
pub fn prepare_unified_data_dir(base: &Path) -> Result<(PathBuf, InstanceLock)> {
    let lock = InstanceLock::acquire(base)?;
    let target = resolve_unified_data_dir(base)?;
    Ok((target, lock))
}

/// Resolves the unified `DUSK1NG/LetsChat` data directory under the caller-provided base directory,
/// losslessly merging files from both historical `LAN Chat Online` and `LAN Chat` directories
/// (including `host/` certificates, private keys, and SQLite databases).
///
/// Guarantees:
/// - Existing files in `LetsChat` are NEVER overwritten.
/// - Legacy directories are NEVER silently deleted or moved away.
pub fn resolve_unified_data_dir(base: &Path) -> Result<PathBuf> {
    let vendor = base.join("DUSK1NG");
    let target = vendor.join(PRODUCT_NAME);
    let legacy_online = vendor.join(ONLINE_LEGACY_DATA_DIR_NAME);
    let legacy_lan = vendor.join(LAN_LEGACY_DATA_DIR_NAME);

    fs::create_dir_all(&target).context("创建 LetsChat 数据目录失败")?;

    // Preserve mode-scoped connection settings and device secrets separately so users who
    // previously ran both editions keep both saved profiles and MLS / LAN device bindings.
    copy_file_if_missing(
        &legacy_online.join("desktop-connection.json"),
        &target.join("desktop-connection-online.json"),
    )?;
    copy_file_if_missing(
        &legacy_lan.join("desktop-connection.json"),
        &target.join("desktop-connection-lan.json"),
    )?;
    copy_file_if_missing(
        &legacy_online.join("device-secret"),
        &target.join("device-secret-online"),
    )?;
    copy_file_if_missing(
        &legacy_lan.join("device-secret"),
        &target.join("device-secret-lan"),
    )?;

    // Losslessly merge remaining missing entries from both legacy directories into target.
    // Neither legacy directory is ever removed, and existing target files are never overwritten.
    if legacy_online.is_dir() {
        copy_missing_entries(&legacy_online, &target)?;
    }
    if legacy_lan.is_dir() {
        copy_missing_entries(&legacy_lan, &target)?;
    }

    Ok(target)
}

fn copy_file_if_missing(src: &Path, dst: &Path) -> Result<()> {
    if !src.is_file() || dst.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dst)?;
    Ok(())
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
    fn fresh_install_uses_letschat_data_dir_and_holds_instance_lock() {
        let base = scratch_base("fresh");
        let (resolved, lock) = prepare_unified_data_dir(&base).unwrap();
        assert_eq!(resolved, base.join("DUSK1NG").join("LetsChat"));
        assert!(resolved.is_dir());
        assert!(!base.join("DUSK1NG").join("LAN Chat Online").exists());
        assert!(!base.join("DUSK1NG").join("LAN Chat").exists());
        drop(lock);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn dual_legacy_dirs_merge_losslessly_without_deleting_originals() {
        let base = scratch_base("dual");
        let vendor = base.join("DUSK1NG");
        let legacy_online = vendor.join("LAN Chat Online");
        let legacy_lan = vendor.join("LAN Chat");

        fs::create_dir_all(legacy_online.join("mls")).unwrap();
        fs::create_dir_all(legacy_lan.join("host").join("certs")).unwrap();
        fs::create_dir_all(legacy_lan.join("trusted-hosts")).unwrap();

        fs::write(legacy_online.join("desktop-connection.json"), b"{\"serverIp\":\"chat.example.com\"}").unwrap();
        fs::write(legacy_online.join("device-secret"), b"online-secret-1234567890").unwrap();
        fs::write(legacy_online.join("mls").join("mls-state-online-a.enc"), b"online-mls").unwrap();

        fs::write(legacy_lan.join("desktop-connection.json"), b"{\"serverIp\":\"192.168.1.10\"}").unwrap();
        fs::write(legacy_lan.join("device-secret"), b"lan-secret-0987654321").unwrap();
        fs::write(legacy_lan.join("host").join("certs").join("server-lan.crt"), b"lan-cert-pem").unwrap();
        fs::write(legacy_lan.join("host").join("certs").join("server-lan.key"), b"lan-key-pem").unwrap();
        fs::write(legacy_lan.join("host").join("chat.db"), b"lan-host-sqlite").unwrap();
        fs::write(legacy_lan.join("trusted-hosts").join("host1.crt"), b"trusted-cert").unwrap();
        fs::write(legacy_lan.join("known-hosts.json"), b"{\"Alice\":\"abc\"}").unwrap();

        let (target, lock) = prepare_unified_data_dir(&base).unwrap();
        assert_eq!(target, vendor.join("LetsChat"));

        // Mode-specific connection files and device secrets are both preserved without clobbering.
        assert_eq!(
            fs::read(target.join("desktop-connection-online.json")).unwrap(),
            b"{\"serverIp\":\"chat.example.com\"}"
        );
        assert_eq!(
            fs::read(target.join("desktop-connection-lan.json")).unwrap(),
            b"{\"serverIp\":\"192.168.1.10\"}"
        );
        assert_eq!(
            fs::read(target.join("device-secret-online")).unwrap(),
            b"online-secret-1234567890"
        );
        assert_eq!(
            fs::read(target.join("device-secret-lan")).unwrap(),
            b"lan-secret-0987654321"
        );

        // Online MLS and LAN host certs / private key / SQLite DB / trusted hosts are all migrated.
        assert_eq!(
            fs::read(target.join("mls").join("mls-state-online-a.enc")).unwrap(),
            b"online-mls"
        );
        assert_eq!(
            fs::read(target.join("host").join("certs").join("server-lan.crt")).unwrap(),
            b"lan-cert-pem"
        );
        assert_eq!(
            fs::read(target.join("host").join("certs").join("server-lan.key")).unwrap(),
            b"lan-key-pem"
        );
        assert_eq!(
            fs::read(target.join("host").join("chat.db")).unwrap(),
            b"lan-host-sqlite"
        );
        assert_eq!(
            fs::read(target.join("trusted-hosts").join("host1.crt")).unwrap(),
            b"trusted-cert"
        );
        assert_eq!(
            fs::read(target.join("known-hosts.json")).unwrap(),
            b"{\"Alice\":\"abc\"}"
        );

        // Neither legacy directory is ever silently deleted.
        assert!(legacy_online.join("device-secret").exists());
        assert!(legacy_lan.join("host").join("chat.db").exists());
        assert!(legacy_lan.join("host").join("certs").join("server-lan.key").exists());

        drop(lock);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn existing_files_in_letschat_are_never_overwritten() {
        let base = scratch_base("no-overwrite");
        let vendor = base.join("DUSK1NG");
        let legacy_online = vendor.join("LAN Chat Online");
        let legacy_lan = vendor.join("LAN Chat");
        let target = vendor.join("LetsChat");

        fs::create_dir_all(&legacy_online).unwrap();
        fs::create_dir_all(legacy_lan.join("host")).unwrap();
        fs::create_dir_all(target.join("host")).unwrap();

        fs::write(legacy_online.join("desktop-connection.json"), b"old-online").unwrap();
        fs::write(legacy_lan.join("host").join("chat.db"), b"old-host-db").unwrap();
        fs::write(legacy_lan.join("host").join("extra.txt"), b"missing-file").unwrap();

        fs::write(target.join("desktop-connection-online.json"), b"new-online").unwrap();
        fs::write(target.join("host").join("chat.db"), b"new-host-db").unwrap();

        let (resolved, lock) = prepare_unified_data_dir(&base).unwrap();
        assert_eq!(resolved, target);
        assert_eq!(
            fs::read(target.join("desktop-connection-online.json")).unwrap(),
            b"new-online"
        );
        assert_eq!(
            fs::read(target.join("host").join("chat.db")).unwrap(),
            b"new-host-db"
        );
        assert_eq!(
            fs::read(target.join("host").join("extra.txt")).unwrap(),
            b"missing-file"
        );
        assert!(legacy_online.join("desktop-connection.json").exists());
        assert!(legacy_lan.join("host").join("chat.db").exists());

        drop(lock);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn instance_lock_blocks_second_startup_before_migration_runs() {
        let base = scratch_base("lock");
        let vendor = base.join("DUSK1NG");
        let legacy_lan = vendor.join("LAN Chat");
        fs::create_dir_all(legacy_lan.join("host")).unwrap();
        fs::write(legacy_lan.join("host").join("chat.db"), b"lan-db").unwrap();

        let first_lock = InstanceLock::acquire(&base).unwrap();
        let err = prepare_unified_data_dir(&base).err().expect("second instance must fail");
        assert!(err.to_string().contains("已在运行"), "{err}");
        // Migration must not have started while the first lock was held.
        assert!(!vendor.join("LetsChat").exists());

        drop(first_lock);
        let (target, second_lock) = prepare_unified_data_dir(&base).unwrap();
        assert_eq!(fs::read(target.join("host").join("chat.db")).unwrap(), b"lan-db");
        drop(second_lock);
        let _ = fs::remove_dir_all(base);
    }
}
