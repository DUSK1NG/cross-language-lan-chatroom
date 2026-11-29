//! 备份实例锁：保证同一时间只有一个备份或恢复进程操作同一主机的数据目录。
//!
//! 锁文件放在主机数据目录**之外**的备份根目录里，因为恢复会整体替换主机数据目录。
//! 用 `fs2` 的排他文件锁——进程崩溃时内核自动释放，不会留下永久死锁。

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use fs2::FileExt;

/// 一个持有中的备份锁。drop 时释放。
pub struct BackupLock {
    file: File,
}

impl BackupLock {
    /// 在 `root` 下获取排他锁。已被占用时返回错误，而不是阻塞等待。
    pub fn acquire(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).with_context(|| format!("创建锁目录 {}", root.display()))?;
        let path = root.join(".lan-chat-backup.lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("打开锁文件 {}", path.display()))?;
        file.try_lock_exclusive().with_context(|| {
            format!(
                "另一个备份或恢复进程正在操作 {}；等待它结束后重试",
                root.display()
            )
        })?;
        Ok(Self { file })
    }
}

impl Drop for BackupLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

/// 列出 `root` 下所有已发布的备份目录（含 `manifest.json` 的直接子目录）。
///
/// 供运维脚本按保留期清理使用；未完成的临时目录跳过并告警，不阻塞备份。
pub fn list_backups(root: &Path) -> Result<Vec<PathBuf>> {
    if !root.try_exists()? {
        return Ok(Vec::new());
    }
    let mut backups = Vec::new();
    for entry in fs::read_dir(root).with_context(|| format!("读取 {}", root.display()))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(crate::layout::PARTIAL_PREFIX)
            || name.starts_with(crate::layout::RESTORE_PREFIX)
        {
            eprintln!("跳过未完成的临时目录 {name}；确认无用后可手动删除");
            continue;
        }
        if entry.path().join(crate::manifest::MANIFEST_NAME).is_file() {
            backups.push(entry.path());
        }
    }
    backups.sort();
    Ok(backups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_exclusive() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let first = BackupLock::acquire(guard.path())?;
        // 同一进程内的第二次获取必须失败，避免两个备份同时写同一目录。
        assert!(BackupLock::acquire(guard.path()).is_err());
        drop(first);
        assert!(BackupLock::acquire(guard.path()).is_ok());
        Ok(())
    }

    #[test]
    fn list_ignores_unfinished_directories() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let good = guard.path().join("2026-01-01T00-00-00");
        fs::create_dir_all(&good)?;
        fs::write(good.join(crate::manifest::MANIFEST_NAME), b"{}")?;
        fs::create_dir_all(guard.path().join(".partial-abc"))?;
        let backups = list_backups(guard.path())?;
        assert_eq!(backups, vec![good]);
        Ok(())
    }

    #[test]
    fn list_skips_partial_directories() -> Result<()> {
        let guard = tempfile::tempdir()?;
        let good = guard.path().join("2026-01-01T00-00-00");
        fs::create_dir_all(&good)?;
        fs::write(good.join(crate::manifest::MANIFEST_NAME), b"{}")?;
        fs::create_dir_all(guard.path().join(".restore-partial-xyz"))?;
        let backups = list_backups(guard.path())?;
        assert_eq!(backups, vec![good], "临时目录不能阻塞备份");
        Ok(())
    }
}
