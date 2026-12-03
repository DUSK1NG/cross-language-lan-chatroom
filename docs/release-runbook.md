# 发布操作手册（本地 Windows 机器）

使用装有 WebView2、Rust、MSVC、Node、pnpm 和 Inno Setup 的 Windows 开发机。把下面的 `X.Y.Z` 替换为目标版本。

> 与 `docs/release-checklist.md` 的区别：旧清单里的版本号是写死的历史值（如 `1.2.0`），本手册以 `X.Y.Z` 为准。

## 0. 硬性规则

- 全程在 `master` 的干净检出上进行，不要在有未提交改动的工作树里打包。
- **不得**把 `.key`、`.crt`、`.pem`、`.db`、源码、`node_modules`、`.tools` 放进发布包（第 4 步会自动检查）。
- **不得**在未征得用户明确同意时执行第 7 步（打标签 / 创建公开 Release）。
- 任何一步失败就停下并报告原文错误，不要绕过检查、不要删测试。

## 1. 同步并确认版本号

```powershell
git checkout master
git pull --ff-only
git status --short            # 必须为空
node .\scripts\check-version.mjs   # 必须输出“发布版本一致：X.Y.Z”
```

先修改根 `Cargo.toml` 的工作区版本和桌面版本说明，再运行 `node scripts/check-version.mjs --sync`。发行说明位于 `docs/release-notes/vX.Y.Z.md`。

升级清单里的更新说明取自这份发行说明：文件里有 `## 更新说明` 一节时，只把这一节（写给不读代码的人看的话）放进清单；没有这一节的旧说明整份放进去。清单同时带官方源链接（`url`）、国内镜像源链接（`mirror_url`，格式为 `<镜像前缀><官方链接>`）和签名信息（`signature`、`signature_key_id`）。镜像前缀默认 `https://dl.dusk1ng.dev/`，发版时用环境变量 `LETSCHAT_MIRROR_PREFIX` 覆盖。`verify-release-assets` 会拒绝没有镜像链接、或镜像链接指向别的文件的清单。镜像只负责转发：客户端下载后无论从哪个源，都要用内置公钥验签。

签名发布由 `.github/workflows/release.yml` 处理。在 GitHub 的 `release` 环境配置发布审批。LAN 使用 `LANCHAT_UPDATER_PRIVATE_KEY` 和 `LANCHAT_UPDATER_PRIVATE_KEY_PASSWORD`，Online 使用 `LANCHAT_ONLINE_UPDATER_PRIVATE_KEY` 和 `LANCHAT_ONLINE_UPDATER_PRIVATE_KEY_PASSWORD`，两版使用不同的签名密钥。仓库变量 `LANCHAT_UPDATER_PUBLIC_KEY` 和 `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY` 配置各版随客户端编译的公钥。

Android 发布使用 Secrets `LANCHAT_ANDROID_KEYSTORE_BASE64`、`LANCHAT_ANDROID_KEY_ALIAS`、`LANCHAT_ANDROID_STORE_PASSWORD`、`LANCHAT_ANDROID_KEY_PASSWORD` 和 `LANCHAT_ANDROID_GOOGLE_SERVICES_JSON`。签名密钥须能覆盖已发行 APK。工作流解码 keystore 到 runner 临时目录，构建结束后删除临时签名文件。

Android 应用内更新使用 Online 版的更新密钥：`sign-desktop` 的 online 分支用它给 `LANChat-Android-arm64.apk` 签名（生成 `.apk.sig`），并写出 `latest-android.json`（候选版为 `latest-android-rc.json`），格式与桌面清单相同，平台名为 `android-arm64`。`android` 作业需要仓库变量 `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`，它被编译进 APK，手机下载后用它验签，失败即停止安装。签名的 `version:` 必须等于发布版本，`verify-release-assets` 对 online 版别检查 APK 签名和 Android 清单。

