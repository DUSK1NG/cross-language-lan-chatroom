//! `lan-chat-backup`：LAN Chat 主机的在线备份、独立验证与恢复。
//!
//! 三个子命令各自保证一条不变式：
//!
//! | 子命令 | 不变式 |
//! | --- | --- |
//! | `backup` | 只有在备份目录**完整校验通过**后才原子发布；失败时目标目录不可见。 |
//! | `verify` | 只读；任何大小、摘要、路径或数据库完整性异常都以非零退出。 |
//! | `restore` | 目标非空时必须显式 `--replace-stopped`；先写 `.restore-partial-*`，校验后再替换。 |
//!
//! 备份数据库时用 SQLite 的在线备份 API，而不是复制 `chat.db` 文件：服务运行时 WAL 里可能
//! 还有未 checkpoint 的提交，直接复制会得到不一致的快照。

mod layout;
mod lock;
mod manifest;

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use rusqlite::{Connection, OpenFlags, backup::Backup};

#[derive(Parser)]
#[command(name = "lan-chat-backup", about = "LAN Chat 主机备份、验证与恢复")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 在线备份主机数据目录
    Backup {
        /// 主机数据目录（含 chat.db、attachments/、certs/、device-secret）
        #[arg(long)]
        db: PathBuf,
        /// 备份根目录；每次备份在它下面创建一个带时间戳的子目录
        #[arg(long)]
        out: PathBuf,
        /// 可选的 bot-key 文件
        #[arg(long)]
        bot_key_file: Option<PathBuf>,
        /// 只保留最近多少次备份；省略时保留全部
        #[arg(long)]
        keep: Option<usize>,
    },
    /// 校验备份完整性
    Verify {
        /// 备份目录（含 manifest.json）
        #[arg(long)]
        backup: PathBuf,
    },
    /// 从备份恢复
    Restore {
        /// 备份目录（含 manifest.json）
        #[arg(long)]
        backup: PathBuf,
        /// 恢复目标的数据目录
        #[arg(long)]
        target_root: PathBuf,
        /// 目标已存在数据时确认替换；先停住服务再使用
        #[arg(long)]
        replace_stopped: bool,
        /// 丢弃现有数据而不是改名保留（默认保留为 `<name>.previous-<时间>`）
        #[arg(long)]
        discard_previous: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Backup {
            db,
            out,
            bot_key_file,
            keep,
        } => backup(&db, &out, bot_key_file.as_deref(), keep),
        Command::Verify { backup } => verify(&backup),
        Command::Restore {
            backup,
            target_root,
            replace_stopped,
            discard_previous,
        } => restore(&backup, &target_root, replace_stopped, discard_previous),
    }
}

fn backup(host: &Path, out: &Path, bot_key_file: Option<&Path>, keep: Option<usize>) -> Result<()> {
    // 锁放在备份根目录：恢复会整体替换主机数据目录，锁不能跟着被换掉。
    let _lock = lock::BackupLock::acquire(out)?;
    let sources = layout::sources(host, bot_key_file)?;
    let staging = layout::temp_directory(out)?;
    // 失败时删掉临时目录，不让半成品留在备份根目录里。
    let result = write_backup(&sources, &staging, host);
    if result.is_err() {
        fs::remove_dir_all(&staging).ok();
    }
    result?;

    let manifest = manifest::Manifest::create(&staging)?;
    manifest.write_atomic(&staging)?;
    manifest.verify(&staging).context("备份自检失败")?;

    let published = out.join(timestamp());
    ensure!(
        !published.exists(),
        "备份目录已存在，拒绝覆盖：{}",
        published.display()
    );
    fs::rename(&staging, &published)
        .with_context(|| format!("发布备份到 {}", published.display()))?;
    println!("备份完成：{}", published.display());
    println!(
        "文件 {} 个，共 {} 字节",
        manifest.files.len(),
        manifest.files.iter().map(|entry| entry.size).sum::<u64>()
    );
    if let Some(keep) = keep {
        prune_old_backups(out, keep)?;
    }
    Ok(())
}

/// 按保留次数清理旧备份。
///
/// 只删目录名符合本工具时间戳格式、且能通过清单校验的备份；最新一份永远保留。
///
/// 保留名额只按**可删除**的备份计算：较新的无效备份或非时间戳目录不能占掉名额，
/// 否则 `--keep 1` 会把唯一有效的那份删掉。
fn prune_old_backups(out: &Path, keep: usize) -> Result<()> {
    ensure!(keep >= 1, "--keep 必须 >= 1，否则会删掉刚做的备份");
    let mut backups = lock::list_backups(out)?;
    if backups.len() <= keep {
        return Ok(());
    }
    // 目录名是固定格式的时间戳，字典序即时间序。
    backups.sort();

    // 先筛出「确实可以删」的候选，再按名额裁剪。
    let mut deletable = Vec::new();
    for path in &backups {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        if !is_timestamp_name(&name) {
            eprintln!("跳过不是本工具生成的备份目录：{}", path.display());
            continue;
        }
        if manifest::Manifest::read(path)
            .and_then(|manifest| manifest.verify(path))
            .is_err()
        {
            eprintln!("跳过校验失败的旧备份（请人工确认）：{}", path.display());
            continue;
        }
        deletable.push(path.clone());
    }
    if deletable.len() <= keep {
        return Ok(());
    }
    let removable = deletable.len() - keep;
    for path in deletable.into_iter().take(removable) {
        fs::remove_dir_all(&path).with_context(|| format!("删除旧备份 {}", path.display()))?;
        println!("已删除旧备份：{}", path.display());
    }
    Ok(())
}

