//! 历史归档：把 `chat_messages` 超出活跃窗口的行搬到归档表与归档目录。
//!
//! 设计约束：归档是**先复制、后删除**的两阶段操作。
//!
//! 1. 附件与图片先**复制**到归档目录（临时文件 + 校验 + 原子重命名），此时活跃数据完全不动。
//! 2. 同一个事务里登记 `file_archive` / `message_archive` 并删除活跃行，然后由调用方提交。
//! 3. 提交之后源文件才成为孤儿，由 `online` 的维护任务回收。
//!
//! 这样任何一步失败（写盘错误、事务回滚、进程崩溃）都只会留下**多余的归档副本**，不会出现
//! 「活跃行还在但文件已被搬走」的坏状态。回滚留下的归档孤儿由 [`cleanup`] 的核对阶段回收。
//!
//! 预算语义：归档预算或磁盘余量不足时**不报错、不裁剪**，活跃表暂时超过窗口上限，统计里记
//! `skipped_bytes`。聊天可用性优先于裁剪进度。

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{Context, Result, ensure};
use ring::digest::{Context as Digest, SHA256};
use rusqlite::{Connection, OptionalExtension, params};

/// 归档策略。默认保留 365 天、预算 8 GiB，都可通过命令行覆盖。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveConfig {
    pub retention_days: u32,
    pub budget_bytes: u64,
    pub min_disk_free_bytes: u64,
}

impl ArchiveConfig {
    /// 从命令行参数构造。
    pub fn new(retention_days: u32, budget_bytes: u64, min_disk_free_bytes: u64) -> Self {
        Self {
            retention_days,
            budget_bytes,
            min_disk_free_bytes,
        }
    }
}

impl Default for ArchiveConfig {
    fn default() -> Self {
        Self {
            retention_days: 365,
            budget_bytes: 8 * 1024 * 1024 * 1024,
            min_disk_free_bytes: 512 * 1024 * 1024,
        }
    }
}

static CONFIG: OnceLock<ArchiveConfig> = OnceLock::new();

/// 安装进程级归档配置。只在启动时调用一次。
pub fn configure(config: ArchiveConfig) {
    let _ = CONFIG.set(config);
}

/// 当前进程的归档配置；未安装时使用默认值。
pub fn config() -> ArchiveConfig {
    CONFIG.get().copied().unwrap_or_else(ArchiveConfig::default)
}

/// 一次归档操作的结果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveStats {
    pub archived_messages: u64,
    pub archived_files: u64,
    /// 因归档预算或磁盘余量不足而**未**归档的字节数；非零表示本次没有裁剪。
    pub skipped_bytes: u64,
}

/// 归档表。`source_id` 是 `chat_messages.id` 的原值，同时用作幂等键。
///
/// 列与 `chat_messages` 一一对齐（含 `crypto_json`、`room`、`target_code` 与图片元数据），
/// 保证归档行是可完整恢复的，而不只是一段可读文本。
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS message_archive (
    source_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    conversation_key TEXT NOT NULL,
    room TEXT,
    message_id TEXT NOT NULL,
    sender_username TEXT NOT NULL DEFAULT '',
    sender_code TEXT NOT NULL,
    target_code TEXT,
    content TEXT NOT NULL,
    crypto_json TEXT,
    delivery_state TEXT NOT NULL DEFAULT 'sent',
    created_at TEXT NOT NULL,
    recalled INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    online_image BLOB,
    online_image_ref TEXT,
    online_image_size INTEGER,
    online_image_sha256 TEXT,
    online_file_size INTEGER NOT NULL DEFAULT 0,
    storage_counted INTEGER NOT NULL DEFAULT 0,
    archived_at TEXT NOT NULL,
    archived_at_secs INTEGER NOT NULL,
    archive_reason TEXT NOT NULL DEFAULT 'conversation-limit',
    archive_state TEXT NOT NULL DEFAULT 'ready'
);
CREATE INDEX IF NOT EXISTS message_archive_conversation
    ON message_archive(conversation_key, source_id);
CREATE INDEX IF NOT EXISTS message_archive_ttl
    ON message_archive(archived_at_secs);
CREATE TABLE IF NOT EXISTS file_archive (
    message_source_id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    path TEXT NOT NULL,
    archived_at TEXT NOT NULL,
    archived_at_secs INTEGER NOT NULL,
    archive_state TEXT NOT NULL DEFAULT 'ready',
    PRIMARY KEY (message_source_id, kind)
);
CREATE INDEX IF NOT EXISTS file_archive_ttl
    ON file_archive(archived_at_secs);
CREATE INDEX IF NOT EXISTS file_archive_path
    ON file_archive(path);
";

/// 建表。重复执行是安全的（`IF NOT EXISTS`）。
#[cfg(test)]
pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(SCHEMA).context("创建归档表")
}

/// 同上，用于已经开启事务的调用点（`Store::open_mode`）。
pub(crate) fn migrate_tx(tx: &Connection) -> Result<()> {
    tx.execute_batch(SCHEMA).context("创建归档表")
}

/// 归档根目录：`<数据库目录>/archive`。
pub fn root(db: &Connection) -> Result<PathBuf> {
    let path: Option<String> = db
        .query_row("PRAGMA database_list", [], |row| row.get(2))
        .optional()?;
    let base = path
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .and_then(|value| value.parent().map(Path::to_path_buf))
        .context("无法确定归档目录：数据库是内存库")?;
    Ok(base.join("archive"))
}