工作流根据已存在的 `vX.Y.Z` 或 `vX.Y.Z-rc.N` 标签生成两版桌面 ZIP、Inno 安装器、签名、独立清单和已签名 Android APK。稳定版使用 `latest-lan.json` 与 `latest-online.json`，候选版清单名带 `-rc`，候选客户端绑定该候选标签的更新地址。清单生成时核对安装器实际产品名和版本。全部资产构建成功后创建草稿，公开发布按批准范围执行。

### 更新签名密钥管理

桌面自动更新的密钥对由仓库内锁定的 Tauri 签名工具生成，两版必须不同：

```powershell
cd tools/release-signing
pnpm install --frozen-lockfile
npm exec --no-install tauri signer generate --ci -p "<私钥口令>" -w "<私钥路径>" -f
```

工作流按矩阵版别解析独立 Environment，每个作业只能看到一份私钥：

| Environment | 机密 | 用途 |
| --- | --- | --- |
| `release` | `LANCHAT_UPDATER_PRIVATE_KEY`、`LANCHAT_UPDATER_PRIVATE_KEY_PASSWORD` | LAN 版签名。LAN 私钥只存在于这个环境，GitHub 不允许读回或复制 secret，所以 LAN 沿用原环境名与原 secret 名；该环境里**只能**保留这两项，否则 LAN 作业会拿到别的密钥 |
| `release-online` | 同名机密，值为 Online 私钥 | Online 版签名 |
| `release-android` | keystore、FCM 配置、预期证书 SHA-256 | APK 签名 |
| `release-publish` | 无签名私钥 | 只创建草稿与上传资产 |

- 机密名是**通用**的（`UPDATER_PRIVATE_KEY`），具体是哪一份私钥由 Environment 决定。工作流里不出现任何版别专用的私钥变量名，因此一个矩阵作业不可能同时拿到两把钥匙。
- 公钥不是机密，写仓库变量 `LANCHAT_UPDATER_PUBLIC_KEY` / `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`，由 `option_env!` 在编译期嵌入客户端。
- 本机副本存放于用户目录 `.lan-chat-keys`（不纳入仓库）：`online-updater.key`、`online-updater.key.pub`、`online-updater.password`、`android-release.jks`、`android-release.password`。LAN 私钥只存在于 GitHub 环境机密，本机没有副本，须另做离线备份。
- 本地打包 LAN 版前设置 `LANCHAT_UPDATER_PUBLIC_KEY`，打包 Online 版前设置 `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`，否则构建出的客户端会提示「当前构建未配置签名更新公钥」。
- Android 正式签名使用 `release-android` 环境的 `LANCHAT_ANDROID_KEYSTORE_BASE64`、`LANCHAT_ANDROID_KEY_ALIAS`（`lanchat`）、`LANCHAT_ANDROID_STORE_PASSWORD`、`LANCHAT_ANDROID_KEY_PASSWORD` 与 `LANCHAT_ANDROID_GOOGLE_SERVICES_JSON`。换用新密钥签名的 APK 不能覆盖旧密钥签名的安装，用户需先卸载。
- 私钥或口令丢失将无法再为对应版本签名更新，只能换新密钥并提示用户覆盖安装；换密钥同时更新公钥变量与私钥机密。

### 独立验签

Tauri CLI 只有 `sign` 与 `generate`，没有 `verify`。发布前用仓库内的验签工具独立核对，不依赖签名工具自己的说法：

```powershell
cargo run --locked -p lan-chat-release-verify -- verify `
  --public-key (Get-Content .lan-chat-keys/online-updater.key.pub -Raw) `
  --signature release/LANChat-Online-Setup-x64.exe.sig `
  --file release/LANChat-Online-Setup-x64.exe `
  --expected-version 1.4.1
```

验签同时检查三件事：minisign 签名与文件内容一致（只接受 Ed25519）、签名绑定的版本号等于 `--expected-version`、签名绑定的文件名等于资产名。因此改名的资产，或把旧版本的签名挪到新版本上，都会失败。

### 资产清单与幂等发布

