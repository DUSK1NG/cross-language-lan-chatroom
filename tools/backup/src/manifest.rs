//! 备份清单：记录备份目录中每个文件的大小与 SHA-256，供 `verify` 独立校验。
//!
//! 清单是恢复时的信任边界：路径必须是归档根目录下的普通相对路径，任何 `..`、绝对路径、
//! 符号链接都会被拒绝，避免一个被篡改的清单把文件写到目标目录之外。

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use ring::digest::{Context as Digest, SHA256};
use serde::{Deserialize, Serialize};

/// 清单文件名。它本身不列入 `files`。
pub const MANIFEST_NAME: &str = "manifest.json";

/// 当前清单版本。读取旧版本时直接拒绝，而不是猜测字段含义。
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// 相对备份根目录的路径，使用 `/` 分隔。
    pub path: String,
    pub size: u64,
    /// 小写十六进制 SHA-256。
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: u32,
    /// 归档创建时间（RFC3339）。
    pub created_at: String,
    /// 主数据库在备份中的相对路径，通常是 `chat.db`。
    pub database: String,
    pub files: Vec<Entry>,
}

impl Manifest {
    /// 扫描 `root` 下的所有普通文件，生成清单。
    ///
    /// 符号链接会被拒绝：备份不应把系统其它位置的文件卷进来，恢复时也不应写出备份目录。
    pub fn create(root: &Path) -> Result<Self> {
        let mut files = Vec::new();
        collect(root, root, &mut files)?;
        files.sort_by(|left, right| left.path.cmp(&right.path));
        ensure!(!files.is_empty(), "备份目录为空：{}", root.display());
        let database = files
            .iter()
            .map(|entry| entry.path.clone())
            .find(|path| path == "chat.db")
            .context("备份目录缺少 chat.db")?;
        Ok(Self {
            version: SCHEMA_VERSION,
            created_at: chrono_now(),
            database,
            files,
        })
    }

    /// 从 `root/manifest.json` 读取清单。
    pub fn read(root: &Path) -> Result<Self> {
        let path = root.join(MANIFEST_NAME);
        let bytes = fs::read(&path).with_context(|| format!("读取清单 {}", path.display()))?;
        let manifest: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("解析清单 {}", path.display()))?;
        ensure!(
            manifest.version == SCHEMA_VERSION,
            "不支持的清单版本 {}，当前工具只支持 {SCHEMA_VERSION}",
            manifest.version
        );
        Ok(manifest)
    }

    /// 把清单原子地写到 `root/manifest.json`。
    pub fn write_atomic(&self, root: &Path) -> Result<()> {
        let target = root.join(MANIFEST_NAME);
        let staging = target.with_extension("json.partial");
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&staging, bytes)
            .with_context(|| format!("写入清单临时文件 {}", staging.display()))?;
        fs::rename(&staging, &target).with_context(|| format!("发布清单 {}", target.display()))?;
        Ok(())
    }

    /// 校验备份完整性：路径合法、文件存在、大小与摘要一致，且没有清单外的普通文件。
    pub fn verify(&self, root: &Path) -> Result<()> {
        ensure!(!self.files.is_empty(), "清单没有任何文件");
        for entry in &self.files {
            let path = safe_relative_path(root, &entry.path)?;
            let metadata =
                fs::metadata(&path).with_context(|| format!("备份缺少文件 {}", entry.path))?;
            ensure!(metadata.is_file(), "备份条目不是普通文件：{}", entry.path);
            ensure!(
                metadata.len() == entry.size,
                "{} 大小不一致：清单 {} 字节，实际 {} 字节",
                entry.path,
                entry.size,
                metadata.len()
            );
            let actual = sha256_file(&path)?;
            ensure!(
                actual == entry.sha256,
                "{} 摘要不一致：清单 {} 实际 {actual}",
                entry.path,
                entry.sha256
            );
        }
        self.ensure_no_extra_files(root)?;
        Ok(())
    }

    /// 拒绝清单之外的文件，避免恢复时把夹带内容一起写进目标。
    fn ensure_no_extra_files(&self, root: &Path) -> Result<()> {
        let mut found = Vec::new();
        collect(root, root, &mut found)?;
        for entry in &found {
            if entry.path == MANIFEST_NAME {
                continue;
            }
            ensure!(
                self.files.iter().any(|known| known.path == entry.path),
                "备份包含清单之外的文件：{}",
                entry.path
            );
        }
        Ok(())
    }
}