/// 累计已归档字节：附件与图片的 `size` 加上消息正文的字节数。
pub fn used_bytes(db: &Connection) -> Result<u64> {
    let files: i64 = db.query_row(
        "SELECT COALESCE(SUM(size),0) FROM file_archive",
        [],
        |row| row.get(0),
    )?;
    let messages: i64 = db.query_row(
        "SELECT COALESCE(SUM(length(CAST(content AS BLOB))),0) FROM message_archive",
        [],
        |row| row.get(0),
    )?;
    Ok(files.saturating_add(messages).max(0) as u64)
}

/// 在**删除任何活跃行之前**确认本次归档放得下。
///
/// 与 `online::storage` 的预算检查同构：先比归档预算，再看磁盘余量。返回 `Err` 时调用方必须
/// 放弃本次裁剪，保留活跃消息。
pub fn ensure_capacity(tx: &Connection, add_bytes: i64, config: &ArchiveConfig) -> Result<()> {
    ensure!(add_bytes >= 0, "归档字节数不能为负");
    let used = used_bytes(tx)?;
    let total = used.saturating_add(add_bytes as u64);
    ensure!(
        total <= config.budget_bytes,
        "归档预算不足：已用 {used} 字节，本次需要 {add_bytes} 字节，预算 {} 字节",
        config.budget_bytes
    );
    if config.min_disk_free_bytes > 0 {
        let root = root(tx)?;
        // 先建目录再探测：否则相对数据库路径下 `Path::new(\"\")` 会让余量检查被静默跳过。
        fs::create_dir_all(&root).with_context(|| format!("创建归档目录 {}", root.display()))?;
        let free = fs2::available_space(&root)
            .with_context(|| format!("读取归档所在卷余量 {}", root.display()))?;
        ensure!(
            free >= config.min_disk_free_bytes.saturating_add(add_bytes as u64),
            "归档所在磁盘余量不足：剩余 {free} 字节，需要保留 {} 字节",
            config.min_disk_free_bytes
        );
    }
    Ok(())
}

/// 归档一条消息：写入 `message_archive` 后从 `chat_messages` 删除。
///
/// 返回 `true` 表示本次新写入了归档行；`false` 表示该行早已归档（崩溃恢复路径）。
/// 调用方必须已经在同一个事务里调用过 [`ensure_capacity`]。
pub fn archive_message(tx: &Connection, source_id: i64, archived_at: &str) -> Result<bool> {
    let archived_at_secs = parse_rfc3339_secs(archived_at).context("归档时间戳无法解析")?;
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO message_archive
            (source_id,kind,conversation_key,room,message_id,sender_username,sender_code,
             target_code,content,crypto_json,delivery_state,created_at,recalled,revision,
             online_image,online_image_ref,online_image_size,online_image_sha256,
             online_file_size,storage_counted,archived_at,archived_at_secs)
         SELECT id,kind,conversation_key,room,message_id,COALESCE(sender_username,''),sender_code,
                target_code,content,crypto_json,COALESCE(delivery_state,'sent'),created_at,
                COALESCE(recalled,0),COALESCE(revision,0),online_image,online_image_ref,
                online_image_size,online_image_sha256,COALESCE(online_file_size,0),
                COALESCE(storage_counted,0),?2,?3
           FROM chat_messages WHERE id=?1",
        params![source_id, archived_at, archived_at_secs],
    )?;
    if inserted == 0 {
        // `INSERT OR IGNORE` 只在主键冲突时静默；确认归档行确实存在，避免以后改 schema 时
        // 约束冲突被吞掉、活跃行却照常删除。
        let archived: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM message_archive WHERE source_id=?1)",
            [source_id],
            |row| row.get(0),
        )?;
        ensure!(archived, "归档行 {source_id} 写入失败但未报错");
        tx.execute("DELETE FROM chat_messages WHERE id=?1", [source_id])?;
        return Ok(false);
    }
    tx.execute("DELETE FROM chat_messages WHERE id=?1", [source_id])?;
    Ok(true)
}

/// 校验归档文件路径落在归档根目录内，拒绝 `..` 与绝对路径穿越。
pub fn safe_path(root: &Path, relative: &str) -> Result<PathBuf> {
    ensure!(!relative.is_empty(), "归档文件名不能为空");
    let candidate = Path::new(relative);
    ensure!(
        !candidate.is_absolute(),
        "归档文件必须是相对路径：{relative}"
    );
    ensure!(
        candidate
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_))),
        "归档文件路径不能包含 .. 或其他非普通组件：{relative}"
    );
    Ok(root.join(candidate))
}