发布工作流先由无密钥的 `checksums` 作业按固定顺序生成 `SHA256SUMS`，再由 `sign-sums-lan` 与 `sign-sums-online` 两个短作业分别用各自 Environment 的通用私钥给同一份清单签名，产出 `SHA256SUMS.lan.sig` 与 `SHA256SUMS.online.sig`。`draft` 作业等两边都完成才继续。

草稿创建前 `scripts/verify-release-assets.mjs` 会逐个资产验签、重算清单并核对 updater manifest 的版本、URL 与大小；任一项不符即失败，不会发布未签名的资产。

`scripts/create-release.mjs` 让重跑安全：

- 没有 Release：`gh release create --draft --verify-tag`。
- 草稿存在且资产一致：复用，不重复创建。
- 草稿资产不一致，或 Release 已公开：非零退出，绝不覆盖。

工作流用 `concurrency: release-${{ github.ref }}` 且 `cancel-in-progress: false`，同一 tag 的两次运行会排队而不是互相覆盖。

首次启用签名更新时，用安装器覆盖现有安装。之后在设置的「关于」主动检查、下载并确认安装。安装包校验 HTTPS、包大小、发布签名和签名中的版本。便携版从对应发布页下载 ZIP 后解压运行。更新异常时撤回发布清单并按配套的数据备份恢复合适版本。

## 2. 确认 CI 绿灯

```powershell
git rev-parse HEAD
gh api repos/DUSK1NG/cross-language-lan-chatroom/commits/$(git rev-parse HEAD)/check-runs --jq '.check_runs[] | [.name,.conclusion] | @tsv'
```

`Rust LAN and online server`、`React frontend`、`Windows desktop host` 和 `Windows source launcher` 全部为 `success` 才继续。

## 3. 构建并测试

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-desktop.ps1
pnpm --dir frontend exec vitest run
cargo test --workspace --locked
```

## 4. 打包并检查

```powershell
# 统一运行包（生成 release\LANChat-Desktop-Windows-x64\ 与 .zip）
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-unified-release.ps1

# 统一包内容检查（含禁止文件检查与启动烟雾测试）
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\test-member-package.ps1 -PackageDirectory .\release\LANChat-Desktop-Windows-x64 -Smoke

# 安装器（需要 Inno Setup 6）
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1 -Version X.Y.Z -SmokeTest
```

按 [发布验收清单](release-checklist.md) 检查最终 ZIP 的内容。构建在线版时，给打包和安装器脚本传入 `-Edition online`。

## 5. 记录产物哈希

```powershell
Get-FileHash .\release\LANChat-Desktop-Windows-x64.zip -Algorithm SHA256
Get-FileHash .\release\LANChat-Setup-x64.exe   -Algorithm SHA256
Get-FileHash .\out\desktop\LANChat.exe -Algorithm SHA256
```

生成 `release\SHA256SUMS.txt`（每行 `<小写哈希>  <文件名>`，包含 zip 与 exe 两个文件），并把三个哈希与 `git rev-parse --short HEAD` 记入 `docs/release-checklist.md` 的对应小节（单独一个文档提交，走 PR）。

## 6. 干净机器验收（人工）

在一台没有开发环境的 Windows 电脑上：
1. 运行 `LANChat-Setup-x64.exe` 安装并启动，应弹出一次“新版本”卡片。
2. 房主创建聊天室；另一台电脑加入，房主批准。
3. 发送一个小附件并下载，校验内容一致。
4. 浅色/深色切换正常，设置 › 关于 › 版本说明可重新打开卡片。

跨机器与大文件项见 `docs/release-acceptance.md`。

## 7. 发布（需要用户明确同意后才执行）

先发预发布版演练，确认无误再发正式版：

```powershell
# 预发布演练
git tag vX.Y.Z-rc.1
git push origin vX.Y.Z-rc.1