/// `2026-11-29T10-20-30Z` 形状。
fn is_timestamp_name(name: &str) -> bool {
    name.len() == 20
        && name.as_bytes()[4] == b'-'
        && name.as_bytes()[7] == b'-'
        && name.as_bytes()[10] == b'T'
        && name.as_bytes()[13] == b'-'
        && name.as_bytes()[16] == b'-'
        && name.ends_with('Z')
        && name.bytes().enumerate().all(|(index, byte)| {
            matches!(index, 4 | 7 | 10 | 13 | 16 | 19) || byte.is_ascii_digit()
        })
}

fn write_backup(sources: &layout::Sources, root: &Path, host: &Path) -> Result<()> {
    // 顺序很重要：**先取数据库快照，再复制文件树**。
    //
    // 反过来的话，两步之间提交的附件会出现在数据库快照里，却不在备份的文件树中——
    // 备份、验证、恢复全部成功，恢复后却缺文件。
    let source = Connection::open_with_flags(
        host.join(layout::DATABASE),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .context("以只读方式打开源数据库")?;
    source.busy_timeout(Duration::from_secs(10))?;
    let target_path = root.join(layout::DATABASE);
    let mut target = Connection::open(&target_path).context("创建备份数据库")?;
    {
        let backup = Backup::new(&source, &mut target).context("启动在线备份")?;
        backup
            .run_to_completion(32, Duration::from_millis(10), None)
            .context("执行在线备份")?;
    }
    // checkpoint 后备份库里不应残留 WAL 内容，恢复时直接可用。
    let _ = target.pragma_update(None, "journal_mode", "DELETE");
    target
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .ok();
    drop(target);
    drop(source);

    // 快照已落盘，现在复制目录树。`layout::stage` 会覆盖 `chat.db`，所以先把快照挪开。
    let snapshot = root.join(".snapshot-chat.db");
    fs::rename(&target_path, &snapshot).context("暂存数据库快照")?;
    let staged = layout::stage(sources, root);
    // 无论 stage 成败都放回快照，避免留下半成品。
    fs::rename(&snapshot, &target_path).context("放回数据库快照")?;
    staged?;
    // 复制过来的 -wal/-shm 已经被在线备份取代，删掉以免恢复时与新库不匹配。
    for name in ["chat.db-wal", "chat.db-shm"] {
        fs::remove_file(root.join(name)).ok();
    }
    Ok(())
}

fn verify(backup_dir: &Path) -> Result<()> {
    ensure!(
        backup_dir.is_dir(),
        "备份目录不存在：{}",
        backup_dir.display()
    );
    let manifest = manifest::Manifest::read(backup_dir)?;
    manifest.verify(backup_dir).context("备份文件校验失败")?;

    let database = manifest::safe_relative_path(backup_dir, &manifest.database)?;
    verify_database(&database)?;
    println!(
        "校验通过：{} 个文件，数据库完整，外键无违规",
        manifest.files.len()
    );
    Ok(())
}

/// 确认一个 SQLite 文件真的可用：`integrity_check` 通过、没有外键违规。
fn verify_database(database: &Path) -> Result<()> {
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("打开备份数据库 {}", database.display()))?;
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .context("执行 integrity_check")?;
    ensure!(integrity == "ok", "备份数据库完整性检查失败：{integrity}");
    let violations: i64 = {
        let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
        let mut rows = statement.query([])?;
        let mut count = 0i64;
        while rows.next()?.is_some() {
            count += 1;
        }
        count
    };
    ensure!(violations == 0, "备份数据库存在 {violations} 处外键违规");
    Ok(())
}