fn collect(root: &Path, directory: &Path, files: &mut Vec<Entry>) -> Result<()> {
    for entry in
        fs::read_dir(directory).with_context(|| format!("读取目录 {}", directory.display()))?
    {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        ensure!(
            !file_type.is_symlink(),
            "备份目录不能包含符号链接：{}",
            path.display()
        );
        if file_type.is_dir() {
            collect(root, &path, files)?;
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .with_context(|| format!("路径 {} 不在备份目录内", path.display()))?;
        let relative = relative
            .to_str()
            .context("备份文件名必须是 UTF-8")?
            .replace('\\', "/");
        // 备份目录里上一次运行留下的临时文件不应该进入清单。
        if relative.ends_with(".partial") {
            continue;
        }
        files.push(Entry {
            size: entry.metadata()?.len(),
            sha256: sha256_file(&path)?,
            path: relative,
        });
    }
    Ok(())
}

/// 把清单里的相对路径解析到 `root` 下，拒绝绝对路径、`..` 与其它非普通组件。
pub fn safe_relative_path(root: &Path, relative: &str) -> Result<PathBuf> {
    ensure!(!relative.is_empty(), "清单路径不能为空");
    let candidate = Path::new(relative);
    ensure!(
        !candidate.is_absolute(),
        "清单路径必须是相对路径：{relative}"
    );
    ensure!(
        candidate
            .components()
            .all(|component| matches!(component, Component::Normal(_))),
        "清单路径不能包含 .. 或其它非普通组件：{relative}"
    );
    Ok(root.join(candidate))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("打开 {}", path.display()))?;
    let mut hasher = Digest::new(&SHA256);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("读取 {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn chrono_now() -> String {
    // 只用于人读的时间戳；不引入 chrono 依赖，用系统时间手写简洁的 RFC3339。
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days_since_epoch = seconds / 86_400;
    let mut days = days_since_epoch as i64;
    let mut year = 1970i64;
    loop {
        let length = if is_leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let month_lengths = [
        31,
        if is_leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 0usize;
    while days >= month_lengths[month] {
        days -= month_lengths[month];
        month += 1;
    }
    let remainder = seconds % 86_400;
    format!(
        "{year:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        month + 1,
        days + 1,
        remainder / 3600,
        (remainder % 3600) / 60,
        remainder % 60
    )
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path().join(name);
        fs::create_dir_all(&root).expect("建目录");
        (dir, root)
    }

    #[test]
    fn manifest_rejects_path_traversal_and_hash_mismatch() -> Result<()> {
        let (_guard, root) = temp_root("backup-manifest");
        fs::write(root.join("chat.db"), b"db")?;
        let mut manifest = Manifest::create(&root)?;
        manifest.verify(&root)?;

        manifest.files[0].sha256 = "0".repeat(64);
        assert!(manifest.verify(&root).is_err(), "摘要不匹配必须拒绝");

        let mut manifest = Manifest::create(&root)?;
        manifest.files[0].path = "../escape".into();
        assert!(manifest.verify(&root).is_err(), "路径穿越必须拒绝");

        let mut manifest = Manifest::create(&root)?;
        manifest.files[0].path = "/etc/passwd".into();
        assert!(manifest.verify(&root).is_err(), "绝对路径必须拒绝");
        Ok(())
    }

    #[test]
    fn manifest_round_trips_through_disk() -> Result<()> {
        let (_guard, root) = temp_root("backup-roundtrip");
        fs::write(root.join("chat.db"), b"db")?;
        fs::create_dir_all(root.join("attachments"))?;
        fs::write(root.join("attachments/item"), b"payload")?;
        let manifest = Manifest::create(&root)?;
        manifest.write_atomic(&root)?;
        let reloaded = Manifest::read(&root)?;
        assert_eq!(reloaded, manifest);
        reloaded.verify(&root)
    }

    #[test]
    fn manifest_rejects_extra_and_missing_files() -> Result<()> {
        let (_guard, root) = temp_root("backup-extra");
        fs::write(root.join("chat.db"), b"db")?;
        let manifest = Manifest::create(&root)?;
        manifest.write_atomic(&root)?;

        fs::write(root.join("smuggled.bin"), b"x")?;
        assert!(manifest.verify(&root).is_err(), "清单外文件必须拒绝");

        fs::remove_file(root.join("smuggled.bin"))?;
        fs::remove_file(root.join("chat.db"))?;
        assert!(manifest.verify(&root).is_err(), "缺失文件必须拒绝");
        Ok(())
    }

    #[test]
    fn manifest_rejects_size_mismatch() -> Result<()> {
        let (_guard, root) = temp_root("backup-size");
        fs::write(root.join("chat.db"), b"db")?;
        let manifest = Manifest::create(&root)?;
        fs::write(root.join("chat.db"), b"longer-content")?;
        assert!(manifest.verify(&root).is_err(), "大小不一致必须拒绝");
        Ok(())
    }

    #[test]
    fn manifest_requires_database() -> Result<()> {
        let (_guard, root) = temp_root("backup-nodb");
        fs::write(root.join("other.bin"), b"x")?;
        assert!(Manifest::create(&root).is_err(), "缺少 chat.db 必须报错");
        Ok(())
    }

    #[test]
    fn timestamp_is_rfc3339_shaped() {
        let value = chrono_now();
        assert_eq!(value.len(), 20, "{value}");
        assert!(value.ends_with('Z'));
        assert_eq!(&value[4..5], "-");
        assert_eq!(&value[10..11], "T");
    }
}