# 正式发布（用户确认后）
git tag vX.Y.Z
git push origin vX.Y.Z
```

说明：
- 工作流创建草稿后，核对标签对应的 `Windows desktop host` 检查、签名、清单及批准的交付资产，再按用户授权公开。
- 发布后：把 `docs/release-checklist.md` 记录与 `docs/known-issues.md` 中已验证的条目更新并走 PR。

## 回滚

- 未公开前发现问题：`gh release delete vX.Y.Z --yes` 并 `git push origin :refs/tags/vX.Y.Z`，修复后重新打包。
- 已公开：不要改动已发布的文件；发布补丁版本 `X.Y.(Z+1)`，并在发行说明中说明。

## AstrBot 手动接入

在 AstrBot WebUI 的「设置 → OpenAPI」创建拥有 `provider` 和 `persona` 权限的密钥。Windows 在线版和 Android 登录 LAN Chat 后，打开「设置 → 机器人」，填写 AstrBot 的 HTTPS 根地址和此密钥，即可读取、新建和编辑模型源、模型、人格。新建模型使用当前选择的模型源。模型 API Key、提示词和自定义出错回复保存到 AstrBot。

点击「保存到账号」同步地址及配置编号。启用密钥同步时，OpenAPI Key 也会按账号加密保存，另一台设备登录同一账号后打开机器人设置即可使用。清空密钥后保存可以移除账号上的密钥。

要让所选人格用于私聊，请同时更新在线服和 `integrations/astrbot_plugin_lan_chat` 插件。在在线服设置 `CHAT_BOT_USER_CODE`（或启动参数 `--bot-user-code`），值为 AstrBot 适配器中配置的 `user_code`。如果使用 systemd，可在 `lan-chat-online.service` 的 drop-in 中配置 `[Service]` 和 `Environment=CHAT_BOT_USER_CODE=<机器人用户代码>`，再重启在线服和 AstrBot。两端客户端不用重装。

在任一客户端选择人格并「保存到账号」后，向该机器人发送文本私信。AstrBot 原生 Agent 从本实例读取对应人格，用于本次请求的系统提示词和自定义出错回复，不改全局人格、工具权限或模型选择。请填写这个 AstrBot 实例的管理地址；在线服只转发发送者保存的人格编号，不转发提示词或密钥。清空人格编号并保存、或本实例找不到该编号时，仍使用 AstrBot 原有设定。仅将允许使用本实例人格的受信任账号加入适配器的 `allowed_user_codes`。

在「设置 → 机器人」的「账号人格」区域读取、保存和删除账号里的人格：填写人格编号、授权读取它的机器人账号编号、系统提示词和自定义出错回复，点击「保存人格到账号」。服务器声明 `online-bot-persona-sync-v1` 时才显示该区域。修订号与服务器不一致（其他设备已更新）时显示服务器的错误，重新读取后再保存。人格编号与 AstrBot 中已有的人格重名时，插件拒绝写入。

在线服通过 `--bot-key-file` 或 `CHAT_BOT_KEY_FILE` 指定一个包含 32 字节随机数据的文件以启用密钥同步。文件仅允许服务账号读取，独立于 SQLite 和应用发行包保管。恢复备份时使用原加密密钥文件。人格提示词的账号同步使用同一个密钥文件，未配置时服务器拒绝人格同步请求，也不会声明 `online-bot-persona-sync-v1`。

在 AstrBot 管理面板新增 LAN Chat 消息平台，填写服务器地址 `host`、端口 `port`、证书对应的主机名 `tls_name`、账号名 `username` 和用户代码 `user_code`。使用私有 CA 或局域网自签证书时，在 `certificate` 填写 AstrBot 所在机器可读的证书路径。在线模式需开启 `online`，填写已注册账号的密码和 `allowed_user_codes` 白名单。

在线模式下，适配器按 `persona_sync_interval`（秒，默认 300，最小 60，0 关闭）向 `allowed_user_codes` 中的每个账号拉取授权给本机器人账号的人格，修订号变化时写入 AstrBot 中名为 `LAN Chat {账号用户代码}` 的人格文件夹：同名人格不存在则创建；已在该文件夹内则更新；同名人格在文件夹之外（例如系统的 `default` 或管理员自建的人格）则不改写，记录错误日志。服务器需启用密钥文件。账号是这些人格的唯一来源，AstrBot 中对文件夹内人格的修改会在账号里的修订号变化或适配器重启后被覆盖；账号里删除人格不会删除 AstrBot 中的同名人格。

保存后在管理面板手动启用适配器。线上服务器已有配置时，运行 `sudo systemctl start lan-chat-astrbot.service` 手动启动，使用 `systemctl is-active lan-chat-astrbot.service` 检查状态。

## 备份与恢复

`lan-chat-backup` 随 Release 一起发布（`lan-chat-backup-linux-x86_64`），不需要在服务器上编译。它用 SQLite 在线备份 API 读取一致快照，所以**服务运行时**也能安全备份——WAL 里尚未 checkpoint 的提交会一起进备份，直接复制 `chat.db` 则会丢。

先验证下载到的二进制签名，再执行：

```bash
# 在线备份：每次在备份根下创建一个带时间戳的目录
/tmp/lan-chat-backup backup \
  --db /var/lib/lan-chat \
  --out /var/backups/lan-chat \
  --bot-key-file /etc/lan-chat/bot-key \
  --keep 30