fn restore(
    backup_dir: &Path,
    target_root: &Path,
    replace_stopped: bool,
    discard_previous: bool,
) -> Result<()> {
    let manifest = manifest::Manifest::read(backup_dir)?;
    manifest.verify(backup_dir).context("恢复前校验备份失败")?;
    // 清单自洽不代表布局可用：必须确认 `database` 就是 `chat.db`，且暂存库能通过
    // `integrity_check` / `foreign_key_check`。否则一份自洽但无用的清单也能替换正常目标。
    ensure!(
        manifest.database == layout::DATABASE,
        "备份清单的 database 必须是 {}，实际为 {}",
        layout::DATABASE,
        manifest.database
    );
    let source_database = manifest::safe_relative_path(backup_dir, &manifest.database)?;
    verify_database(&source_database).context("恢复前数据库校验失败")?;

    let target = target_root.to_path_buf();
    if target.exists() {
        let empty = fs::read_dir(&target)
            .with_context(|| format!("读取目标目录 {}", target.display()))?
            .next()
            .is_none();
        if !empty {
            ensure!(
                replace_stopped,
                "目标目录非空：{}；确认服务已停止后加 --replace-stopped",
                target.display()
            );
            ensure_service_stopped(&target)?;
        }
    }

    // 锁放在目标目录的父目录里：目标本身会被整体替换。
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&parent)?;
    let _lock = lock::BackupLock::acquire(&parent)?;

    // 拿锁之后重新检查：目标可能在暂存期间由空变为非空。
    if target.exists() && !replace_stopped {
        let empty = fs::read_dir(&target)
            .with_context(|| format!("读取目标目录 {}", target.display()))?
            .next()
            .is_none();
        ensure!(
            empty,
            "目标目录在恢复过程中变为非空：{}；确认服务已停止后加 --replace-stopped",
            target.display()
        );
    }

    let staging = parent.join(format!(
        "{}{}",
        layout::RESTORE_PREFIX,
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&staging)?;
    let result = (|| -> Result<()> {
        for entry in &manifest.files {
            let source = manifest::safe_relative_path(backup_dir, &entry.path)?;
            let destination = manifest::safe_relative_path(&staging, &entry.path)?;
            if let Some(directory) = destination.parent() {
                fs::create_dir_all(directory)
                    .with_context(|| format!("创建 {}", directory.display()))?;
            }
            fs::copy(&source, &destination)
                .with_context(|| format!("恢复 {} -> {}", entry.path, destination.display()))?;
        }
        // 恢复出来的文件必须与清单逐字节一致，否则不替换目标。
        let restored = manifest.clone();
        restored.verify(&staging).context("恢复暂存校验失败")?;
        // 暂存库也要真的能打开：不能只信字节一致。
        verify_database(&manifest::safe_relative_path(&staging, &manifest.database)?)
            .context("恢复暂存数据库校验失败")?;
        // 清单本身也写进目标目录：恢复结果应当是一个可再次 `verify` 的完整备份。
        restored.write_atomic(&staging)?;

        if target.exists() {
            if discard_previous {
                fs::remove_dir_all(&target)
                    .with_context(|| format!("删除旧数据 {}", target.display()))?;
            } else {
                let previous = parent.join(format!(
                    "{}.previous-{}",
                    target
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("host"),
                    timestamp_compact()
                ));
                fs::rename(&target, &previous).with_context(|| {
                    format!("保留旧数据 {} -> {}", target.display(), previous.display())
                })?;
                println!("旧数据已保留：{}", previous.display());
            }
        }
        fs::rename(&staging, &target)
            .with_context(|| format!("发布恢复结果到 {}", target.display()))?;
        Ok(())
    })();
    if result.is_err() {
        fs::remove_dir_all(&staging).ok();
    }
    result?;
    println!("恢复完成：{}", target.display());
    println!(
        "请先运行 `lan-chat-backup verify --backup {}` 确认，再启动服务",
        target.display()
    );
    Ok(())
}

/// 用 SQLite 排他锁探测服务是否仍在写数据库。
///
/// 服务端没有独立的实例锁文件，但运行中的进程会持有数据库连接；能在写模式下拿到排他锁
/// 就说明没有别的写入者。只读挂载或权限不足会返回错误，让用户明确处理。
fn ensure_service_stopped(target: &Path) -> Result<()> {
    let database = target.join(layout::DATABASE);
    if !database.is_file() {
        return Ok(());
    }
    let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| {
            format!(
                "无法以读写方式打开 {}；请确认服务已停止且当前用户有权限",
                database.display()
            )
        })?;
    connection
        .busy_timeout(Duration::from_secs(1))
        .context("设置忙等超时")?;
    // 拿到并立即释放排他锁：失败说明还有连接在写，服务没停。
    match connection.execute_batch("BEGIN EXCLUSIVE; COMMIT;") {
        Ok(()) => Ok(()),
        Err(error) => bail!(
            "数据库仍被其它进程占用（{}）；请先停止 LAN Chat 服务再恢复",
            error
        ),
    }
}

fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let rem = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}-{:02}-{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn timestamp_compact() -> String {
    timestamp().replace([':', '-'], "")
}

/// Howard Hinnant 的 `civil_from_days`：把 Unix 天数转成公历年月日。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_match_known_values() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }

    #[test]
    fn timestamp_is_filesystem_safe() {
        let value = timestamp();
        assert_eq!(value.len(), 20, "{value}");
        assert!(!value.contains(':'), "时间戳不能包含冒号");
    }
}
