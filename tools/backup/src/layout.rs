//! 备份布局：把主机数据目录里的可恢复内容拆成「必须」与「可选」两类，并负责整目录复制。
//!
//! 备份目录结构固定，`restore` 依赖它把文件放回正确位置：
//!
//! ```text
//! <backup>/
//!   chat.db                 # 主数据库（SQLite 在线备份）
//!   chat.db-wal / -shm      # 备份时一并复制，正常应为空
//!   attachments/            # 局域网附件
//!   certs/                  # TLS 证书与私钥
//!   device-secret           # 房主设备绑定密钥
//!   bot-key.json            # 可选
//!   manifest.json           # 清单
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

/// 主数据库文件名。相对主机数据目录。
pub const DATABASE: &str = "chat.db";

/// 备份里必须存在、恢复时必须写回的文件（相对文件名）。
///
/// `lan-chat-backup` 只支持含 `chat.db` 的数据目录，因此 `database` 恒为 `chat.db`，
/// 恢复布局是确定的。
pub const REQUIRED_FILES: &[&str] = &["chat.db"];

/// 可选文件：存在就备份，不存在不报错。
///
/// - `chat.db-wal` / `chat.db-shm`：SQLite 边车文件，备份时会被在线快照取代。
/// - `device-secret`：LAN 模式房主的设备绑定密钥。
/// - `bot-key.json`：在线模式的机器人密钥。
pub const OPTIONAL_FILES: &[&str] = &[
    "chat.db-wal",
    "chat.db-shm",
    "device-secret",
    "bot-key.json",
];

/// 可选目录：存在就备份，不存在不报错。
///
/// - `certs/`：TLS 证书与私钥。
/// - `attachments/`：LAN 模式的附件（`server-rust/src/lan/attachments.rs`）。
/// - `chat.db.files/`：在线模式的附件与图片（`server-rust/src/online/files.rs::root`），
///   名字由数据库文件名派生。
/// - `archive/`：1.4.1 起的历史归档目录（`server-rust/src/archive.rs::root`）。
///
/// 漏掉 `chat.db.files/` 或 `archive/` 时，SQLite 快照会保留引用，但备份、验证、恢复
/// 全部成功——恢复后文件却不存在。这是必须避免的静默数据丢失。
pub const OPTIONAL_DIRECTORIES: &[&str] = &["certs", "attachments", "chat.db.files", "archive"];

/// 备份目录发布前的临时前缀。
pub const PARTIAL_PREFIX: &str = ".partial-";

/// 恢复时先写入、验证通过后再整体替换的临时前缀。
pub const RESTORE_PREFIX: &str = ".restore-partial-";

/// 递归复制目录树。拒绝符号链接，避免把系统其它位置的内容卷进备份。
pub fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    let metadata =
        fs::metadata(source).with_context(|| format!("读取目录 {}", source.display()))?;
    ensure!(metadata.is_dir(), "复制源不是目录：{}", source.display());
    fs::create_dir_all(target).with_context(|| format!("创建目录 {}", target.display()))?;
    for entry in fs::read_dir(source).with_context(|| format!("读取目录 {}", source.display()))?
    {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let destination = target.join(entry.file_name());
        ensure!(
            !file_type.is_symlink(),
            "数据目录不能包含符号链接：{}",
            entry.path().display()
        );
        if file_type.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &destination).with_context(|| {
                format!(
                    "复制 {} -> {}",
                    entry.path().display(),
                    destination.display()
                )
            })?;
        }
    }
    Ok(())
}

/// 主机数据目录里的源文件集合。只返回实际存在的路径。
pub fn sources(host: &Path, bot_key_file: Option<&Path>) -> Result<Sources> {
    ensure!(
        host.is_dir(),
        "主机数据目录不存在或不是目录：{}",
        host.display()
    );
    let database = host.join(DATABASE);
    ensure!(
        database.is_file(),
        "主机数据目录缺少 {}：{}",
        DATABASE,
        database.display()
    );
    let mut optional = Vec::new();
    for name in OPTIONAL_FILES {
        let path = host.join(name);
        if path.is_file() {
            optional.push(path);
        }
    }
    let mut optional_directories = Vec::new();
    for name in OPTIONAL_DIRECTORIES {
        let path = host.join(name);
        if path.is_dir() {
            optional_directories.push((name.to_string(), path));
        }
    }
    let mut extra = Vec::new();
    if let Some(bot_key) = bot_key_file {
        ensure!(
            bot_key.is_file(),
            "bot-key 文件不存在：{}",
            bot_key.display()
        );
        extra.push(("bot-key.json".to_string(), bot_key.to_path_buf()));
    }
    let mut required_files = Vec::new();
    for name in REQUIRED_FILES {
        let path = host.join(name);
        ensure!(
            path.is_file(),
            "主机数据目录缺少 {name}：{}",
            path.display()
        );
        required_files.push((name.to_string(), path));
    }
    Ok(Sources {
        required_files,
        optional_files: optional,
        optional_directories,
        extra,
    })
}

pub struct Sources {
    pub required_files: Vec<(String, PathBuf)>,
    pub optional_files: Vec<PathBuf>,
    pub optional_directories: Vec<(String, PathBuf)>,
    pub extra: Vec<(String, PathBuf)>,
}

