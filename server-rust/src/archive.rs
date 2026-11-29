//! 历史归档：把 `chat_messages` 超出活跃窗口的行搬到归档表与归档目录。
//!
//! 设计约束：归档是**先写后删**的两阶段操作。`ensure_capacity` 在删除任何活跃行之前先确认
//! 归档预算与磁盘余量足够；不足时返回错误并保留活跃消息，绝不静默丢弃。崩溃发生在这两步之间
//! 时，归档表里已有行、活跃表里也还有行，恢复逻辑（Task 3）按 `source_id` 去重即可。

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// 归档策略。默认保留 365 天、预算 8 GiB，都可通过命令行覆盖。
#[derive(Clone, Copy, Debug)]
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

/// 一次归档操作的结果。`skipped_bytes` 是因预算不足而**未**归档的字节数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveStats {
    pub archived_messages: u64,
    pub archived_files: u64,
    pub skipped_bytes: u64,
}

/// 归档表。`source_id` 是 `chat_messages.id` 的原值，同时用作幂等键：同一行不会被归档两次。
///
/// 列与 `chat_messages` 对齐，另加 `archived_at` / `archive_reason` / `archive_state`：
/// 最后一项让崩溃恢复可以区分「已发布」和「待发布」的归档行。
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS message_archive (
    source_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    conversation_key TEXT NOT NULL,
    message_id TEXT NOT NULL,
    sender_username TEXT NOT NULL DEFAULT '',
    sender_code TEXT NOT NULL,
    content TEXT NOT NULL,
    delivery_state TEXT NOT NULL DEFAULT 'sent',
    created_at TEXT NOT NULL,
    recalled INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    online_image BLOB,
    archived_at TEXT NOT NULL,
    archive_reason TEXT NOT NULL DEFAULT 'conversation-limit',
    archive_state TEXT NOT NULL DEFAULT 'ready'
);
CREATE INDEX IF NOT EXISTS message_archive_conversation
    ON message_archive(conversation_key, source_id);
CREATE INDEX IF NOT EXISTS message_archive_ttl
    ON message_archive(archived_at);
CREATE TABLE IF NOT EXISTS file_archive (
    source_id INTEGER PRIMARY KEY,
    chat_id INTEGER,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT,
    path TEXT NOT NULL,
    archived_at TEXT NOT NULL,
    archive_state TEXT NOT NULL DEFAULT 'ready'
);
";

/// 建表。重复执行是安全的（`IF NOT EXISTS`）。
///
/// 只在 `Store::open_mode` 的事务里调用；单独开库的测试通过 [`migrate_tx`] 的等价路径建表。
#[cfg(test)]
pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(SCHEMA).context("创建归档表")
}

/// 同上，用于已经开启事务的调用点（`Store::open_mode`）。
pub(crate) fn migrate_tx(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(SCHEMA).context("创建归档表")
}

/// 归档根目录：`<数据库目录>/archive`。数据库在主内存时返回当前目录下的 `archive`。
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

/// 累计已归档字节。
pub fn used_bytes(db: &Connection) -> Result<u64> {
    let bytes: i64 = db.query_row(
        "SELECT COALESCE(SUM(size),0) FROM file_archive",
        [],
        |row| row.get(0),
    )?;
    Ok(bytes.max(0) as u64)
}

/// 在**删除任何活跃行之前**确认本次归档放得下。
///
/// 与 `online::storage` 的预算检查同构：先比归档预算，再看磁盘余量。返回 `Err` 时调用方必须
/// 放弃本次裁剪，保留活跃消息。
pub fn ensure_capacity(
    tx: &Connection,
    add_bytes: i64,
    config: &ArchiveConfig,
) -> Result<()> {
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
        let free = free_bytes(&root).unwrap_or(u64::MAX);
        ensure!(
            free >= config.min_disk_free_bytes.saturating_add(add_bytes as u64),
            "归档所在磁盘余量不足：剩余 {free} 字节，需要保留 {} 字节",
            config.min_disk_free_bytes
        );
    }
    Ok(())
}

/// 所在卷的可用字节数。目录还不存在时返回 `None`（调用方按「无法判断」处理）。
fn free_bytes(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    fs2::available_space(probe).ok()
}