# 独立校验（只读，任何不一致都以非零退出）
/tmp/lan-chat-backup verify --backup /var/backups/lan-chat/2026-11-29T10-20-30Z
```

备份目录固定包含 `chat.db`、`attachments/`、`certs/`、`device-secret`，以及可选的 `bot-key.json` 和 `manifest.json` 清单。清单记录每个文件的 SHA-256；`verify` 会拒绝路径穿越、符号链接、清单外文件和摘要不符。

**恢复前必须先停住服务**，再执行：

```bash
sudo systemctl stop lan-chat-online.service
/tmp/lan-chat-backup restore \
  --backup /var/backups/lan-chat/2026-11-29T10-20-30Z \
  --target-root /var/lib/lan-chat \
  --replace-stopped
```

恢复会把现有数据改名为 `<目录名>.previous-<时间戳>` 保留，先写 `.restore-partial-*` 暂存目录、校验通过后才原子替换。任何一步失败都保留原目标。恢复完成后先跑一次 `verify --backup <恢复后的目录>` 确认，再启动服务。

备份含私钥与设备绑定密钥，必须加密存放并限制 ACL（例如 `chown root:root` + `chmod 600`，或放在 LUKS/受控的备份存储上）。保留期清理（`--keep N`）只删除目录名符合本工具时间戳格式、且清单校验通过的旧备份，最新一份永不删除。

### Windows 房主（LAN 模式）

LAN 模式的房主数据在 `%LocalAppData%\DUSK1NG\LAN Chat\host`，用同仓库的 `scripts/backup-lan-host.ps1` 整目录备份：

```powershell
# 先关闭房主（服务端），确认后输入 YES
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\backup-lan-host.ps1 `
  -OutputDirectory D:\LANChatBackups `
  -RetentionDays 30 `
  -BackupTool .\lan-chat-backup.exe
```

脚本会复制 `chat.db` 与 `-wal`/`-shm`、`certs/`、`attachments/`、`device-secret` 和可选的 `bot-key.json`，写一个无 BOM 的 `manifest.json`，再逐文件比对 SHA-256。全部通过后才会把 `.partial-*` 临时目录原子重命名为带时间戳的正式目录。

- `-WhatIf` 只打印将要执行的复制，不写任何文件。
- 拒绝把备份写进主机数据目录自身。
- `-Keep N` 只保留最近 N 份；`-RetentionDays` 按天数清理。两者都只删本脚本生成的时间戳目录，最新一份永不删除。
- `-SkipStopPrompt` 用于计划任务；确认房主已停止才能保证快照一致。
- `-BackupTool` 指向 `lan-chat-backup.exe` 时会额外跑一次独立校验（夹具不是真实数据库时自动跳过）。

备份目录含私钥与设备绑定密钥，必须加密存放并限制 ACL。