/// 把不可信的文件名压成安全的单段文件名。
fn sanitize(name: &str) -> String {
    let mut cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    cleaned.truncate(96);
    if cleaned.is_empty() || cleaned.trim_matches('.').is_empty() {
        cleaned = "attachment".into();
    }
    cleaned
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 把临时文件原子地放到目标位置。目标已存在时先校验内容，一致就复用，不一致才覆盖。
fn commit_staged(staging: &Path, target: &Path, size: u64, sha256: &str) -> Result<()> {
    if target.exists() {
        let existing =
            fs::metadata(target).with_context(|| format!("读取归档文件 {}", target.display()))?;
        if existing.len() == size && file_sha256(target)? == sha256 {
            fs::remove_file(staging).ok();
            return Ok(());
        }
        // 截断或损坏的旧副本：删掉再放新的，不能因为「文件存在」就当成已归档。
        fs::remove_file(target)
            .with_context(|| format!("删除损坏的归档文件 {}", target.display()))?;
    }
    fs::rename(staging, target)
        .with_context(|| format!("重命名归档文件到 {}", target.display()))?;
    Ok(())
}

fn file_sha256(path: &Path) -> Result<String> {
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
    Ok(hex(hasher.finish().as_ref()))
}

/// 一次归档写入磁盘的结果。
struct Staged {
    size: u64,
    sha256: String,
}

/// 把源文件复制到 `staging`，边写边算摘要。
fn stage_from_file(source: &Path, staging: &Path) -> Result<Staged> {
    let mut reader =
        fs::File::open(source).with_context(|| format!("打开待归档文件 {}", source.display()))?;
    let mut writer = fs::File::create(staging)
        .with_context(|| format!("创建归档临时文件 {}", staging.display()))?;
    let mut hasher = Digest::new(&SHA256);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .with_context(|| format!("读取待归档文件 {}", source.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        writer
            .write_all(&buffer[..read])
            .with_context(|| format!("写入归档临时文件 {}", staging.display()))?;
        size += read as u64;
    }
    writer
        .sync_all()
        .with_context(|| format!("同步归档临时文件 {}", staging.display()))?;
    Ok(Staged {
        size,
        sha256: hex(hasher.finish().as_ref()),
    })
}

/// 把旧版分块附件（数据在 `online_file_chunks`）写成归档文件。
fn stage_from_chunks(db: &Connection, file_id: &str, staging: &Path) -> Result<Staged> {
    let mut writer = fs::File::create(staging)
        .with_context(|| format!("创建归档临时文件 {}", staging.display()))?;
    let mut hasher = Digest::new(&SHA256);
    let mut size = 0u64;
    let mut statement =
        db.prepare("SELECT data FROM online_file_chunks WHERE file_id=?1 ORDER BY chunk_index")?;
    let mut rows = statement.query([file_id])?;
    while let Some(row) = rows.next()? {
        let bytes: Vec<u8> = row.get(0)?;
        hasher.update(&bytes);
        writer
            .write_all(&bytes)
            .with_context(|| format!("写入归档临时文件 {}", staging.display()))?;
        size += bytes.len() as u64;
    }
    writer
        .sync_all()
        .with_context(|| format!("同步归档临时文件 {}", staging.display()))?;
    Ok(Staged {
        size,
        sha256: hex(hasher.finish().as_ref()),
    })
}

/// 归档一个附件。返回 `true` 表示写了归档文件。
///
/// 源数据已经不存在时只告警并返回 `false`——此时已经没有可丢的数据，不能因此让裁剪永久卡住。
fn archive_attachment(
    db: &Connection,
    archive_root: &Path,
    message_id: i64,
    file_id: &str,
    name: &str,
    archived_at: &str,
    archived_at_secs: i64,
) -> Result<bool> {
    let (expected_size, expected_sha256): (i64, Option<String>) = db
        .query_row(
            "SELECT size,disk_sha256 FROM online_files WHERE id=?1",
            [file_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .context("归档附件时找不到 online_files 行")?;
    let source_root = crate::online::files::root(db)?;
    let source = crate::online::files::file_path(&source_root, file_id)?;
    let relative = format!("files/{message_id}-{}", sanitize(name));
    let target = safe_path(archive_root, &relative)?;
    let parent = target.parent().context("归档文件路径缺少父目录")?;
    fs::create_dir_all(parent).with_context(|| format!("创建归档目录 {}", parent.display()))?;
    let staging = target.with_extension("partial");

    let staged = if source.is_file() {
        stage_from_file(&source, &staging)?
    } else {
        // 旧版分块附件：`disk_backed=0` 时数据只在 `online_file_chunks` 里。
        stage_from_chunks(db, file_id, &staging)?
    };
    if staged.size == 0 && expected_size != 0 {
        fs::remove_file(&staging).ok();
        anyhow::bail!("附件 {file_id} 源数据缺失（期望 {expected_size} 字节），保留活跃消息");
    }
    ensure!(
        staged.size == expected_size as u64,
        "附件 {file_id} 长度不一致：归档 {} 字节，数据库 {expected_size} 字节",
        staged.size
    );
    if let Some(expected) = &expected_sha256 {
        ensure!(
            &staged.sha256 == expected,
            "附件 {file_id} 摘要不一致：归档 {} 数据库 {expected}",
            staged.sha256
        );
    }
    commit_staged(&staging, &target, staged.size, &staged.sha256)?;
    db.execute(
        "INSERT OR REPLACE INTO file_archive
            (message_source_id,kind,source_ref,name,size,sha256,path,archived_at,archived_at_secs,
             archive_state)
         VALUES (?1,'file',?2,?3,?4,?5,?6,?7,?8,'ready')",
        params![
            message_id,
            file_id,
            name,
            staged.size as i64,
            staged.sha256,
            relative,
            archived_at,
            archived_at_secs
        ],
    )?;
    Ok(true)
}

/// 归档一条消息的图片。返回 `true` 表示写了归档文件。
fn archive_image(
    db: &Connection,
    archive_root: &Path,
    message_id: i64,
    reference: &str,
    archived_at: &str,
    archived_at_secs: i64,
) -> Result<bool> {
    let source_root = crate::online::files::root(db)?;
    let source = crate::online::files::image_path(&source_root, reference)?;
    if !source.is_file() {
        // 图片文件已经不在：没有可丢的数据，但要留痕，避免静默。
        eprintln!("归档图片 {reference} 时源文件缺失，仅归档消息行");
        return Ok(false);
    }
    let relative = format!("images/{message_id}-{}", sanitize(reference));
    let target = safe_path(archive_root, &relative)?;
    let parent = target.parent().context("归档图片路径缺少父目录")?;
    fs::create_dir_all(parent).with_context(|| format!("创建归档目录 {}", parent.display()))?;
    let staging = target.with_extension("partial");
    let staged = stage_from_file(&source, &staging)?;
    commit_staged(&staging, &target, staged.size, &staged.sha256)?;
    db.execute(
        "INSERT OR REPLACE INTO file_archive
            (message_source_id,kind,source_ref,name,size,sha256,path,archived_at,archived_at_secs,
             archive_state)
         VALUES (?1,'image',?2,?2,?3,?4,?5,?6,?7,'ready')",
        params![
            message_id,
            reference,
            staged.size as i64,
            staged.sha256,
            relative,
            archived_at,
            archived_at_secs
        ],
    )?;
    Ok(true)
}

/// 一次裁剪最多归档多少条消息。
///
/// 裁剪跑在发送请求的写事务里，必须有上界，否则升级后第一次裁剪会长时间持锁。
/// 超出的部分在后续发送中逐步追平。
const PRUNE_BATCH: i64 = 512;

/// 会话裁剪：保留最新 `keep` 条，其余先归档再删除。
///
/// 预算或磁盘余量不足时**不报错**，只返回 `skipped_bytes` 并保留活跃消息。
pub fn prune_conversation(
    db: &Connection,
    kind: &str,
    key: &str,
    keep: i64,
    config: &ArchiveConfig,
) -> Result<ArchiveStats> {
    ensure!(keep >= 0, "保留条数不能为负");
    // `persist_chat` 等调用点本身已经开着事务。在外面就自己开一个并提交，已经在里面就直接
    // 复用，否则 SQLite 会报 "cannot start a transaction within a transaction"。
    if db.is_autocommit() {
        let tx = db.unchecked_transaction()?;
        let stats = prune_in(&tx, kind, key, keep, config)?;
        tx.commit()?;
        Ok(stats)
    } else {
        prune_in(db, kind, key, keep, config)
    }
}

/// 在调用方的事务里执行裁剪。
///
/// 参数是 `&Connection` 而不是 `&Transaction`：`Transaction` 解引用成 `Connection`，
/// 所以已经持有事务的调用点能直接传进来，而不会因为再开一层事务被 SQLite 拒绝。
fn prune_in(
    db: &Connection,
    kind: &str,
    key: &str,
    keep: i64,
    config: &ArchiveConfig,
) -> Result<ArchiveStats> {
    // 一次取出有界批次，同时拿到正文字节数——不需要再拼 `IN (...)` 占位符，避免超出
    // SQLite 的变量上限让裁剪永久失败。
    let candidates: Vec<(i64, i64)> = {
        let mut statement = db.prepare(
            "SELECT id, length(CAST(content AS BLOB)) FROM chat_messages
             WHERE kind=?1 AND conversation_key=?2
               AND (kind='online_group' OR delivery_state<>'sent' OR recalled=1
                    OR EXISTS (SELECT 1 FROM server_mode WHERE mode='lan'))
               AND id NOT IN (
                   SELECT id FROM chat_messages WHERE kind=?1 AND conversation_key=?2
                   ORDER BY id DESC LIMIT ?3)
             ORDER BY id ASC LIMIT ?4",
        )?;
        statement
            .query_map(params![kind, key, keep, PRUNE_BATCH], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if candidates.is_empty() {
        return Ok(ArchiveStats::default());
    }

    let bytes: i64 = candidates.iter().map(|(_, size)| *size).sum();
    if ensure_capacity(db, bytes, config).is_err() {
        // 预算不足：本次不裁剪，活跃消息一条不动，等运维调大预算或清理归档。
        return Ok(ArchiveStats {
            skipped_bytes: bytes.max(0) as u64,
            ..ArchiveStats::default()
        });
    }

    let archived_at = now();
    let archived_at_secs = parse_rfc3339_secs(&archived_at).context("归档时间戳无法解析")?;
    let mut stats = ArchiveStats::default();
    let archive_root = root(db)?;
    for (id, _) in &candidates {
        // 先把附件和图片复制进归档目录。这一步失败会向上传播并回滚事务，活跃行原封不动。
        if let Some(file_id) = attachment_for(db, *id)? {
            let name: String = db.query_row(
                "SELECT name FROM online_files WHERE id=?1",
                [&file_id],
                |row| row.get(0),
            )?;
            if archive_attachment(
                db,
                &archive_root,
                *id,
                &file_id,
                &name,
                &archived_at,
                archived_at_secs,
            )? {
                stats.archived_files += 1;
            }
        }
        let reference: Option<String> = db
            .query_row(
                "SELECT online_image_ref FROM chat_messages WHERE id=?1",
                [*id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if let Some(reference) = reference
            && archive_image(
                db,
                &archive_root,
                *id,
                &reference,
                &archived_at,
                archived_at_secs,
            )?
        {
            stats.archived_files += 1;
        }
        if archive_message(db, *id, &archived_at)? {
            stats.archived_messages += 1;
        }
    }
    Ok(stats)
}

/// 查找某条消息对应的磁盘附件编号。没有附件时返回 `None`。
fn attachment_for(db: &Connection, message_id: i64) -> Result<Option<String>> {
    db.query_row(
        "SELECT id FROM online_files WHERE chat_id=?1 LIMIT 1",
        [message_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(Into::into)
}

/// 一次 TTL 清理的结果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveCleanupStats {
    pub deleted_messages: u64,
    /// 删除的归档文件登记行数。
    pub deleted_files: u64,
    /// 实际从磁盘删除的归档文件数（含回滚残留的孤儿）。
    pub deleted_files_on_disk: u64,
}

/// 每次清理最多处理的批次大小。有界批次保证清理不会长时间独占写锁。
const CLEANUP_BATCH: i64 = 100;

/// 按保留期清理归档数据，并回收归档目录里的孤儿文件。
///
/// `now` 是当前时间的 Unix 秒，测试可以传入固定值。
pub fn cleanup(
    db: &Connection,
    config: &ArchiveConfig,
    now_secs: i64,
) -> Result<ArchiveCleanupStats> {
    ensure!(config.retention_days >= 1, "归档保留天数须 >= 1");
    let cutoff_secs = now_secs.saturating_sub(i64::from(config.retention_days) * 86_400);
    let mut stats = ArchiveCleanupStats::default();
    let archive_root = root(db).ok();

    // 附件与图片：先删磁盘文件，再删登记行。时间戳是整数秒，索引可命中。
    let file_rows: Vec<(i64, String, String)> = {
        let mut statement = db.prepare(
            "SELECT message_source_id, kind, path FROM file_archive
             WHERE archive_state='ready' AND archived_at_secs<=?1
             ORDER BY archived_at_secs LIMIT ?2",
        )?;
        statement
            .query_map(params![cutoff_secs, CLEANUP_BATCH], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (source_id, kind, relative) in file_rows {
        if let Some(root) = archive_root.as_deref()
            && let Ok(path) = safe_path(root, &relative)
            && remove_archived_file(&path)?
        {
            stats.deleted_files_on_disk += 1;
        }
        db.execute(
            "DELETE FROM file_archive WHERE message_source_id=?1 AND kind=?2",
            params![source_id, kind],
        )?;
        stats.deleted_files += 1;
    }

    // 消息归档与文件归档分开清理，两者没有外键依赖。
    let message_ids: Vec<i64> = {
        let mut statement = db.prepare(
            "SELECT source_id FROM message_archive
             WHERE archive_state='ready' AND archived_at_secs<=?1
             ORDER BY archived_at_secs LIMIT ?2",
        )?;
        statement
            .query_map(params![cutoff_secs, CLEANUP_BATCH], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for source_id in message_ids {
        db.execute(
            "DELETE FROM message_archive WHERE source_id=?1",
            [source_id],
        )?;
        stats.deleted_messages += 1;
    }

    // 回收孤儿：事务回滚或崩溃留下的归档副本没有登记行，不清理会无限增长。
    if let Some(root) = archive_root.as_deref() {
        stats.deleted_files_on_disk += collect_orphans(db, root, CLEANUP_BATCH)?;
    }

    Ok(stats)
}

/// 删除归档目录里的一个文件；已经不存在视为成功。
fn remove_archived_file(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("删除归档文件 {}", path.display())),
    }
}

/// 清理归档目录里没有登记行的文件。每次最多 `limit` 个。
fn collect_orphans(db: &Connection, root: &Path, limit: i64) -> Result<u64> {
    if !root.try_exists()? {
        return Ok(0);
    }
    // 一分钟内的文件可能是正在写入的 `.partial`，跳过以免和归档操作抢文件。
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(60))
        .unwrap_or(std::time::UNIX_EPOCH);
    let mut removed = 0u64;
    for directory in ["files", "images"] {
        if removed as i64 >= limit {
            break;
        }
        let path = root.join(directory);
        if !path.try_exists()? {
            continue;
        }
        for entry in fs::read_dir(&path)? {
            if removed as i64 >= limit {
                break;
            }
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.ends_with(".partial") {
                continue;
            }
            if entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok())
                .is_some_and(|modified| modified > cutoff)
            {
                continue;
            }
            let relative = format!("{directory}/{name}");
            let registered: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM file_archive WHERE path=?1)",
                [&relative],
                |row| row.get(0),
            )?;
            if registered {
                continue;
            }
            if remove_archived_file(&entry.path())? {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// 把 RFC3339 时间解析成 Unix 秒。解析失败返回 `None`。
fn parse_rfc3339_secs(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|moment| moment.timestamp())
}

/// 归档时间戳，与消息时间同格式。
fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let db = Connection::open_in_memory().expect("内存库");
        db.execute_batch(
            "CREATE TABLE chat_messages(
                id INTEGER PRIMARY KEY, kind TEXT, conversation_key TEXT, room TEXT,
                message_id TEXT, sender_username TEXT, sender_code TEXT, target_code TEXT,
                content TEXT, crypto_json TEXT, delivery_state TEXT, created_at TEXT,
                recalled INTEGER DEFAULT 0, revision INTEGER DEFAULT 0, online_image BLOB,
                online_image_ref TEXT, online_image_size INTEGER, online_image_sha256 TEXT,
                online_file_size INTEGER NOT NULL DEFAULT 0,
                storage_counted INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE online_files(id TEXT PRIMARY KEY, chat_id INTEGER, name TEXT,
                size INTEGER NOT NULL DEFAULT 0, disk_sha256 TEXT);
             CREATE TABLE online_file_chunks(file_id TEXT, chunk_index INTEGER, data BLOB);
             CREATE TABLE storage_usage(scope TEXT, sender_code TEXT, used_bytes INTEGER);",
        )
        .expect("夹具表");
        migrate(&db).expect("建归档表");
        db
    }

    /// 建一个临时数据库文件，让归档目录真实存在。
    fn file_db(name: &str) -> (std::path::PathBuf, Connection) {
        let base =
            std::env::temp_dir().join(format!("lan-chat-archive-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).expect("临时目录");
        let path = base.join("chat.db");
        let db = Connection::open(&path).expect("文件库");
        db.execute_batch(
            "CREATE TABLE chat_messages(
                id INTEGER PRIMARY KEY, kind TEXT, conversation_key TEXT, room TEXT,
                message_id TEXT, sender_username TEXT, sender_code TEXT, target_code TEXT,
                content TEXT, crypto_json TEXT, delivery_state TEXT, created_at TEXT,
                recalled INTEGER DEFAULT 0, revision INTEGER DEFAULT 0, online_image BLOB,
                online_image_ref TEXT, online_image_size INTEGER, online_image_sha256 TEXT,
                online_file_size INTEGER NOT NULL DEFAULT 0,
                storage_counted INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE online_files(id TEXT PRIMARY KEY, chat_id INTEGER, name TEXT,
                size INTEGER NOT NULL DEFAULT 0, disk_sha256 TEXT);
             CREATE TABLE online_file_chunks(file_id TEXT, chunk_index INTEGER, data BLOB);
             CREATE TABLE server_mode(id INTEGER PRIMARY KEY, mode TEXT);",
        )
        .expect("夹具表");
        migrate(&db).expect("建归档表");
        (base, db)
    }

    #[test]
    fn archive_capacity_rejection_preserves_active_messages() -> Result<()> {
        let mut db = setup();
        db.execute_batch(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,created_at)
             VALUES (1,'private','peer','m1','a','hello','now')",
        )?;
        // 归档已用 900 字节，再归档 200 字节会超过 1024 预算。
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO file_archive(message_source_id,kind,source_ref,name,size,sha256,path,
                 archived_at,archived_at_secs)
             VALUES (99,'file','old','old.bin',900,'0','files/old.bin','now',0)",
            [],
        )?;
        let config = ArchiveConfig {
            budget_bytes: 1024,
            min_disk_free_bytes: 0,
            ..ArchiveConfig::default()
        };
        let rejected = ensure_capacity(&tx, 200, &config);
        assert!(rejected.is_err(), "预算不足必须拒绝");
        drop(tx);

        // 拒绝之后，活跃消息一条不少。
        let active: i64 =
            db.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(active, 1);
        Ok(())
    }

    #[test]
    fn capacity_accepts_within_budget() -> Result<()> {
        let mut db = setup();
        let config = ArchiveConfig {
            budget_bytes: 1024,
            min_disk_free_bytes: 0,
            ..ArchiveConfig::default()
        };
        let tx = db.transaction()?;
        // 已用 1000 字节，本次再加 24 字节，正好等于预算，必须接受。
        tx.execute(
            "INSERT INTO file_archive(message_source_id,kind,source_ref,name,size,sha256,path,
                 archived_at,archived_at_secs)
             VALUES (1,'file','a','a',1000,'0','files/a','now',0)",
            [],
        )?;
        ensure_capacity(&tx, 24, &config)?;
        // 再加 25 字节就越界，必须拒绝。
        assert!(ensure_capacity(&tx, 25, &config).is_err());
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn budget_shortfall_skips_pruning_without_failing() -> Result<()> {
        let (base, db) = file_db("budget-skip");
        for id in 1..=3 {
            db.execute(
                "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,
                     created_at,delivery_state)
                 VALUES (?1,'private','peer',?2,'a','hello','2026-01-01T00:00:00Z','delivered')",
                params![id, format!("m{id}")],
            )?;
        }
        // 预算 1 字节，任何归档都放不下：不报错，只是不裁剪。
        let config = ArchiveConfig {
            budget_bytes: 1,
            min_disk_free_bytes: 0,
            ..ArchiveConfig::default()
        };
        let stats = prune_conversation(&db, "private", "peer", 0, &config)?;
        assert_eq!(stats.archived_messages, 0);
        assert!(stats.skipped_bytes > 0);
        let active: i64 =
            db.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(active, 3, "预算不足时活跃消息一条不动，也不让发送失败");
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn archiving_moves_the_row_and_is_idempotent() -> Result<()> {
        let mut db = setup();
        db.execute_batch(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,
                 created_at,crypto_json,room,target_code)
             VALUES (7,'private','peer','m7','a','hello','2026-01-01T00:00:00Z','{\"k\":1}','room','peer')",
        )?;
        let tx = db.transaction()?;
        assert!(archive_message(&tx, 7, "2026-01-01T00:00:00Z")?);
        tx.commit()?;

        let active: i64 =
            db.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        let archived: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!((active, archived), (0, 1));

        // 加密信封与房间信息必须一起归档，否则 LAN 模式的归档行不可恢复。
        let (crypto, room_target): (Option<String>, String) = db.query_row(
            "SELECT crypto_json, room || '/' || target_code FROM message_archive WHERE source_id=7",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(crypto.as_deref(), Some("{\"k\":1}"));
        assert_eq!(room_target, "room/peer");

        // 再归档一次不会产生第二行（崩溃恢复路径）。
        let tx = db.transaction()?;
        assert!(!archive_message(&tx, 7, "2026-01-02T00:00:00Z")?);
        tx.commit()?;
        let archived: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!(archived, 1);
        Ok(())
    }

    #[test]
    fn attachment_is_copied_and_survives_rollback() -> Result<()> {
        let (base, mut db) = file_db("attach-rollback");
        let files_root = crate::online::files::root(&db)?;
        fs::create_dir_all(&files_root)?;
        let file_id = uuid::Uuid::new_v4();
        let stored = crate::online::files::file_path(&files_root, &file_id.to_string())?;
        fs::write(&stored, b"payload-bytes")?;
        let digest = file_sha256(&stored)?;
        db.execute(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,
                 created_at,delivery_state)
             VALUES (1,'private','peer','m1','a','[文件] a.bin','2026-01-01T00:00:00Z','delivered')",
            [],
        )?;
        db.execute(
            "INSERT INTO online_files(id,chat_id,name,size,disk_sha256) VALUES (?1,1,'a.bin',13,?2)",
            params![file_id.to_string(), digest],
        )?;

        // 归档成功但事务回滚：活跃行与源文件都必须还在。
        {
            let tx = db.transaction()?;
            prune_conversation(&tx, "private", "peer", 0, &ArchiveConfig::default())?;
            tx.rollback()?;
        }
        let active: i64 =
            db.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(active, 1, "回滚后活跃行仍在");
        assert!(stored.is_file(), "回滚后源文件仍在");

        // 提交后：归档行与归档文件都存在。
        {
            let tx = db.transaction()?;
            let stats = prune_conversation(&tx, "private", "peer", 0, &ArchiveConfig::default())?;
            assert_eq!(stats.archived_files, 1);
            tx.commit()?;
        }
        let (path, sha): (String, String) = db.query_row(
            "SELECT path,sha256 FROM file_archive WHERE message_source_id=1 AND kind='file'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let archived = safe_path(&root(&db)?, &path)?;
        assert_eq!(fs::read(&archived)?, b"payload-bytes");
        assert_eq!(sha, digest);
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn legacy_chunked_attachment_is_materialized() -> Result<()> {
        let (base, mut db) = file_db("attach-chunks");
        let file_id = uuid::Uuid::new_v4();
        db.execute(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,
                 created_at,delivery_state)
             VALUES (1,'private','peer','m1','a','[文件] a.bin','2026-01-01T00:00:00Z','delivered')",
            [],
        )?;
        db.execute(
            "INSERT INTO online_files(id,chat_id,name,size,disk_sha256) VALUES (?1,1,'a.bin',11,NULL)",
            [file_id.to_string()],
        )?;
        for (index, chunk) in [&b"abcde"[..], &b"fghij"[..], &b"k"[..]]
            .into_iter()
            .enumerate()
        {
            db.execute(
                "INSERT INTO online_file_chunks(file_id,chunk_index,data) VALUES (?1,?2,?3)",
                params![file_id.to_string(), index as i64, chunk],
            )?;
        }

        let tx = db.transaction()?;
        prune_conversation(&tx, "private", "peer", 0, &ArchiveConfig::default())?;
        tx.commit()?;

        let path: String = db.query_row(
            "SELECT path FROM file_archive WHERE message_source_id=1 AND kind='file'",
            [],
            |row| row.get(0),
        )?;
        let archived = safe_path(&root(&db)?, &path)?;
        assert_eq!(
            fs::read(&archived)?,
            b"abcdefghijk",
            "旧版分块附件必须完整归档"
        );
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn image_file_is_archived_with_the_message() -> Result<()> {
        let (base, mut db) = file_db("image");
        let files_root = crate::online::files::root(&db)?;
        fs::create_dir_all(&files_root)?;
        let reference = format!("image-{}", uuid::Uuid::new_v4());
        fs::write(
            crate::online::files::image_path(&files_root, &reference)?,
            b"png-bytes",
        )?;
        db.execute(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,
                 created_at,delivery_state,online_image_ref)
             VALUES (1,'private','peer','m1','a','[图片]','2026-01-01T00:00:00Z','delivered',?1)",
            [&reference],
        )?;

        let tx = db.transaction()?;
        let stats = prune_conversation(&tx, "private", "peer", 0, &ArchiveConfig::default())?;
        assert_eq!(stats.archived_files, 1);
        tx.commit()?;

        let path: String = db.query_row(
            "SELECT path FROM file_archive WHERE message_source_id=1 AND kind='image'",
            [],
            |row| row.get(0),
        )?;
        let archived = safe_path(&root(&db)?, &path)?;
        assert_eq!(fs::read(&archived)?, b"png-bytes", "图片必须随消息归档");
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn cleanup_removes_expired_archive_files_from_disk() -> Result<()> {
        let (base, db) = file_db("cleanup-files");
        let root = root(&db)?;
        fs::create_dir_all(root.join("files"))?;
        let archived = root.join("files/1-a.bin");
        fs::write(&archived, b"x")?;
        let now = chrono::Utc::now().timestamp();
        db.execute(
            "INSERT INTO file_archive(message_source_id,kind,source_ref,name,size,sha256,path,
                 archived_at,archived_at_secs)
             VALUES (1,'file','f','a.bin',1,'0','files/1-a.bin','2020-01-01T00:00:00Z',?1)",
            [now - 400 * 86_400i64],
        )?;
        let stats = cleanup(&db, &ArchiveConfig::default(), now)?;
        assert_eq!(stats.deleted_files, 1);
        assert_eq!(stats.deleted_files_on_disk, 1);
        assert!(!archived.exists(), "归档文件必须从磁盘删除，不能只删登记行");
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn cleanup_collects_orphans_left_by_rollback() -> Result<()> {
        let (base, db) = file_db("cleanup-orphan");
        let root = root(&db)?;
        fs::create_dir_all(root.join("files"))?;
        let orphan = root.join("files/9-stray.bin");
        fs::write(&orphan, b"stray")?;
        // 让文件的修改时间早于孤儿回收的一分钟保护窗口。
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let handle = fs::File::options().write(true).open(&orphan)?;
        handle.set_modified(old)?;
        drop(handle);

        let stats = cleanup(
            &db,
            &ArchiveConfig::default(),
            chrono::Utc::now().timestamp(),
        )?;
        assert_eq!(stats.deleted_files_on_disk, 1);
        assert!(!orphan.exists());
        fs::remove_dir_all(&base).ok();
        Ok(())
    }

    #[test]
    fn safe_path_rejects_traversal_and_absolute_paths() {
        let root = Path::new("/archive");
        assert!(safe_path(root, "files/a.bin").is_ok());
        assert!(safe_path(root, "../escape.bin").is_err());
        assert!(safe_path(root, "files/../../escape.bin").is_err());
        assert!(safe_path(root, "/etc/passwd").is_err());
        assert!(safe_path(root, "").is_err());
    }

    #[test]
    fn sanitize_keeps_filenames_flat() {
        assert_eq!(sanitize("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(sanitize("a b\\c.txt"), "a_b_c.txt");
        assert!(!sanitize("...").contains('/'));
    }

    #[test]
    fn used_bytes_counts_files_and_message_text() -> Result<()> {
        let db = setup();
        db.execute_batch(
            "INSERT INTO file_archive(message_source_id,kind,source_ref,name,size,sha256,path,
                 archived_at,archived_at_secs)
             VALUES (1,'file','a','a',100,'0','files/a','now',0),
                    (2,'file','b','b',250,'0','files/b','now',0);
             INSERT INTO message_archive(source_id,kind,conversation_key,message_id,sender_code,
                 content,created_at,archived_at,archived_at_secs)
             VALUES (3,'online_group','g','m3','alice','hello','now','now',0);",
        )?;
        // 附件 350 字节 + 正文 5 字节。
        assert_eq!(used_bytes(&db)?, 355);
        Ok(())
    }

    #[test]
    fn archive_ttl_boundary_keeps_recent_and_deletes_expired() -> Result<()> {
        let db = setup();
        let config = ArchiveConfig::default();
        let now = chrono::Utc::now().timestamp();
        let day = 86_400i64;
        // 保留期 365 天：364 天前的保留，365 与 366 天前的都过期。
        for (index, age_days) in [364i64, 365, 366].into_iter().enumerate() {
            let archived_secs = now - age_days * day;
            db.execute(
                "INSERT INTO message_archive
                    (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                     archived_at,archived_at_secs,archive_reason,archive_state)
                 VALUES (?1,'online_group','group-fixture',?2,'alice','message',
                         '2026-11-28T00:00:00Z',?3,?4,'conversation-limit','ready')",
                params![
                    index as i64 + 1,
                    format!("m-{index}"),
                    chrono::DateTime::from_timestamp(archived_secs, 0)
                        .expect("时间戳")
                        .to_rfc3339(),
                    archived_secs
                ],
            )?;
        }

        let stats = cleanup(&db, &config, now)?;
        assert_eq!(stats.deleted_messages, 2, "365 与 366 天前的行过期");
        let remaining: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!(remaining, 1, "364 天前的行仍在保留期内");
        Ok(())
    }

    #[test]
    fn cleanup_never_deletes_pending_archives() -> Result<()> {
        let db = setup();
        db.execute(
            "INSERT INTO message_archive
                (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                 archived_at,archived_at_secs,archive_state)
             VALUES (1,'online_group','g','m1','alice','x','2020-01-01T00:00:00Z',
                     '2020-01-01T00:00:00Z',0,'pending')",
            [],
        )?;
        let stats = cleanup(&db, &ArchiveConfig::default(), 4_102_444_800)?;
        assert_eq!(stats.deleted_messages, 0);
        Ok(())
    }

    #[test]
    fn cleanup_bounds_each_batch() -> Result<()> {
        let db = setup();
        for id in 0..(CLEANUP_BATCH * 2) {
            db.execute(
                "INSERT INTO message_archive
                    (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                     archived_at,archived_at_secs,archive_state)
                 VALUES (?1,'online_group','g',?2,'alice','x','2020-01-01T00:00:00Z',
                         '2020-01-01T00:00:00Z',0,'ready')",
                params![id, format!("m-{id}")],
            )?;
        }
        let stats = cleanup(&db, &ArchiveConfig::default(), 4_102_444_800)?;
        assert_eq!(
            stats.deleted_messages as i64, CLEANUP_BATCH,
            "单次清理有上界"
        );
        Ok(())
    }
}