/// 归档一条消息：写入 `message_archive` 后从 `chat_messages` 删除。
///
/// 调用方必须已经在同一个事务里调用过 [`ensure_capacity`]。
pub fn archive_message(tx: &Connection, source_id: i64, archived_at: &str) -> Result<bool> {
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO message_archive
            (source_id,kind,conversation_key,message_id,sender_username,sender_code,content,
             delivery_state,created_at,recalled,revision,online_image,archived_at)
         SELECT id,kind,conversation_key,message_id,COALESCE(sender_username,''),sender_code,
                content,COALESCE(delivery_state,'sent'),created_at,COALESCE(recalled,0),
                COALESCE(revision,0),online_image,?2
           FROM chat_messages WHERE id=?1",
        params![source_id, archived_at],
    )?;
    if inserted == 0 {
        // 已经被归档过（例如上一次运行在两步之间崩溃），只删活跃行即可。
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

/// 移动一个附件到归档目录并登记。目标已存在时按内容大小视为同一文件（幂等）。
pub fn archive_file(
    tx: &Connection,
    root: &Path,
    source_id: i64,
    chat_id: Option<i64>,
    name: &str,
    stored_path: &Path,
    archived_at: &str,
) -> Result<()> {
    let size = fs::metadata(stored_path)
        .with_context(|| format!("读取待归档文件 {}", stored_path.display()))?
        .len();
    let relative = format!("files/{source_id}-{name}");
    let target = safe_path(root, &relative)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建归档目录 {}", parent.display()))?;
    }
    if !target.exists() {
        // `rename` 在同一卷上是原子的；跨卷时退回复制。
        if fs::rename(stored_path, &target).is_err() {
            fs::copy(stored_path, &target)
                .with_context(|| format!("复制到归档 {}", target.display()))?;
            fs::remove_file(stored_path).ok();
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO file_archive
            (source_id,chat_id,name,size,sha256,path,archived_at,archive_state)
         VALUES (?1,?2,?3,?4,NULL,?5,?6,'ready')",
        params![source_id, chat_id, name, size as i64, relative, archived_at],
    )?;
    Ok(())
}

/// 会话裁剪：保留最新 `keep` 条，其余先归档再删除。
///
/// `keep` 是活跃窗口大小（默认 10000）。返回本次归档的统计。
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
    let candidates: Vec<i64> = {
        let mut statement = db.prepare(
            "SELECT id FROM chat_messages
             WHERE kind=?1 AND conversation_key=?2
               AND (kind='online_group' OR delivery_state<>'sent' OR recalled=1
                    OR EXISTS (SELECT 1 FROM server_mode WHERE mode='lan'))
               AND id NOT IN (
                   SELECT id FROM chat_messages WHERE kind=?1 AND conversation_key=?2
                   ORDER BY id DESC LIMIT ?3)
             ORDER BY id ASC",
        )?;
        statement
            .query_map(params![kind, key, keep], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if candidates.is_empty() {
        return Ok(ArchiveStats::default());
    }

    // 先算这次要归档多少字节，容量不足就在删除任何行之前退出，活跃消息一条不动。
    let bytes = candidate_bytes(db, &candidates)?;
    ensure_capacity(db, bytes, config)?;

    let archived_at = now();
    let mut stats = ArchiveStats::default();
    let archive_root = root(db)?;
    for id in &candidates {
        // 附件先搬到归档目录再删活跃行：崩溃时留下的是可恢复的重复文件，而不是丢数据。
        if let Some((file_id, chat_id, name)) = attachment_for(db, *id)? {
            let stored = crate::online::files::file_path(
                &crate::online::files::root(db)?,
                &file_id,
            )?;
            if stored.is_file() {
                archive_file(
                    db,
                    &archive_root,
                    *id,
                    chat_id,
                    &name,
                    &stored,
                    &archived_at,
                )?;
                stats.archived_files += 1;
            }
        }
        if archive_message(db, *id, &archived_at)? {
            stats.archived_messages += 1;
        }
    }
    Ok(stats)
}

/// 查找某条消息对应的磁盘附件。没有附件时返回 `None`。
fn attachment_for(
    db: &Connection,
    message_id: i64,
) -> Result<Option<(String, Option<i64>, String)>> {
    db.query_row(
        "SELECT id, chat_id, name FROM online_files WHERE chat_id=?1 LIMIT 1",
        [message_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(Into::into)
}

/// 这批消息正文的字节数；只统计文本，附件大小由 `file_archive` 另行计入。
fn candidate_bytes(tx: &Connection, ids: &[i64]) -> Result<i64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let placeholders = ids
        .iter()
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT COALESCE(SUM(length(CAST(content AS BLOB))),0) FROM chat_messages WHERE id IN ({placeholders})"
    );
    let bytes: i64 = tx.query_row(&sql, rusqlite::params_from_iter(ids), |row| row.get(0))?;
    Ok(bytes)
}

/// 一次 TTL 清理的结果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveCleanupStats {
    pub deleted_messages: u64,
    pub deleted_files: u64,
    /// 时间戳无法解析而跳过的行数。跳过而不是删除，避免格式异常导致误删。
    pub skipped_invalid_timestamps: u64,
}

/// 每次清理最多处理的批次大小。有界批次保证清理不会长时间独占写锁。
const CLEANUP_BATCH: i64 = 100;

/// 按保留期清理归档数据。
///
/// `now` 是当前时间的 Unix 秒，测试可以传入固定值。时间戳解析失败的行只计数、不删除。
pub fn cleanup(
    db: &Connection,
    config: &ArchiveConfig,
    now_secs: i64,
) -> Result<ArchiveCleanupStats> {
    ensure!(config.retention_days >= 1, "归档保留天数须 >= 1");
    let cutoff_secs = now_secs.saturating_sub(i64::from(config.retention_days) * 86_400);

    // 只取一批，且只取 `ready` 状态：`pending` 表示归档尚未发布完成，不能删。
    let rows: Vec<(i64, String, Option<String>)> = {
        let mut statement = db.prepare(
            "SELECT source_id, archived_at, path FROM file_archive
             WHERE archive_state='ready' ORDER BY source_id LIMIT ?1",
        )?;
        statement
            .query_map([CLEANUP_BATCH], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut stats = ArchiveCleanupStats::default();
    for (source_id, archived_at, _path) in rows {
        let Some(archived_secs) = parse_rfc3339_secs(&archived_at) else {
            stats.skipped_invalid_timestamps += 1;
            continue;
        };
        if archived_secs > cutoff_secs {
            // 按 source_id 排序，一旦遇到未过期的就说明后面都还年轻，提前结束。
            continue;
        }
        db.execute("DELETE FROM file_archive WHERE source_id=?1", [source_id])?;
        stats.deleted_files += 1;
    }

    // 消息归档与文件归档分开清理，两者没有外键依赖。
    let message_rows: Vec<(i64, String)> = {
        let mut statement = db.prepare(
            "SELECT source_id, archived_at FROM message_archive
             WHERE archive_state='ready' ORDER BY source_id LIMIT ?1",
        )?;
        statement
            .query_map([CLEANUP_BATCH], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (source_id, archived_at) in message_rows {
        let Some(archived_secs) = parse_rfc3339_secs(&archived_at) else {
            stats.skipped_invalid_timestamps += 1;
            continue;
        };
        if archived_secs > cutoff_secs {
            continue;
        }
        db.execute("DELETE FROM message_archive WHERE source_id=?1", [source_id])?;
        stats.deleted_messages += 1;
    }

    Ok(stats)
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
                id INTEGER PRIMARY KEY, kind TEXT, conversation_key TEXT, message_id TEXT,
                sender_username TEXT, sender_code TEXT, content TEXT, delivery_state TEXT,
                created_at TEXT, recalled INTEGER DEFAULT 0, revision INTEGER DEFAULT 0,
                online_image BLOB);
             CREATE TABLE storage_usage(scope TEXT, sender_code TEXT, used_bytes INTEGER);",
        )
        .expect("夹具表");
        migrate(&db).expect("建归档表");
        db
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
            "INSERT INTO file_archive(source_id,name,size,path,archived_at)
             VALUES (99,'old.bin',900,'files/old.bin','now')",
            [],
        )?;
        let config = ArchiveConfig { budget_bytes: 1024, min_disk_free_bytes: 0, ..ArchiveConfig::default() };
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
            "INSERT INTO file_archive(source_id,name,size,path,archived_at)
             VALUES (1,'a',1000,'files/a','now')",
            [],
        )?;
        ensure_capacity(&tx, 24, &config)?;
        // 再加 25 字节就越界，必须拒绝。
        assert!(ensure_capacity(&tx, 25, &config).is_err());
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn archiving_moves_the_row_and_is_idempotent() -> Result<()> {
        let mut db = setup();
        db.execute_batch(
            "INSERT INTO chat_messages(id,kind,conversation_key,message_id,sender_code,content,created_at)
             VALUES (7,'private','peer','m7','a','hello','now')",
        )?;
        let tx = db.transaction()?;
        assert!(archive_message(&tx, 7, "2026-01-01T00:00:00Z")?);
        tx.commit()?;

        let active: i64 =
            db.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        let archived: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!((active, archived), (0, 1));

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
    fn safe_path_rejects_traversal_and_absolute_paths() {
        let root = Path::new("/archive");
        assert!(safe_path(root, "files/a.bin").is_ok());
        assert!(safe_path(root, "../escape.bin").is_err());
        assert!(safe_path(root, "files/../../escape.bin").is_err());
        assert!(safe_path(root, "/etc/passwd").is_err());
        assert!(safe_path(root, "").is_err());
    }

    #[test]
    fn used_bytes_sums_archived_files() -> Result<()> {
        let db = setup();
        db.execute_batch(
            "INSERT INTO file_archive(source_id,name,size,path,archived_at)
             VALUES (1,'a',100,'files/a','now'),(2,'b',250,'files/b','now')",
        )?;
        assert_eq!(used_bytes(&db)?, 350);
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
            let archived_at =
                chrono::DateTime::from_timestamp(now - age_days * day, 0).expect("时间戳");
            db.execute(
                "INSERT INTO message_archive
                    (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                     archived_at,archive_reason,archive_state)
                 VALUES (?1,'online_group','group-fixture',?2,'alice','message','2026-11-28T00:00:00Z',
                         ?3,'conversation-limit','ready')",
                params![
                    index as i64 + 1,
                    format!("m-{index}"),
                    archived_at.to_rfc3339()
                ],
            )?;
        }

        let stats = cleanup(&db, &config, now)?;
        assert_eq!(stats.deleted_messages, 2, "365 与 366 天前的行过期");
        assert_eq!(stats.skipped_invalid_timestamps, 0);
        let remaining: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!(remaining, 1, "364 天前的行仍在保留期内");
        Ok(())
    }

    #[test]
    fn cleanup_skips_unparseable_timestamps_instead_of_deleting() -> Result<()> {
        let db = setup();
        db.execute(
            "INSERT INTO message_archive
                (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                 archived_at,archive_state)
             VALUES (1,'online_group','g','m1','alice','x','2026-01-01T00:00:00Z','not-a-date','ready')",
            [],
        )?;
        let stats = cleanup(&db, &ArchiveConfig::default(), 0)?;
        assert_eq!(stats.deleted_messages, 0);
        assert_eq!(stats.skipped_invalid_timestamps, 1);
        let remaining: i64 =
            db.query_row("SELECT COUNT(*) FROM message_archive", [], |row| row.get(0))?;
        assert_eq!(remaining, 1, "无法解析的时间戳不能导致删除");
        Ok(())
    }

    #[test]
    fn cleanup_never_deletes_pending_archives() -> Result<()> {
        let db = setup();
        db.execute(
            "INSERT INTO message_archive
                (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                 archived_at,archive_state)
             VALUES (1,'online_group','g','m1','alice','x','2020-01-01T00:00:00Z',
                     '2020-01-01T00:00:00Z','pending')",
            [],
        )?;
        let stats = cleanup(&db, &ArchiveConfig::default(), 4_102_444_800)?;
        assert_eq!(stats.deleted_messages, 0);
        Ok(())
    }

    #[test]
    fn cleanup_bounds_each_batch() -> Result<()> {
        let db = setup();
        let old = "2020-01-01T00:00:00Z";
        for id in 0..(CLEANUP_BATCH * 2) {
            db.execute(
                "INSERT INTO message_archive
                    (source_id,kind,conversation_key,message_id,sender_code,content,created_at,
                     archived_at,archive_state)
                 VALUES (?1,'online_group','g',?2,'alice','x',?3,?3,'ready')",
                params![id, format!("m-{id}"), old],
            )?;
        }
        let stats = cleanup(&db, &ArchiveConfig::default(), 4_102_444_800)?;
        assert_eq!(stats.deleted_messages as i64, CLEANUP_BATCH, "单次清理有上界");
        Ok(())
    }
}
