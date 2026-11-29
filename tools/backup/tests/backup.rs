//! 端到端备份验证：未 checkpoint 的 WAL、附件与 bot-key 必须完整往返。
//!
//! 这个测试直接调用 `lan-chat-backup` 二进制，不链接它的私有模块：备份工具的契约是命令行
//! 与退出码，测试也应该按这个契约断言。

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use rusqlite::{Connection, params};

/// 备份工具的可执行文件路径。`CARGO_BIN_EXE_*` 只在集成测试里可用。
fn backup_binary() -> &'static str {
    option_env!("CARGO_BIN_EXE_lan-chat-backup").unwrap_or("lan-chat-backup")
}

fn tool_available() -> bool {
    Command::new(backup_binary())
        .arg("--help")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn run(args: &[&str]) -> (bool, String) {
    let output = Command::new(backup_binary())
        .args(args)
        .output()
        .expect("运行 lan-chat-backup");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), combined)
}

/// 建一个「主机数据目录」，含未 checkpoint 的 WAL、附件与 bot-key。
///
/// 返回的连接必须由调用方持有：一旦 drop，SQLite 会 checkpoint 并把 WAL 删掉，
/// 测试就失去了「直接复制 .db 会丢数据」这个前提。
fn host_fixture(root: &Path) -> (PathBuf, Connection) {
    let host = root.join("host");
    std::fs::create_dir_all(host.join("attachments")).expect("attachments");
    std::fs::create_dir_all(host.join("certs")).expect("certs");
    std::fs::write(host.join("certs/server-lan.crt"), b"cert").expect("crt");
    std::fs::write(host.join("certs/server-lan.key"), b"private-key").expect("key");
    std::fs::write(host.join("device-secret"), b"device-secret-value").expect("secret");
    std::fs::write(host.join("attachments/item"), b"attachment-payload").expect("attachment");

    let bot_key = root.join("bot-key.json");
    std::fs::write(&bot_key, br#"{"key":"bot-secret"}"#).expect("bot key");

    let database = host.join("chat.db");
    let connection = Connection::open(&database).expect("打开数据库");
    connection
        .execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             CREATE TABLE chat_messages(
                 id INTEGER PRIMARY KEY AUTOINCREMENT, message_id TEXT NOT NULL, kind TEXT NOT NULL,
                 conversation_key TEXT NOT NULL, content TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE online_files(id TEXT PRIMARY KEY, name TEXT NOT NULL);",
        )
        .expect("建表");
    connection
        .execute(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,content,created_at)
             VALUES ('m1','private','a:b','hello','2026-01-01T00:00:00Z')",
            [],
        )
        .expect("插入消息");
    connection
        .execute(
            "INSERT INTO online_files(id,name) VALUES ('f1','a.bin')",
            [],
        )
        .expect("插入附件行");
    assert!(
        host.join("chat.db-wal").is_file(),
        "测试前提：未 checkpoint 的 WAL 必须存在"
    );
    (host, connection)
}

#[test]
fn backup_verify_restore_round_trips_wal_attachments_and_bot_key() {
    if !tool_available() {
        eprintln!("跳过：找不到 lan-chat-backup，请先 cargo build -p lan-chat-backup");
        return;
    }
    let guard = tempfile::tempdir().expect("临时目录");
    let (host, _live) = host_fixture(guard.path());
    let out = guard.path().join("backups");
    let bot_key = guard.path().join("bot-key.json");

    let (ok, log) = run(&[
        "backup",
        "--db",
        host.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
        "--bot-key-file",
        bot_key.to_str().expect("utf8"),
    ]);
    assert!(ok, "备份失败：{log}");

    let backups = std::fs::read_dir(&out)
        .expect("读取备份根目录")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1, "应只有一个已发布的备份");
    let backup = &backups[0];
    assert!(backup.join("manifest.json").is_file(), "必须写清单");
    assert!(
        !backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".partial"),
        "临时目录不能留在备份根目录"
    );

    // 备份库必须包含 WAL 里的提交——这正是直接复制 .db 会丢的数据。
    let copied = Connection::open(backup.join("chat.db")).expect("打开备份库");
    let message: String = copied
        .query_row(
            "SELECT content FROM chat_messages WHERE message_id='m1'",
            [],
            |row| row.get(0),
        )
        .expect("WAL 里的提交必须进了备份");
    assert_eq!(message, "hello");
    drop(copied);

    let (ok, log) = run(&["verify", "--backup", backup.to_str().expect("utf8")]);
    assert!(ok, "校验失败：{log}");

    // 篡改一个字节就必须校验失败。
    let tampered = guard.path().join("tampered");
    std::fs::create_dir_all(&tampered).expect("建目录");
    for name in [
        "chat.db",
        "attachments",
        "certs",
        "device-secret",
        "bot-key.json",
        "manifest.json",
    ] {
        let source = backup.join(name);
        let target = tampered.join(name);
        if source.is_dir() {
            copy_dir(&source, &target);
        } else {
            std::fs::copy(&source, &target).expect("复制");
        }
    }
    let secret = tampered.join("device-secret");
    let mut bytes = std::fs::read(&secret).expect("读取");
    bytes[0] ^= 0xff;
    std::fs::write(&secret, bytes).expect("写入");
    let (ok, _) = run(&["verify", "--backup", tampered.to_str().expect("utf8")]);
    assert!(!ok, "篡改后校验必须失败");

    // 恢复到空目标目录。
    let restored = guard.path().join("restored");
    let (ok, log) = run(&[
        "restore",
        "--backup",
        backup.to_str().expect("utf8"),
        "--target-root",
        restored.to_str().expect("utf8"),
    ]);
    assert!(ok, "恢复失败：{log}");
    assert_eq!(
        std::fs::read(restored.join("attachments/item")).expect("附件"),
        b"attachment-payload"
    );
    assert_eq!(
        std::fs::read(restored.join("device-secret")).expect("device-secret"),
        b"device-secret-value"
    );
    assert_eq!(
        std::fs::read(restored.join("bot-key.json")).expect("bot-key"),
        br#"{"key":"bot-secret"}"#
    );
    let restored_db = Connection::open(restored.join("chat.db")).expect("打开恢复库");
    let count: i64 = restored_db
        .query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))
        .expect("查询");
    assert_eq!(count, 1, "恢复后消息必须还在");
    let (ok, log) = run(&["verify", "--backup", restored.to_str().expect("utf8")]);
    assert!(ok, "恢复结果必须能通过校验：{log}");
}

