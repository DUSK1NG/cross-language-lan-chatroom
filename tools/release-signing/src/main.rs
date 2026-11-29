//! Independently verifies signed release assets.
//!
//! The Tauri CLI can only `sign` and `generate`, so verification lives here: it checks the
//! minisign signature against the edition's public key and, separately, that the signature's
//! trusted comment names the expected version and file. A signature is therefore bound to one
//! release and cannot be replayed onto another asset.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};

/// Which release channel a signature belongs to. Each edition has its own key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Lan,
    Online,
}

impl Edition {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "lan" => Ok(Self::Lan),
            "online" => Ok(Self::Online),
            other => bail!("未知版别 {other}，只能是 lan 或 online"),
        }
    }
}

#[derive(Parser)]
#[command(name = "lan-chat-release-verify", about = "验证发布资产签名")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 用公钥验证签名文件与资产内容一致，且版本绑定正确
    Verify {
        /// base64 编码的 minisign 公钥
        #[arg(long)]
        public_key: String,
        /// 签名文件（`*.sig`）
        #[arg(long)]
        signature: PathBuf,
        /// 被签名的资产
        #[arg(long)]
        file: PathBuf,
        /// 期望的版本号，例如 1.4.1
        #[arg(long)]
        expected_version: String,
        /// 资产文件名；省略时使用 `--file` 的文件名
        #[arg(long)]
        asset_name: Option<String>,
        /// 发行版别；只用于日志，签名本身由环境变量选择密钥
        #[arg(long, value_parser = Edition::parse)]
        edition: Option<Edition>,
    },
    /// 把公钥写入资产旁的可分发文件
    EmbeddedKey {
        /// 目标资产
        #[arg(long)]
        asset: PathBuf,
        /// base64 编码的 minisign 公钥
        #[arg(long)]
        public_key_base64: String,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Verify {
            public_key,
            signature,
            file,
            expected_version,
            asset_name,
            edition,
        } => {
            let name = asset_name
                .or_else(|| {
                    file.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .context("无法从 --file 推导资产名，请显式传 --asset-name")?;
            verify(&public_key, &signature, &file, &expected_version, &name).context("验签失败")?;
            match edition {
                Some(edition) => {
                    println!("签名有效：{name} 版本 {expected_version}（{edition:?}）")
                }
                None => println!("签名有效：{name} 版本 {expected_version}"),
            }
            Ok(())
        }
        Command::EmbeddedKey {
            asset,
            public_key_base64,
        } => {
            let target = asset.with_extension(format!(
                "{}.pub",
                asset
                    .extension()
                    .map(|extension| extension.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "sig".into())
            ));
            fs::write(&target, public_key_base64.as_bytes())?;
            println!("{}", target.display());
            Ok(())
        }
    }
}

/// 校验签名、资产内容与版本绑定。
pub fn verify(
    public_key_base64: &str,
    signature_path: &Path,
    file: &Path,
    expected_version: &str,
    asset_name: &str,
) -> Result<()> {
    let key = decode_key_file(public_key_base64)?;
    let public_key =
        minisign_verify::PublicKey::from_base64(&key).context("公钥不是合法的 minisign 公钥")?;
    let signature_text = fs::read_to_string(signature_path)
        .with_context(|| format!("读取签名 {}", signature_path.display()))?;
    let signature = minisign_verify::Signature::decode(&decode_signature(&signature_text))
        .context("签名文件不是合法的 minisign 签名")?;
    let contents = fs::read(file).with_context(|| format!("读取资产 {}", file.display()))?;

    // `allow_legacy = false`：只接受当前的 Ed25519 生成，拒绝历史弱算法。
    public_key
        .verify(&contents, &signature, false)
        .context("签名与资产内容不匹配")?;

    check_binding(signature.trusted_comment(), expected_version, asset_name)
}

/// Tauri 的 `.pub` 文件本身是 base64，解出来才是 minisign 的公钥文本（两行：
/// `untrusted comment: ...` 与 base64 公钥）。`PublicKey::from_base64` 需要第二行。
/// 直接传两行文本时原样返回，方便调用方两种形式都能用。
fn decode_key_file(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.contains('\n') {
        return Ok(trimmed
            .lines()
            .last()
            .context("公钥文件为空")?
            .trim()
            .to_owned());
    }
    use base64::{Engine, engine::general_purpose::STANDARD};
    let decoded = STANDARD
        .decode(trimmed)
        .context("公钥既不是 minisign 文本，也不是 base64")?;
    let text = String::from_utf8(decoded).context("公钥不是 UTF-8")?;
    Ok(text
        .lines()
        .last()
        .context("公钥文件为空")?
        .trim()
        .to_owned())
}

/// 签名文件同样是 base64 编码的 minisign 文本（四行）。两种形式都接受。
fn decode_signature(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.contains('\n') {
        return trimmed.to_owned();
    }
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD
        .decode(trimmed)
        .ok()
        .and_then(|decoded| String::from_utf8(decoded).ok())
        .map(|text| text.trim().to_owned())
        .unwrap_or_else(|| trimmed.to_owned())
}

/// Tauri 把版本与文件名写进 trusted comment，格式为
/// `timestamp:<unix>\tfile:<name>\tversion:<x.y.z>`。逐项核对，避免把 A 版本的签名
/// 复用到 B 版本或换一个文件名。
fn check_binding(comment: &str, expected_version: &str, asset_name: &str) -> Result<()> {
    let mut version = None;
    let mut file = None;
    for field in comment.split('\t') {
        if let Some(value) = field.strip_prefix("version:") {
            version = Some(value.trim());
        } else if let Some(value) = field.strip_prefix("file:") {
            file = Some(value.trim());
        }
    }
    let version = version.context("签名缺少 version 绑定")?;
    ensure!(
        version == expected_version,
        "签名绑定的版本是 {version}，期望 {expected_version}"
    );
    if let Some(name) = file {
        // 签名可能只记录文件名（不带目录），按文件名比较。
        let recorded = Path::new(name)
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.to_string());
        ensure!(
            recorded == asset_name,
            "签名绑定的文件名是 {recorded}，期望 {asset_name}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_parsing_accepts_only_known_channels() -> Result<()> {
        assert_eq!(Edition::parse("lan")?, Edition::Lan);
        assert_eq!(Edition::parse("online")?, Edition::Online);
        assert!(Edition::parse("beta").is_err());
        Ok(())
    }

    #[test]
    fn binding_rejects_a_different_version() {
        let comment = "timestamp:1795939979\tfile:asset.zip\tversion:1.4.1";
        assert!(check_binding(comment, "1.4.1", "asset.zip").is_ok());
        assert!(check_binding(comment, "1.4.2", "asset.zip").is_err());
    }

    #[test]
    fn binding_rejects_a_renamed_asset() {
        let comment = "timestamp:1795939979\tfile:asset.zip\tversion:1.4.1";
        assert!(check_binding(comment, "1.4.1", "other.zip").is_err());
    }

    #[test]
    fn binding_requires_the_version_field() {
        let comment = "timestamp:1795939979\tfile:asset.zip";
        assert!(check_binding(comment, "1.4.1", "asset.zip").is_err());
    }

    /// Sign a fixture with the real Tauri CLI when it is available, then verify it end to end.
    /// Skipped (not failed) when the pinned CLI is not installed, so `cargo test` works offline.
    #[test]
    fn a_real_tauri_signature_round_trips() -> Result<()> {
        let Some(root) = option_env!("LAN_CHAT_RELEASE_SIGNING_DIR") else {
            return Ok(());
        };
        let cli = Path::new(root).join("node_modules/@tauri-apps/cli/tauri.js");
        if !cli.is_file() {
            return Ok(());
        }
        let dir = std::env::temp_dir().join(format!("release-verify-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let key = dir.join("key.pem");
        let asset = dir.join("asset.zip");
        fs::write(&asset, b"trusted asset")?;

        let run = |args: &[&str]| -> Result<()> {
            let status = std::process::Command::new("node")
                .arg(&cli)
                .args(args)
                .env("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "test-password")
                .status()?;
            ensure!(status.success(), "tauri {args:?} 失败");
            Ok(())
        };
        run(&[
            "signer",
            "generate",
            "-w",
            key.to_str().context("key path")?,
            "--ci",
            "-p",
            "test-password",
        ])?;
        let public_key = fs::read_to_string(key.with_extension("pem.pub"))?;
        let status = std::process::Command::new("node")
            .arg(&cli)
            .args([
                "signer",
                "sign",
                asset.to_str().context("asset path")?,
                "--app-version",
                "1.4.1",
            ])
            .env("TAURI_SIGNING_PRIVATE_KEY_PATH", &key)
            .env("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "test-password")
            .status()?;
        ensure!(status.success(), "签名失败");

        let signature = PathBuf::from(format!("{}.sig", asset.display()));
        verify(&public_key, &signature, &asset, "1.4.1", "asset.zip")?;
        // 版本绑定错误必须被拒。
        assert!(verify(&public_key, &signature, &asset, "1.4.2", "asset.zip").is_err());
        // 内容被改动必须被拒。
        fs::write(&asset, b"tampered")?;
        assert!(verify(&public_key, &signature, &asset, "1.4.1", "asset.zip").is_err());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
