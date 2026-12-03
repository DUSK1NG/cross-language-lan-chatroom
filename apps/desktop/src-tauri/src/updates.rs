use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use lan_chat_client_core::Client;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Url, async_runtime::Mutex};
use tauri_plugin_updater::{Update, UpdaterExt};

use mirror::{Prefix, Source};

mod mirror;
mod statement;

const EDITION: &str = if cfg!(feature = "online") {
    "online"
} else {
    "lan"
};
const TARGET: &str = if cfg!(feature = "online") {
    "windows-x86_64-online"
} else {
    "windows-x86_64-lan"
};
const INSTALLER: &str = if cfg!(feature = "online") {
    "LANChat-Online-Setup-x64.exe"
} else {
    "LANChat-Setup-x64.exe"
};
const ZIP: &str = if cfg!(feature = "online") {
    "LANChat-Online-Windows-x64.zip"
} else {
    "LANChat-Desktop-Windows-x64.zip"
};
const CHANNEL: &str = if cfg!(feature = "online") {
    "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/latest/download/latest-online.json"
} else {
    "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/latest/download/latest-lan.json"
};
const PUBLIC_KEY: Option<&str> = if cfg!(feature = "online") {
    option_env!("LANCHAT_ONLINE_UPDATER_PUBLIC_KEY")
} else {
    option_env!("LANCHAT_UPDATER_PUBLIC_KEY")
};
const MAX_INSTALLER_BYTES: u64 = 96 * 1024 * 1024;

#[derive(Default)]
pub struct Updates(Mutex<Option<Pending>>);

struct Pending {
    update: Update,
    /// Where the installer is downloaded from: the official URL or its mirror.
    download_url: Url,
    statement: statement::Statement,
    size: u64,
    bytes: Option<Vec<u8>>,
}

fn floor_log(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join(format!("updater-floor-{EDITION}.log")))
}

fn saved_floor(app: &AppHandle) -> Result<String> {
    saved_floor_at(&floor_log(app)?)
}

fn saved_floor_at(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => floor_from_log(&text, path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(env!("CARGO_PKG_VERSION").to_owned()),
        Err(error) => Err(error.into()),
    }
}

fn floor_from_log(text: &str, path: &Path) -> Result<String> {
    let mut floor = env!("CARGO_PKG_VERSION").to_owned();
    for line in text.lines() {
        let parsed = statement::version(line).with_context(|| format!(
            "更新版本记录文件 {} 含无法解析的内容 {line:?}，已停止更新检查。请删除该文件后重新检查更新", path.display()))?;
        if parsed > statement::version(&floor)? { floor = line.into(); }
    }
    Ok(floor)
}

/// Raises the stored floor. Only `commit_install` calls this, so a check, a cancelled install, a
/// failed download or a failed signature check can never lock the floor.
fn raise_floor_at(path: &Path, floor: &str) -> Result<()> {
    if statement::version(floor)? <= statement::version(&saved_floor_at(path)?)? { return Ok(()); }
    if let Some(dir) = path.parent() { fs::create_dir_all(dir)?; }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{floor}")?;
    file.sync_all()?;
    Ok(())
}

/// The last step before the installer is started: the downloaded bytes must match the signed
/// statement, and only then does the statement's floor become the stored floor.
fn commit_install(statement: &statement::Statement, bytes: &[u8], log: &Path) -> Result<()> {
    statement.verify_bytes(bytes)?;
    raise_floor_at(log, &statement.floor)
}

async fn bounded_document(url: Url) -> Result<Vec<u8>> {
    https(&url)?;
    let mut response = https_client(reqwest::Client::builder(), tls_roots()?)
        .timeout(std::time::Duration::from_secs(30)).build()?.get(url).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= 16 * 1024, "更新声明过大");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn validate_pending(app: &AppHandle, pending: &Pending) -> Result<()> {
    pending.statement.validate(env!("CARGO_PKG_VERSION"), &pending.update.version, pending.size,
        &saved_floor(app)?, chrono::Utc::now())
}

fn executable_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?
        .parent()
        .context("无法确定桌面程序目录")?
        .to_path_buf())
}

fn is_installed() -> Result<bool> {
    let path = executable_dir()?.join("lan-chat.install");
    if !path.try_exists()? {
        return Ok(false);
    }
    Ok(fs::read_to_string(path)?
        .lines()
        .any(|line| line.strip_prefix("Edition=") == Some(EDITION)))
}

