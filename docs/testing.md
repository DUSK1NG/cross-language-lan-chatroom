# 构建与测试说明

在 Windows 开发机上按 README 准备 Rust、MSVC、WebView2、Node.js 和 pnpm。在项目根目录执行：

~~~powershell
pnpm.cmd --dir frontend run lint
pnpm.cmd --dir frontend exec vitest run
pnpm.cmd --dir frontend run build
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked --release
node scripts/check-version.mjs
node --test scripts/check-version.test.mjs
~~~

桌面和服务端发布版本来自根 `Cargo.toml` 的 `[workspace.package].version`。修改当前版本说明后，运行 `node scripts/check-version.mjs --sync` 同步构建元数据。

协议测试校验帧边界与历史 JSON 样本。局域网桌面集成测试通过两个客户端创建聊天室、批准成员、加入密码频道、发送消息并上传和解密下载附件。测试使用临时的证书和数据库，房主端口为 TCP 8888。

2026-11-23 本机 S0 回归通过工作区离线测试和 Clippy、LAN 附件连续 12 次、前端 188 项测试、版本校验 4 项及 TLS 11 项。MSVC 报 D8050 时，在当前 PowerShell 设 `CARGO_TARGET_DIR=C:/lc-target` 和 `CARGO_PROFILE_DEV_DEBUG=0` 后复跑。TLS 测试临时目录写入失败时，可在当前进程将 `TEMP` 和 `TMP` 指向工作区下可写的测试目录。

在 Windows 验证桌面更新和 LAN 附件并发时，为工作区测试和 Clippy 命令加 `--features lan-chat-desktop/desktop-updater,lan-chat-server/test-hooks`。房主 SQLite 迁移验收使用旧版库的隔离副本，保留迁移前数据库、证书与附件目录的同一份备份。[1.4.0 局域网验收记录](release-acceptance.md#140-局域网验收记录)记录迁移、自愈与兼容结果。

## 服务端 P0 加固测试

服务端加固用例放在 `lan-chat-server` 内，使用临时目录和临时 SQLite：

~~~powershell
cargo test --locked -p lan-chat-server --features lan-chat-server/test-hooks
cargo test --locked -p lan-chat-server --features lan-chat-server/test-hooks --bin lan-chat-server online::transfer
cargo test --locked -p lan-chat-server --features lan-chat-server/test-hooks --bin lan-chat-server online::storage
cargo test --locked -p lan-chat-server --features lan-chat-server/test-hooks --bin lan-chat-server online::io
cargo clippy --locked -p lan-chat-server --all-targets --features lan-chat-server/test-hooks -- -D warnings
~~~

覆盖范围：文件下载在等待磁盘时不阻塞其他命令（`repeated_first_chunk_download_does_not_serialize_all_commands`）、同一文件同时只允许一个分块在途、封存后被改动的文件不发布、群消息按发送者预算拒绝且保留历史、文件预算可配置并计入收件人配额、每个账号的未完成上传上限（`per_owner_pending_upload_cap_is_configurable`）、维护任务在独立连接上校准旧行。`test-hooks` 特性只用于测试，生产构建不启用。

## 配额与客户端兼容性测试

~~~powershell
cargo test --locked -p lan-chat-protocol -p lan-chat-server -p lan-chat-client-core --features lan-chat-server/test-hooks
cargo clippy --locked -p lan-chat-protocol -p lan-chat-server -p lan-chat-client-core --all-targets --features lan-chat-server/test-hooks -- -D warnings
cargo test --locked -p lan-chat-server --features lan-chat-server/test-hooks --test lan_desktop
pnpm.cmd --dir frontend run lint
pnpm.cmd --dir frontend exec vitest run
pnpm.cmd --dir frontend run build
gradle -p android --no-daemon :app:testDebugUnitTest :app:assembleDebug
node scripts/check-version.mjs
~~~

覆盖范围：LAN 每用户附件预留（`lan_reservation_enforces_user_count_and_bytes`）、断连/换房/被移出/删房四处释放（`lan_reservation_releases_on_disconnect_leave_remove_delete`）、频道目录分页与旧客户端截断降级（`lan_directory_paginates_and_legacy_frame_stays_bounded`、`lan_directory_page_capability_is_negotiated`）、客户端分页只追加不丢已加载条目（`room_pages_append_without_dropping_loaded_rooms`）、首页之后的刷新仍整体替换（`a_refresh_after_the_first_page_still_replaces_the_directory`）、UDP 发现按 DER 去重/限流/主机预算（`udp_discovery_bounds_dedupes_der_and_throttles` 等 5 个）、通知路由只认 push 注册账号且不吃外部 extras（`forgedExtrasOnTheExportedActivityAreIgnored`、`aRouteIsConsumedExactlyOnce`、`everyConversationGetsItsOwnNotificationTag`）。`lan_desktop` 的端到端用例同时是「刷新必须整体替换」的回归证明。


## Windows 发布包

~~~powershell
.\scripts\package-unified-release.ps1
.\scripts\test-member-package.ps1 -PackageDirectory .\release\LANChat-Desktop-Windows-x64 -Smoke
.\scripts\package-installer.ps1 -SmokeTest
node .\scripts\p10-tls-acceptance.mjs .\out\desktop\lan-chat-server.exe
~~~

使用 `-Edition online` 验证在线版打包。源码启动器通过 `scripts/package-source-launcher.ps1` 构建，并检查 ZIP 文件范围和启动器的 `--dry-run`。

## 双机与手机验收

- 参考[发布验收清单](release-checklist.md)，在两台电脑上验证发现、证书、房主审批、聊天、频道、附件和重连。
- 在 Android ARM64 设备安装 APK，用测试账号验证登录、消息和 FCM 通知。推送测试需要客户端与在线服务端使用同一 Firebase 项目。