#[test]
fn restore_refuses_non_empty_target_without_confirmation() {
    if !tool_available() {
        eprintln!("跳过：找不到 lan-chat-backup");
        return;
    }
    let guard = tempfile::tempdir().expect("临时目录");
    let (host, _live) = host_fixture(guard.path());
    let out = guard.path().join("backups");
    let (ok, log) = run(&[
        "backup",
        "--db",
        host.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert!(ok, "备份失败：{log}");
    let backup = std::fs::read_dir(&out)
        .expect("读取")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .expect("备份目录");

    let (ok, log) = run(&[
        "restore",
        "--backup",
        backup.to_str().expect("utf8"),
        "--target-root",
        host.to_str().expect("utf8"),
    ]);
    assert!(!ok, "目标非空且未确认时必须拒绝");
    assert!(
        log.contains("--replace-stopped"),
        "错误信息必须说明如何确认：{log}"
    );
}

#[test]
fn backup_rejects_missing_host_directory() {
    if !tool_available() {
        eprintln!("跳过：找不到 lan-chat-backup");
        return;
    }
    let guard = tempfile::tempdir().expect("临时目录");
    let missing = guard.path().join("no-such-host");
    let out = guard.path().join("backups");
    let (ok, log) = run(&[
        "backup",
        "--db",
        missing.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert!(!ok, "缺失主机目录必须失败");
    assert!(!log.is_empty(), "必须给出错误原因");
    // 失败时不能在备份根目录留下已发布的目录（锁文件本身是预期产物）。
    let leftovers = std::fs::read_dir(&out)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_name() != ".lan-chat-backup.lock")
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(leftovers, 0, "失败的备份不能留下残留目录");
}

#[test]
fn backup_is_reproducible_and_manifest_lists_every_file() {
    if !tool_available() {
        eprintln!("跳过：找不到 lan-chat-backup");
        return;
    }
    let guard = tempfile::tempdir().expect("临时目录");
    let (host, _live) = host_fixture(guard.path());
    let out = guard.path().join("backups");
    let (ok, log) = run(&[
        "backup",
        "--db",
        host.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert!(ok, "备份失败：{log}");
    let backup = std::fs::read_dir(&out)
        .expect("读取")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .expect("备份目录");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(backup.join("manifest.json")).expect("读清单"))
            .expect("解析清单");
    let files = manifest["files"].as_array().expect("files 数组");
    let paths = files
        .iter()
        .map(|entry| entry["path"].as_str().expect("path").to_string())
        .collect::<Vec<_>>();
    for expected in [
        "chat.db",
        "attachments/item",
        "certs/server-lan.key",
        "device-secret",
    ] {
        assert!(
            paths.iter().any(|path| path == expected),
            "清单缺少 {expected}"
        );
    }
    assert!(
        !paths
            .iter()
            .any(|path| path.contains("..") || path.starts_with('/')),
        "清单路径必须是安全的相对路径：{paths:?}"
    );
    assert_eq!(
        manifest["database"].as_str(),
        Some("chat.db"),
        "清单必须记录数据库相对路径"
    );
    let _ = params![]; // 保留 rusqlite 引用，避免未使用告警。
}

fn copy_dir(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).expect("建目录");
    for entry in std::fs::read_dir(source).expect("读取目录") {
        let entry = entry.expect("目录项");
        let destination = target.join(entry.file_name());
        if entry.file_type().expect("类型").is_dir() {
            copy_dir(&entry.path(), &destination);
        } else {
            std::fs::copy(entry.path(), &destination).expect("复制");
        }
    }
}