fn https(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "更新地址须为 HTTPS"
    );
    Ok(())
}

fn tls_roots() -> Result<Vec<reqwest::Certificate>> {
    #[cfg(debug_assertions)]
    if let Some(path) = option_env!("LANCHAT_UPDATER_FIXTURE_CA") {
        return Ok(vec![reqwest::Certificate::from_pem(&fs::read(path)?)?]);
    }
    Ok(Vec::new())
}

fn https_client(
    builder: reqwest::ClientBuilder,
    roots: Vec<reqwest::Certificate>,
) -> reqwest::ClientBuilder {
    builder.https_only(true).tls_certs_merge(roots)
}

#[tauri::command]
pub async fn check_desktop_update(app: AppHandle, source: Option<String>) -> Result<Option<Value>, String> {
    async {
        let source = Source::parse(source.as_deref().unwrap_or("github"))?;
        let prefix = Prefix::new(std::env::var("LETSCHAT_MIRROR_PREFIX").ok().as_deref())?;
        let state = app.state::<Updates>();
        let mut pending = state.0.lock().await;
        *pending = None;
        let key = PUBLIC_KEY
            .filter(|key| !key.trim().is_empty())
            .context("当前构建未配置签名更新公钥")?;
        let official = Url::parse(option_env!("LANCHAT_UPDATER_ENDPOINT").unwrap_or(CHANNEL))?;
        let endpoint = mirror::manifest_endpoint(source, &official, &prefix)?;
        https(&endpoint)?;
        let roots = tls_roots()?;
        let updater = app
            .updater_builder()
            .pubkey(key.trim().to_owned())
            .target(TARGET)
            .endpoints(vec![endpoint])?
            .configure_client(move |builder| https_client(builder, roots.clone()))
            .build()?;
        let Some(update) = updater.check().await? else {
            return Ok(None);
        };
        https(&update.download_url)?;
        ensure!(
            update.download_url.path_segments().and_then(Iterator::last) == Some(INSTALLER),
            "更新资产与当前安装版不匹配"
        );
        let size = update.raw_json["platforms"][TARGET]["size"]
            .as_u64()
            .context("更新清单缺少包大小")?;
        ensure!(
            (1..=MAX_INSTALLER_BYTES).contains(&size),
            "更新包大小超出范围"
        );
        // Resolve beside the installer, never trust metadata to supply a different signing key.
        let suffix = if update.download_url.path().contains("-rc.") { "-rc" } else { "" };
        let name = format!("release-{EDITION}{suffix}.json");
        let download_url = mirror::download_url(source, &update.download_url, update.raw_json["platforms"][TARGET]["mirror_url"].as_str(), &prefix)?;
        ensure!(download_url.path_segments().and_then(Iterator::last) == Some(INSTALLER), "镜像资产与当前安装版不匹配");
        let bytes = bounded_document(download_url.join(&name)?).await?;
        let signature = bounded_document(download_url.join(&format!("{name}.sig"))?).await?;
        let statement = statement::verify(&bytes, &signature, key)?;
        statement.validate(env!("CARGO_PKG_VERSION"), &update.version, size, &saved_floor(&app)?, chrono::Utc::now())?;
        let summary = json!({
            "version": update.version,
            "notes": update.body,
            "date": update.raw_json["pub_date"],
            "size": size,
            "installed": is_installed()?,
            "portableUrl": update.download_url.join(ZIP)?,
            "source": match source { Source::Github => "github", Source::Mirror => "mirror" },
        });
        *pending = Some(Pending {
            update,
            download_url,
            statement,
            size,
            bytes: None,
        });
        Ok(Some(summary))
    }
    .await
    .map_err(|error: anyhow::Error| format!("{error:#}"))
}

#[tauri::command]
pub async fn download_desktop_update(app: AppHandle, version: String) -> Result<(), String> {
    async {
        ensure!(is_installed()?, "便携版请下载新版 ZIP");
        let state = app.state::<Updates>();
        let mut pending = state.0.lock().await;
        let pending = pending.as_mut().context("请先检查更新")?;
        ensure!(pending.update.version == version, "待下载版本已变更");
        validate_pending(&app, pending)?;
        pending.bytes = None;
        let mut response = https_client(reqwest::Client::builder(), tls_roots()?)
            .build()?
            .get(pending.download_url.as_str())
            .send()
            .await?
            .error_for_status()?;
        if let Some(length) = response.content_length() {
            ensure!(length == pending.size, "更新包大小与清单不一致");
        }
        let mut bytes = Vec::with_capacity(pending.size as usize);
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= pending.size as usize,
                "更新包超过清单大小"
            );
            bytes.extend_from_slice(&chunk);
            app.emit("desktop-update:progress", bytes.len())?;
        }
        ensure!(bytes.len() as u64 == pending.size, "更新包大小与清单不一致");
        pending.update.verify(&bytes)?;
        validate_pending(&app, pending)?;
        pending.statement.verify_bytes(&bytes)?;
        pending.bytes = Some(bytes);
        Ok(())
    }
    .await
    .map_err(|error: anyhow::Error| format!("{error:#}"))
}