/// 把源文件按备份布局写进 `root`。
pub fn stage(sources: &Sources, root: &Path) -> Result<()> {
    fs::create_dir_all(root).with_context(|| format!("创建备份目录 {}", root.display()))?;
    for (name, path) in &sources.required_files {
        fs::copy(path, root.join(name))
            .with_context(|| format!("复制 {} -> {}", path.display(), name))?;
    }
    for path in &sources.optional_files {
        let name = path
            .file_name()
            .with_context(|| format!("路径缺少文件名：{}", path.display()))?;
        fs::copy(path, root.join(name)).with_context(|| format!("复制 {}", path.display()))?;
    }
    for (name, path) in &sources.optional_directories {
        copy_tree(path, &root.join(name))?;
    }
    for (name, path) in &sources.extra {
        fs::copy(path, root.join(name))
            .with_context(|| format!("复制 {} -> {}", path.display(), name))?;
    }
    Ok(())
}

/// 在 `out` 下创建一个唯一的临时目录，用于写入尚未发布的备份。
pub fn temp_directory(out: &Path) -> Result<PathBuf> {
    fs::create_dir_all(out).with_context(|| format!("创建备份根目录 {}", out.display()))?;
    let temp = out.join(format!("{PARTIAL_PREFIX}{}", uuid::Uuid::new_v4()));
    fs::create_dir(&temp).with_context(|| format!("创建临时备份目录 {}", temp.display()))?;
    Ok(temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> (tempfile::TempDir, PathBuf) {
        let guard = tempfile::tempdir().expect("临时目录");
        let root = guard.path().join(name);
        fs::create_dir_all(root.join("attachments")).expect("attachments");
        fs::create_dir_all(root.join("certs")).expect("certs");
        fs::create_dir_all(root.join("chat.db.files")).expect("online files");
        fs::create_dir_all(root.join("archive/files")).expect("archive");
        fs::write(root.join("chat.db"), b"db").expect("db");
        fs::write(root.join("device-secret"), b"secret").expect("secret");
        fs::write(root.join("certs/server-lan.key"), b"key").expect("key");
        fs::write(root.join("attachments/item"), b"payload").expect("attachment");
        fs::write(root.join("chat.db.files/file-abc"), b"online").expect("online file");
        fs::write(root.join("archive/files/1-a.bin"), b"archived").expect("archived file");
        (guard, root)
    }

    #[test]
    fn stage_copies_every_required_entry() -> Result<()> {
        let (_guard, root) = host("layout-host");
        let sources = sources(&root, None)?;
        let backup = root.join("..").join("backup-out");
        fs::create_dir_all(&backup)?;
        stage(&sources, &backup)?;
        for name in REQUIRED_FILES {
            assert!(backup.join(name).is_file(), "{name} 必须备份");
        }
        for name in OPTIONAL_FILES {
            if root.join(name).is_file() {
                assert!(backup.join(name).is_file(), "{name} 必须备份");
            }
        }
        assert!(backup.join("attachments/item").is_file());
        assert!(backup.join("certs/server-lan.key").is_file());
        assert!(
            backup.join("chat.db.files/file-abc").is_file(),
            "在线附件目录必须备份，否则恢复后文件缺失"
        );
        assert!(
            backup.join("archive/files/1-a.bin").is_file(),
            "归档目录必须备份，否则恢复后历史消失"
        );
        fs::remove_dir_all(&backup).ok();
        Ok(())
    }

    #[test]
    fn sources_accepts_online_only_layout() -> Result<()> {
        // 在线模式没有 attachments/，只有 chat.db.files/；不能因此报错。
        let guard = tempfile::tempdir()?;
        let root = guard.path().join("online-host");
        fs::create_dir_all(root.join("chat.db.files"))?;
        fs::write(root.join("chat.db"), b"db")?;
        let sources = sources(&root, None)?;
        assert!(
            sources
                .optional_directories
                .iter()
                .any(|(name, _)| name == "chat.db.files"),
            "在线附件目录必须被收集"
        );
        Ok(())
    }

    #[test]
    fn sources_rejects_incomplete_host() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let root = guard.path().join("empty-host");
        fs::create_dir_all(&root)?;
        assert!(sources(&root, None).is_err(), "缺少 chat.db 必须报错");
        Ok(())
    }

    #[test]
    fn copy_tree_rejects_symlinks() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let source = guard.path().join("source");
        fs::create_dir_all(&source)?;
        let target = guard.path().join("target");
        #[cfg(windows)]
        {
            // Windows 创建符号链接需要权限；建不了就跳过这条断言。
            let link = source.join("link");
            if std::os::windows::fs::symlink_file("chat.db", &link).is_ok() {
                assert!(copy_tree(&source, &target).is_err());
            }
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink("chat.db", source.join("link"))?;
            assert!(copy_tree(&source, &target).is_err());
        }
        Ok(())
    }

    #[test]
    fn temp_directory_is_unique_and_prefixed() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let first = temp_directory(guard.path())?;
        let second = temp_directory(guard.path())?;
        assert_ne!(first, second);
        assert!(first.is_dir());
        assert!(
            first
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(PARTIAL_PREFIX))
        );
        Ok(())
    }
}