#[tauri::command]
pub async fn install_desktop_update(app: AppHandle, version: String) -> Result<(), String> {
    async {
        ensure!(is_installed()?, "便携版请下载新版 ZIP");
        let state = app.state::<Updates>();
        let pending = state.0.lock().await;
        let pending = pending.as_ref().context("请先检查并下载更新")?;
        ensure!(pending.update.version == version, "待安装版本已变更");
        validate_pending(&app, pending)?;
        let bytes = pending.bytes.as_ref().context("更新包尚未下载完成")?;
        pending.update.verify(bytes)?;
        pending.statement.verify_bytes(bytes)?;
        let sequence = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = app
            .path()
            .temp_dir()?
            .join(format!("LANChat-{}-{sequence}", std::process::id()));
        fs::create_dir(&dir)?;
        let installer = dir.join(INSTALLER);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&installer)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // The installer is verified and on disk; this is the point where the update is committed.
        commit_install(&pending.statement, bytes, &floor_log(&app)?)?;
        let mut directory = std::ffi::OsString::from("/DIR=");
        directory.push(executable_dir()?);
        app.state::<Arc<Client>>().close().await?;
        Command::new(installer)
            .args(["/SP-", "/SILENT", "/NORESTART", "/LANCHATUPDATE=1"])
            .arg(directory)
            .spawn()
            .context("启动更新安装器失败")?;
        app.exit(0);
        Ok(())
    }
    .await
    .map_err(|error: anyhow::Error| format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement(floor: &str, bytes: &[u8]) -> statement::Statement {
        let sha256: String = ring::digest::digest(&ring::digest::SHA256, bytes)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        serde_json::from_value(json!({
            "schema": 1, "edition": EDITION, "target": TARGET, "version": "99.1.0",
            "installer": INSTALLER, "sha256": sha256, "size": bytes.len(), "min_supported": "1.0.0",
            "floor": floor, "key_id": "0000000000000000",
            "issued_at": "2026-11-01T00:00:00Z", "expires_at": "2026-12-01T00:00:00Z"
        }))
        .unwrap()
    }

    fn log() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lan-floor-{}", std::process::id()))
            .join(format!("{:x}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        (dir.join("updater-floor.log"), dir)
    }

    #[test]
    fn a_failed_verification_never_raises_the_floor() {
        let (log, dir) = log();
        let statement = statement("99.0.0", b"installer");
        for bad in [&b"tampered"[..], b"", b"installerinstaller"] {
            assert!(commit_install(&statement, bad, &log).is_err());
            assert!(!log.exists(), "the floor log must not be created");
        }
        assert_eq!(saved_floor_at(&log).unwrap(), env!("CARGO_PKG_VERSION"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_verified_installer_raises_the_floor_once() {
        let (log, dir) = log();
        let statement = statement("99.0.0", b"installer");
        commit_install(&statement, b"installer", &log).unwrap();
        commit_install(&statement, b"installer", &log).unwrap();
        assert_eq!(saved_floor_at(&log).unwrap(), "99.0.0");
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_older_statement_floor_never_lowers_the_stored_floor() {
        let (log, dir) = log();
        commit_install(&statement("99.5.0", b"a"), b"a", &log).unwrap();
        commit_install(&statement("99.0.0", b"b"), b"b", &log).unwrap();
        assert_eq!(saved_floor_at(&log).unwrap(), "99.5.0");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_floor_log_names_the_file_and_the_fix() {
        let path = Path::new("updater-floor-lan.log");
        assert_eq!(floor_from_log("99.0.0\n", path).unwrap(), "99.0.0");
        let message = format!("{:#}", floor_from_log("99.0.0\ngarbage\n", path).unwrap_err());
        assert!(message.contains("updater-floor-lan.log") && message.contains("garbage") && message.contains("删除该文件"), "{message}");
    }
}
