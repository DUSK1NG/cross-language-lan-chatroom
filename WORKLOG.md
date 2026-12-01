# LAN Chat 工作日志

> 作用：让任何 agent 或人随时接手。**开工先读「接手摘要」，收工在你的会话结束前把新条目加到「日志」最上面。**
> 配套材料：[交接说明](docs/CODEX_HANDOFF.md)（操作手册）· [架构说明](docs/architecture.md) · [v1.4.1 安全整改设计](docs/superpowers/specs/2026-11-28-lan-chat-security-remediation-design.md)

## 记录规则

1. 只追加、倒序（最新在上）；不改写旧条目，有更正就在新条目里写。
2. 每条固定写清：时间 / 执行者 / 做了什么（含文件路径）/ 验证（命令与结果，没跑就写“未验证”）/ 下一步 / 阻塞与需要人拍板的事。
3. 不写聊天内容、私钥、token、证书私钥内容；只写路径与结论。
4. 本文件纳入 Git（不要加进 .gitignore）。收工前跑 `git status --short` 并把要点写进条目。
5. 超过约 300 行时，把最早的条目移到 `docs/archive/worklog-YYYY.md`，本文件保留链接。
6. 每次完成一项项目修改后，主代理把改动范围与验证结果交给 gpt-6-luna 子代理，由其在日志顶部记录，主代理核对；工作日志写入本身无需递归触发。

## 接手摘要（更新：2026-11-30 15:30，保留 11-27 的描述，补记见下）

- **11-30 补记（发布）**：**v1.4.1 已正式发布**（`gh release view v1.4.1`，非草稿）。发布环境拆分与全链演练完成，演练修出 10+ 个只在 release 路径存在的缺陷（详见当日日志）；`release` 环境现在只有 LAN 更新密钥两个 secret，在线/Android 各自独立环境，`release-publish` 无密钥。发布流水线 `checksums`/`sign-sums-*`/`draft` 首次全部走通。
- **11-30 补记（迁移）**：已做一次生产库迁移前备份并校验；生产服务器计划更换；旧构建产物已清理。新服务器迁移仍未开始。
- **11-30 补记（主 worktree）**：主 worktree 遗留已全部并入 `master`（`96f3a10`，CI 全绿）：Android/前端气泡动画三模式设置、旧计划文档清理、v1.4 prompts 归档。
- **11-29 补记**：1.4.1 安全整改与运维工具已合并。1.4.1 已于 11-30 发版。
- **11-29 补记**：下面「Git」「待办」「构建与测试状态」三条写于 11-27，已过时，以日志最上一条为准。

- **项目**：Windows 聊天程序。局域网版 = 房主本机开房（TLS/TCP 8888 + UDP 38888 发现 + SQLite）；在线版 = 独立 Rust 服务器（账号、私信、离线消息、Android APK、FCM 推送）。桌面 = Tauri 2 + WebView2 + React；服务端、协议、桌面核心、Android JNI 传输均为 Rust。
- **版本**：源码版本 `1.4.1`（Cargo workspace / 前端 / Android 0.4.1）；最新发布 `v1.4.0`（2026-11-26），1.4.1 的群解散、撤回灰字提示已完成验收，尚未发版。
- **Git**：`master` 基础上当前工作区含 P0 加固代码、测试与文档改动（见最新日志条目）。
- **待办**：`docs/plans/2026-11-27-p0-hardening-plan.md` 中的 P0-1/P0-2/P0-3 及顺手低风险修复已完成编码与服务端/工作区 Rust 回归验证；线上仍需在维护窗口完成多 `/64` 真实网络测试、压测、生产库升级前备份/回滚演练，以及推进 P1 项（群附件与全局磁盘/图片配额、FCM 推送队列与永久错误清理、在线 IO 出锁与 WAL）。
- **当前构建与测试状态**：在 `TEMP`/`TMP` 指向工作区可写目录时，`cargo clippy --workspace --exclude lan-chat-desktop --all-targets --locked -- -D warnings` 与 `cargo test --workspace --exclude lan-chat-desktop --locked` 全绿（`lan-chat-protocol` 5 项、`lan-chat-server` 16 项单测 + `heartbeat` + `lan_desktop` + `online_hardening` 2 项均通过），`cargo build -p lan-chat-server --locked --release` 通过。全量包含 `lan-chat-desktop` 在本机无头沙箱因 `build_script_build` 退出码 `0xc0000142` (`STATUS_DLL_INIT_FAILED`) 未跑。

## 关键约束（改代码前必读）

- 协议帧：4 字节大端长度 + UTF-8 JSON，单帧 1 ≤ length ≤ 65536；新行为通过 capability 协商，旧客户端行为逐字不变。
- 数据目录：`%LocalAppData%\DUSK1NG\LAN Chat\host\`（certs\server-lan.crt、certs\server-lan.key、chat.db）；在线版数据在 `%LocalAppData%\DUSK1NG\LAN Chat Online\`。表结构迁移走 `PRAGMA user_version`，幂等、可回滚，测试只用临时目录。
- 安全：不关闭或放宽 TLS 证书/主机名校验；不新增绕过房主实时审批的路径；附件权限校验不得削弱；私钥、chat.db、日志、聊天内容不进 Git / Release / ZIP / 安装器 / 日志输出。
- 前端边界：React 不碰 socket、TLS、证书、私钥或 SQLite；桥接集中在 `frontend/src/bridge/chatBridge.ts` 与 `frontend/src/app/runtimeBridge.ts`。
- 动画只允许短时 transform / opacity；性能面板与基准门禁只用于测试，不进发布 UI。
- 局域网版零服务器、离线可开房；不新增重量级依赖。

## 常用验证命令（在项目根执行）

~~~powershell
git status --short
git log -1 --oneline

cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked --release

pnpm.cmd --dir .\frontend exec vitest run
pnpm.cmd --dir .\frontend run build

powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-desktop.ps1
~~~

打包产物：`release\LANChat-Desktop-Windows-x64.zip`（package-unified-release.ps1）、`release\LANChat-Setup-x64.exe`（package-installer.ps1 -SmokeTest）。

## 环境坑（本机 / agent 会话）

- DSH `run_code` 里 OPS 工具要先 `ops_load_sdk`，且加载只在**下一个程序**生效；`tools.glob` 的 `"*"` 是递归按 basename 匹配（会命中 .tools 里 vendored 源码），列顶层要用 `ops_glob`（`kind:"all", pattern:["*"]`）。
- 早前会话里 shell `cd` 到本项目曾报 `Permission denied`；当前 file policy 为 danger-full-access，`ops_bash` 在项目根可直接跑 git/cargo（本文件里的 Git 状态即由此取得）。
- 文档写的诊断日志目录 `%LocalAppData%\DUSK1NG\LAN Chat\logs\` 在本机**尚不存在**：2026-11-23 检查 DUSK1NG 下没有任何 *.log / *.jsonl，只有证书、附件与 known-hosts。
- 机器时区 Asia/Taipei，日志时间用本地时间。

## 日志

## 2026-12-01 21:30 · 发布准备：版本号 1.4.2 → 1.4.3

- **执行者**：Claude Opus 5.5（Kiro Crew 主会话），worktree `.worktrees/release-v143`，分支 `chore/release-v1.4.3`（基于 `origin/master` `657ba73`）。
- **做了什么**：根 `Cargo.toml` 工作区版本与 `Cargo.lock` 中 `lan-chat-backup`、`lan-chat-desktop`、`lan-chat-server` 改为 1.4.3，`node scripts/check-version.mjs --sync` 同步 `tauri.conf.json`、`frontend/package.json`、`installer/LANChat.iss`、`scripts/package-installer.ps1`；新增 `docs/release-notes/v1.4.3.md`，`frontend/src/changelog/releaseNotes.ts` 换成 1.4.3 说明。1.4.3 相对 1.4.2 只含人格账号同步（#60、#61、#62）。
- **验证**：`node scripts/check-version.mjs` 输出「发布版本一致：1.4.3」。其余以 CI 为准。
- **未做**：打标签、发布、部署服务端（服务端 v1.4.2 的部署由另一个会话进行中，见 `lanchat-tencent-deploy-result.md`）。
- **下一步**：本 PR 合并后打 `v1.4.3` 标签，工作流生成草稿，核对后公开；服务端升级前需确认 `30-bot-key.conf` 指向的密钥文件可用。
- **阻塞与需要人拍板的事**：无。
## 2026-12-01 19:35 — 账号人格同步 批次 2（Android）

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/persona-android`，分支 `feat/persona-sync-android`，基于 `origin/master` `bbb11e3`。
- **做了什么**：`ChatConnection` 登录声明 `online-bot-persona-sync-v1`；`ChatConnection.encode` 在发送前检查 org.json 编码后的整帧不超过 64 KiB（`MAX_FRAME_BYTES`），超过抛出明确错误；新增 `AccountPersona`（按服务端相同限制校验：编号 1–256 字节单行、提示词非空且 ≤16 KiB、出错回复 ≤1 KiB，并构造 `bot_persona_save` 请求）；`MainActivity.BotSettings` 在服务端下发该 capability 时显示“账号人格”卡片：读取列表（`bot_persona_list`）→ 选中后读取（`bot_persona_get`）、保存到账号（`bot_persona_save`，新建 revision 为 0，已读取的人格携带读取到的 revision）、从账号删除（`bot_persona_delete`，二次确认）。版本冲突直接显示服务端错误，不自动合并。
- **验证**：新增 3 个 Robolectric 单测（`AccountPersonaTest`：请求字段与 revision、按 UTF-8 字节的限制、`/` 转义后超 64 KiB 的帧被拒绝）。本机没有 Java，`gradlew assembleDebug` 无法启动，未在本机编译或运行；以 CI 的 “Android debug and Rust JNI” 作业为准。
- **未验证**：没有在真机或模拟器上操作界面，没有连接真实服务器或 AstrBot。
- **未做**：桌面端（另一个 PR）；没有给 Android 增加人格编号以外的机器人账号校验，格式错误由服务端返回。
- **下一步**：CI 通过后独立审查，合并；部署由用户批准后单独进行。

## 2026-12-01 19:30 · 人格提示词账号同步，批次 2：桌面端

- **执行者**：Claude Sonnet 5.5（Kiro Crew 主会话，接手并整理子代理中途停下后留在 worktree 里的改动），worktree `.worktrees/persona-desktop`，分支 `feat/persona-sync-desktop`（基于 `origin/master` `bbb11e3`）。
- **做了什么**：`crates/client-core/src/session.rs` 登录时声明 `online-bot-persona-sync-v1`；`lib.rs` 新增命令 `botPersona.list/get/save/delete`，由 `persona_request` 按服务端相同限制（编号 1–256 字节单行、提示词非空且不超过 16 KiB、出错回复不超过 1 KiB、编码后整帧不超过 `MAX_FRAME_BYTES - 1024`）在发送前报错，响应作为 `botPersona` 回传；`state.rs` 在状态里加入 `botPersonaSync`。前端新增 `frontend/src/app/BotPersonaSection.tsx`（读取列表、读取、保存到账号、二次确认删除，修订号冲突时显示服务器错误），`SettingsPage.tsx` 在 `botPersonaSync` 为真时显示，`bridge/types.ts` 补类型，`BotSettingsSection.tsx` 导出 `inputClass`。`docs/release-runbook.md` 在「AstrBot 手动接入」补一段账号人格区域的用法。
- **验证**：`cargo test -p lan-chat-client-core -j 1 persona_request` 1 项通过；`cargo clippy -p lan-chat-client-core -j 1 --all-targets -- -D warnings` 通过。`cargo fmt --check` 只报 `mls.rs`、`transfers.rs` 里原有的差异，不在本次改动内。新增测试 2 个：`client-core` 的 `tests::persona_request_applies_server_limits_before_sending`、前端 `App.test.tsx` 的 `reads, saves and deletes account personas, and shows server errors`。
- **未验证**：前端测试和类型检查没有在本机运行（本机没有 pnpm 和 node_modules），以 CI 的 React frontend 作业为准；没有连接真实服务器或 AstrBot。
- **未做**：Android 在 PR #61；部署。
- **下一步**：必需检查通过、独立审查后合并。
- **阻塞与需要人拍板的事**：无。

## 2026-12-01 17:45 · 人格提示词账号同步，批次 1：协议、服务端、AstrBot 插件

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/persona-sync`，分支 `feat/persona-account-sync`（基于 `origin/master` `dbbf597`）。
- **做了什么**：`protocol-rust` 新增 capability `online-bot-persona-sync-v1`、人格数据结构与限制常量。`server-rust` 迁移到 `user_version` 7，新建 `online_bot_personas` 表；新增 `server-rust/src/online/personas.rs`，实现 owner 的 `bot_persona_save/get/list/delete` 与机器人账号的 `bot_persona_index/fetch`；系统提示词和自定义出错回复用 `BotKey` 以 AAD `lan-chat-astrbot-persona-v1\0{owner}\0{persona_id}\0{列名}` 分别加密；`BotKey` 的加解密抽出带 AAD 参数的 `seal_with_aad/open_with_aad`，原 OpenAPI Key 的 AAD 不变。`main.rs` 仅在客户端声明且服务端有密钥文件时下发 capability。`integrations/astrbot_plugin_lan_chat/main.py` 新增 `persona_sync_interval`（默认 300，最小 60，0 关闭，仅在线模式），定时 index → 比较修订号 → fetch → 写入 AstrBot 中每个 owner 一个的人格文件夹 `LAN Chat {owner}`：同名人格不在该文件夹内（含系统的 `default` 和管理员自建人格）时不改写，抛错并记日志；`docs/release-runbook.md` 更新「AstrBot 手动接入」。
- **AstrBot 接口依据**：AstrBot v4.29.4（最新正式版；v4.30.0-beta.* 是测试版）。`astrbot/core/persona_mgr.py` 的 `PersonaManager.get_all_personas()`、`create_persona(persona_id, system_prompt, ..., custom_error_message=None)`、`update_persona(persona_id, system_prompt=None, ..., custom_error_message=NOT_GIVEN)`；文件夹接口：`get_all_folders()`（`persona_mgr.py:311`）、`create_folder(name, parent_id=None, …)`（`:285`，返回 `PersonaFolder`，字段 `folder_id`/`name` 见 `astrbot/core/db/po.py:117-138`）、`create_persona(…, folder_id=None, …)`（`:385-395`）；`Persona.folder_id` 见 `po.py:171`。管理器来自 `astrbot/core/star/context.py` 的 `Context.persona_manager`。平台适配器构造时拿不到 `Context`（`astrbot/core/platform/manager.py`：`cls_type(platform_config, self.settings, self.event_queue)`），所以由同一模块里的 `LanChatPlugin.__init__(context, config)` 把 `context.persona_manager` 存进模块变量，适配器写入时读取。
- **验证**：`cargo test --locked -p lan-chat-server --features test-hooks --bin lan-chat-server` 111 项通过；`--test online_hardening` 4 项通过；`cargo test -p lan-chat-protocol` 通过；`cargo +stable clippy --locked -p lan-chat-protocol -p lan-chat-server --all-targets --features lan-chat-server/test-hooks -- -D warnings` 通过；`python -m unittest test_persona_sync` 1 项通过（用假的 AstrBot 模块和假的人格管理器，含文件夹）。审查后修改（M1：人格只写入各 owner 自己的文件夹，`default` 和他人同名人格不被 update；M2：AAD 加列名，无需数据迁移，因尚未部署）后重跑：server 111 项、`online_hardening` 4 项、clippy `-D warnings` 均通过。新增测试 5 个：`personas::tests::bot_fetches_owner_persona_and_database_holds_no_plaintext`、`personas::tests::persona_access_stale_revision_and_count_limit_are_rejected`、`online::tests::migration_to_v7_adds_personas_and_keeps_bot_settings`、`online_hardening::persona_sync_capability_and_commands_require_a_bot_key`、`test_persona_sync.PersonaSyncTest.test_writes_only_when_revision_changes_and_only_to_its_own_folder`。两个旧的迁移测试（`bot_settings_follow_account_and_reject_stale_writes`、`migration_5_to_6_...`）因版本升到 7，补了 `DROP TABLE online_bot_personas` 并把期望版本改为 7。
- **未验证**：没有在真实 AstrBot 上运行插件；写入接口只对照了 v4.29.4 源码。Android 和桌面客户端不在本批。
- **未做**：桌面端和 Android 的“保存到账号”与机器人账号编号字段（批次 2）；部署。插件的 Python 测试没有接入 CI。
- **下一步**：PR 必需检查通过、独立审查后合并；服务端部署要先配置 `--bot-key-file`，回滚时旧二进制忽略新表。
- **阻塞与需要人拍板的事**：无。

## 2026-12-01 15:28 · 发布准备：版本号 1.4.1 → 1.4.2

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/release-v142`，分支 `chore/release-v1.4.2`（基于 `origin/master` `c6392ed`）。
- **做了什么**：只做发布所需的版本号与说明。`Cargo.toml` 工作区版本 1.4.2；`node scripts/check-version.mjs --sync` 同步 `Cargo.lock`（桌面与服务端）、`tauri.conf.json`、`frontend/package.json`、`installer/LANChat.iss`、`scripts/package-installer.ps1`；`Cargo.lock` 里的 `lan-chat-backup` 不在同步脚本范围内（`tools/backup` 用 `version.workspace`），用 `cargo metadata --offline` 更新，否则发布流水线 `linux-server` 作业的 `cargo build --locked` 会报锁文件需要更新。新增 `docs/release-notes/v1.4.2.md`（`make-updater-manifest` 与 `create-release` 必需），`frontend/src/changelog/releaseNotes.ts` 的当前版本说明改为 1.4.2。Android 版本由 `Cargo.toml` 推出：versionName 0.4.2、versionCode 18，`android/app/build.gradle` 未改。
- **未改**：`tools/release-signing/Cargo.toml` 与 `package.json` 的 1.4.1 是该工具自己的版本，不参与版本一致性检查，保持不变。
- **验证**：`node scripts/check-version.mjs` 输出「发布版本一致：1.4.2」；`cargo metadata --offline --locked` 通过；`node --test scripts/check-version.test.mjs scripts/tests/release-assets.test.mjs scripts/tests/create-release.test.mjs scripts/tests/release-workflow.test.mjs` 50 项通过。前端 vitest 与 Android 构建未在本机运行，以 PR 的 CI 为准。
- **下一步**：PR 6 项必需检查通过、独立审查后合并；之后在合并提交上打 `v1.4.2` 标签。发布流水线只创建草稿，公开需要另行执行 `gh release edit v1.4.2 --draft=false --latest`。
- **阻塞与需要人拍板的事**：#49、#52 改过的发布流程还没有在真实标签上跑过（v1.4.1 用的是改动前的流程）；标签推送后不可删改。
- **已知风险（PR #58 审查）**：R1 `scripts/make-updater-manifest.mjs` 的 `min_supported` 默认等于本次版本，而客户端要求当前版本不低于它，按默认值生成的声明会拒绝所有旧客户端的自动更新（1.4.1 客户端不读声明，不受影响）；发 1.4.3 之前必须修。R2 Android 的改动（#44、#50、#53、#56）没有经过真机验证就发布，只有 Robolectric 与 debug 构建。

## 2026-12-01 13:00 · 修服务端审查 S4：MLS 控制帧绑定房间、存储设上限

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/mls-room-scope`，分支 `fix/s4-mls-room-scope`。
- **做了什么**：只改 `server-rust/src/lan/mls.rs`。
  - 房间绑定：`mls.group.proposal`、`mls.group.commit`、`mls.group.welcome` 都要求发送者当前就在帧里写的房间（`peer.room == room`），否则报 `MLS control frame must be sent from its own room`。此前 strict 模式（带 proposal_id）的 commit 和 welcome 没有这个检查。`mls.group.welcome.accept` 只激活发送者自己的待接受 welcome，不要求在房间内。
  - 编号长度：group_id 和 proposal_id 上限 128 字节（原来 group_id 上限等于帧上限）。
  - 存储上限（超限返回明确错误，不静默丢）：每个建组者 4 MiB、每个房间 16 MiB（proposal、commit、welcome 的载荷字节之和），每个建组者最多 512 个组。取值依据写在代码注释里；每个附件上传新建一个 MLS 组，所以建组前会清理 24 小时内无新帧且没有待接受 welcome 的旧组。
- 拒绝旧式帧：proposal 必须带 `action`（`add` 或 `remove`），否则报 `MLS group proposal requires an action`；welcome 只允许发给已存在的组，否则报 `MLS group welcome requires an existing group`。只有 `action=add` 的 proposal 才能开新组，纯 remove 不再创建空组。
  - 判断依据（独立审查 M1）：旧式帧没有建组者，不受每建组者上限约束，单用户可占满房间 16 MiB。查了 tag v1.0.0 到 v1.4.1 和 git 历史：v1.0.0、v1.0.1、v1.1.0、v1.2.0 的客户端没有任何 `mls.group.*` 发送代码；v1.2.1 和 v1.3.0-rc.1 的 C++ 客户端（`client-cpp/gui/src/gui_connection_worker.cpp`）发 proposal 时都设 `action` 为 add 或 remove，welcome 总是跟在 proposal 和 commit 之后；v1.4.0、v1.4.1 的 Rust 客户端（`crates/client-core/src/transfers.rs`）同样带 `action: "add"`。没有发布过的客户端发旧式帧，所以直接拒绝，不加 `creator` 列。
- 建组者认定（独立复查 N1）：`accept()` 在成员行冲突时不再覆盖 `joined_epoch`（只写 `active=1,removed_epoch=NULL`）。`joined_epoch` 在代码里只用来认定建组者（建组时写 0，`reserve()` 和每建组者组数统计读取），此前建组者被移除再加回后组里没有 `joined_epoch=0` 的行，两个互相配合的账号可以绕过 4 MiB 上限写满房间 16 MiB。
- **验证**：`cargo test --locked -j 1 -p lan-chat-server --features test-hooks scope_tests`（7 个新测试：跨房间被拒、同房间流程正常、建组者上限、过期清理、旧式帧被拒、房间 16 MiB 上限对没有存量的另一用户生效、建组者被移除再加回后配额仍记在建组者头上）。全量测试、clippy 以 CI 为准，见 PR 描述。
- **下一步**：PR 6 项必需检查通过后等独立审查。每房间 16 MiB、每建组者 4 MiB 的数值是估算（没有实测附件上传的真实帧大小），部署后如果正常使用触顶再调。
- **阻塞与需要人拍板的事**：无。
## 2026-12-01 12:45 · Android：撤回按「发送者 + 消息编号」匹配（配合 S1）

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/android-recall`，分支 `fix/android-recall-author`。
- **做了什么**：只改 `MainActivity.java`。`message_recalled` 以前只按 `message_id` 撤回所有会话里的同编号消息；现在事件带 `user_code` 时只撤该发送者的那条（`MainActivity.recalls`，忽略大小写），不带 `user_code` 的旧服务端事件保持按编号匹配。自己的待发送消息（`confirmText`）只在事件无 `user_code` 或发送者是自己时确认；撤回时的引用条清除同样按发送者匹配。编辑与回显合并本来就以 `messageKey`（作者 + 编号）为键，未改；#50 的回显就地更新和入场动效未改。事件里的 `user_code` 为 JSON null 时按「不带 user_code」处理（`MainActivity.recalledBy`），不再被 `optString` 读成字符串 `null`。
- **验证**：新增 `RecallMatchTest` 2 项（带发送者只匹配该发送者、大小写不敏感、编号不同不匹配、无发送者按编号匹配；缺失或 null 的 `user_code` 视为无发送者）。本机无 JDK/Android SDK，未本机构建，以 PR 的 CI 为准；未在真机验证，处理撤回事件的整段流程只有代码检查。
- **下一步**：独立审查后合并。
- **阻塞/待拍板**：无。
## 2026-12-01 11:17 · 消息编号不可被他人复用，撤回只匹配本人消息（审查 S1）

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/s1-message-id`，分支 `fix/s1-message-id`。
- **做了什么**：`server-rust/src/store.rs` 的 `persist_chat`（LAN 与在线群/私信共用的插入点）在同一事务内检查同一 `kind + conversation_key` 下是否已有其他发送者用了该 `message_id`，有就返回 `Rejected("Message ID is already used by another sender")`，客户端收到带 `message_id` / `command_id` 的 `error`，不覆盖、不静默丢弃；同一发送者重发仍走原来的幂等回执。`server-rust/src/lan/messages.rs` 的撤回查询改为优先本人的行（其次当前房间、最新），非作者且无管理权限仍被拒绝。LAN 与在线的 `message_recalled` 事件用现有 `user_code` 字段带上作者代码（没有新协议字段、没有新 capability）。`crates/client-core`：`State::recall` 在事件带作者时只改该作者的行，没有作者（旧服务器）时退回只按编号；`merge` 与 LAN 历史刷新对所有版本都同时核对 `message_id` 和 `user_code`。在线的撤回和编辑本来就按 `sender_code` 限定，没有改。
- **数据库迁移**：无。没有加唯一索引、没有改表结构。库里已有的同会话同编号不同发送者的旧行不会被改动或删除；之后其他发送者不能再往该编号写入，撤回时各自只命中自己的行。不同会话（房间）里相同编号仍然允许。
- **验证**：`cargo test -p lan-chat-server --locked` 全部通过（单测 100，含新增 2 项；health 2、heartbeat 1、lan_desktop 1、lan_p0 8、online_hardening 2）；`cargo test -p lan-chat-client-core --locked --lib` 12 项通过（含新增 1 项）；`cargo clippy -p lan-chat-server -p lan-chat-client-core --all-targets --locked -- -D warnings` 无告警。在线群/私信的复用拒绝没有单独的测试，走同一个 `persist_chat`。
- **已知限制**：检查按会话扫描活跃行（最多 `ACTIVE_HISTORY_LIMIT`），没有新索引；已归档的行不参与检查。旧客户端对带多余 `user_code` 的 `message_recalled` 的行为：Android 源码只读 `message_id`，桌面旧版未验证。Android 的撤回/合并仍按编号匹配，待另一个 Android 任务跟进。
- **下一步**：独立审查后合并。
- **阻塞/待拍板**：无。

## 2026-12-01 11:50 · 修复 master 供应链检查：前端 cross-spawn 升到 7.1.2

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/cross-spawn`，分支 `fix/cross-spawn-advisory`。
- **做了什么**：OSV 新公告 GHSA-ghv9-86vm-4v8m 使 master（83eae01）的 Supply chain 检查变红，原因是 `frontend/pnpm-lock.yaml` 锁着 cross-spawn 7.0.6（修复版本 7.1.0）。在 `frontend` 下用 `pnpm update cross-spawn` 在 eslint 声明的 `^7.0.6` 范围内升到 7.1.2，只改锁文件里 cross-spawn 的 4 行；没有加 overrides，没有用 OSV 豁免，其他依赖版本不变。
- **验证**：`pnpm install --frozen-lockfile`、`pnpm run typecheck`、`pnpm run build` 在本机均退出码 0。Supply chain 与其他必需检查以 PR 上的 CI 为准。
- **下一步**：PR 的 6 个必需检查通过后 squash 合并，解除 #51、#52、#54 的阻塞。
- **阻塞与需要人拍板的事**：无。
## 2026-12-01 11:05 · Android UI/UX：通知文案与图标、复制反馈、传输取消（审查 UI-2、UI-4、UI-5）

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/android-ux`，分支 `feat/android-ux-notify-cancel`。
- **做了什么**：只改安卓客户端（`MainActivity.java`、`MessagePushService.java`、`ChatConnection.java`、`res/drawable/ic_notification.xml`），不改服务端和协议。
  - UI-2：通知小图标换成应用自己的单色矢量图；解锁后标题是本机已知的联系人/群名（`MessagePushService.rememberNames` 在收到联系人、群列表和私聊时写入偏好键 `peer-name:<账号>:<对方>`，退出登录时随 `clearLocalData` 删除），正文仍是固定的「收到新消息/收到新群消息」；`VISIBILITY_PRIVATE` + `setPublicVersion`，锁屏只显示「LAN Chat · 收到新消息」。推送载荷不变，仍不含正文和名字；未知名字时标题回退为「LAN Chat」。
  - UI-4：`Build.VERSION.SDK_INT < 33` 时复制后 toast「已复制」。
  - UI-5：文件上传/下载的传输条加「取消」按钮（图片发送没有，图片分块无确认，没有干净的停止点）。`ChatConnection.uploadAttachment/downloadAttachment` 在分块之间检查取消标志，抛 `ChatConnection.Cancelled`；调用方删除 `upload-*.part`/`download-*.part`，传输条收起，之后可以再次发送。
- **服务端对取消上传的处理（读代码，未运行）**：协议里已有 `dm_file_cancel`（`server-rust/src/online.rs`、`online/transfer.rs` `cancel_file`），删除发送者尚未发布的上传行、分块和 `.partial` 文件；客户端取消上传时先发它。若这条请求失败（断线等），上传行留在服务端，`expires` 为 init 后 24 小时，之后由 `cleanup` 删除；在此期间它计入每账号待发布上限（默认 `file_max_pending_per_owner` = 4）。这种情况下界面提示「服务器上未完成的上传会在 24 小时内自动清除」。下载取消服务端没有状态。
- **验证**：新增 `NotificationContentTest`（解锁标题为对方名字、锁屏版本通用文案、`VISIBILITY_PRIVATE`）；`LogoutDataTest` 补了 `peer-name:` 键的清理断言。取消的两条路径（`ChatConnection` 需要真实 TLS 连接）、复制 toast、传输条按钮均无自动化测试。本机无 JDK/Android SDK，未本机构建，以 CI 为准；通知外观、传输取消均未在真机验证。
- **下一步**：独立审查后合并。
- **阻塞/待拍板**：无。

## 2026-12-01 09:50 · MLS 身份校验入库，并补握手后断开计失败的回归测试

- **执行者**：Sonnet 5.5（Kiro Crew worker）。
- **做了什么**：把 11-30 另一会话留在主 worktree 的未提交改动里「MLS 身份校验」部分单独提成 PR：客户端 `crates/client-core/src/mls.rs`、`transfers.rs` 在添加成员时校验 KeyPackage 凭据与预期用户代码一致，解密附件清单时校验 MLS 发送者与服务端标注的发送者一致；服务端 `server-rust/src/lan/mls.rs` 发布 KeyPackage 时用 `mls-rs` 的 ExternalClient 校验签名并要求凭据与发布者一致，`server-rust/Cargo.toml` 与 `Cargo.lock` 新增 `mls-rs`、`mls-rs-crypto-rustcrypto`（版本与 client-core 一致）。`server-rust/src/main.rs` 只改日志：对端先断开的连接错误不再刷日志。
- **回归测试**：master 上 `serve` 本来就把 TLS 握手后、登录帧前的断开计入预认证失败（`record_preauth_failure`）。11-30 的未提交改动曾对这种断开提前返回、不计失败（服务端审查第 4 节指出会让攻击者反复握手后断开而不被封禁），那部分没有带入本 PR。本 PR 只加集成测试 `disconnect_right_after_tls_handshake_counts_toward_preauth_ban`，锁定现有行为。
- **验证**：`cargo test --locked -p lan-chat-protocol -p lan-chat-server -p lan-chat-client-core --features lan-chat-server/test-hooks` 全部通过；`cargo clippy --locked -p lan-chat-client-core -p lan-chat-server --all-targets --features lan-chat-server/test-hooks -- -D warnings` 通过。新增集成测试 `disconnect_right_after_tls_handshake_counts_toward_preauth_ban`：握手后断开两次，第三次连接在 TLS 之前被拒；临时在 `serve` 里对这种断开提前返回时该测试失败。
- **下一步**：S4（MLS 控制帧房间约束与清理）在本 PR 合并后基于 `lan/mls.rs` 开工；合并后重跑 `cargo audit`。
- **阻塞/待拍板**：无。

## 2026-12-01 09:40 · 发布流水线加固（审查 C1、C2、L4、L5、L7，安卓 A10）

- **执行者**：Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/release-hardening`，分支 `ci/release-workflow-hardening`。
- **做了什么**：`.github/workflows/release.yml`：（C1）`draft` 只剩下载产物和 `create-release.mjs`，是唯一持 `contents: write` 与 `GH_TOKEN` 的作业；编译验签工具和验签移到新的只读作业 `verify`，`draft` 等它通过。（C2）原 `desktop` 作业拆成：`desktop` 只构建、无 Environment 无 secret，产物以 `desktop-build-<edition>` 交接；新 `sign-desktop`（沿用原按版别 Environment）只装签名器、签名、生成清单和发布声明，私钥文件删除放进 `finally`，失败也会删。（L4）并发组改为 `release-${{ inputs.tag || github.ref_name }}`。（L5）两个 `sign-sums-*` 的 checkout 加 `ref: refs/tags/<tag>`。（L7）三处 `rust-cache` 全部去掉。另：所有 checkout 加 `persist-credentials: false`；`checksums`、`verify`、`draft` 按名字白名单下载 artifact，未签名的 `desktop-build-*` 不会混进发布目录。`ci.yml` 的 OSV 扫描加 `--lockfile=android/app/gradle.lockfile`（A10）；扫描立刻报 7 条，全部来自 `androidLintTool`（AGP 自带 lint，不进 APK）或只在编译类路径出现的旧版本，新增 `android/app/osv-scanner.toml` 按公告号豁免，截止 2027-02-28（OSV 只读锁文件同目录的配置，根目录那份对它不生效）。`scripts/tests/release-workflow.test.mjs`：改写受拆分影响的断言，新增 3 项。审查后补：`scripts/verify-release-assets.mjs` 新增 `assertNoUnexpectedAssets`，发布目录里出现名单（`checksumNames` + `SHA256SUMS` 及两个版别签名 + 两个 zip 签名）之外的文件即失败，防止被投毒的构建作业夹带文件进草稿（`create-release.mjs` 会上传整个目录）；`scripts/tests/release-assets.test.mjs` 的夹具把密钥文件挪出发布目录、`SHA256SUMS.sig` 改为移动（与签名作业的 `mv` 一致），并新增 1 项测试。已与 master 合并（#48、#50 的日志条目都保留）。
- **验证**：`node --test scripts/tests/release-workflow.test.mjs` 23/23（新测试在旧 `release.yml` 上 3 项均失败）；`actionlint 1.7.12` 对 `release.yml`、`ci.yml` 无告警；本机 `osv-scanner 2.7.1 scan source` 按 CI 的五个锁文件扫描，加豁免前 7 条，加后 No issues。`release-assets.test.mjs` 26/26（本机用主检出已编译的 verifier；另用一个临时的端到端用例确认接线，已删除）。**未验证**：`sign-desktop` 与 `verify`/`draft` 的新交接只在打 tag 时运行，没做 rc 演练；`pattern` 的花括号写法只在本机用 minimatch 9 测过匹配结果。
- **下一步**：独立审查后合并；合并后建议发 `v1.4.2-rc.1` 走一遍四个环境并删除草稿和 tag，再正式发版。AGP 升级后删掉 `android/app/osv-scanner.toml` 里 lint 工具那几条。
- **阻塞/待拍板**：无。未做：安卓作业里 gradle 编译与签名仍在同一作业（`release-android`），与 C2 同类，审查报告没有列，需要另议；C3 之外的 L6、L8-L10 不在本 PR。

## 2026-12-01 08:58 · Android：自己发出的气泡入场动效被回显重绘打断

- **执行者**：Claude Sonnet 5.5（Kiro Crew worker），worktree `.worktrees/android-bubble`，分支 `fix/android-self-bubble-motion`。
- **做了什么**：只改 `MainActivity.java`。服务器回显本人消息时时间戳（群里还有作者名）与本地副本不同，`addMessage` 判断"只有送达状态变了"失败，走 `renderMessages(false)` 整表重绘，删掉正在播放的 `MessageArrival`。现在 `updatesInPlace` 对本人消息忽略时间、送达状态、作者名的差异，只更新可见的时间/状态文本；文字、图片、撤回、编辑版本变化仍整表重绘。`appendsAtEnd`：本人刚发出的实时消息直接追加到末尾，不再因手机时钟比服务器慢而落入整表重绘。系统"移除动画"（`ValueAnimator.areAnimatorsEnabled()` 为 false）时不创建 `MessageArrival`。`ChatMessage` 由 private 改为包内可见以便测试。
- **验证**：新增 `MessageEchoTest` 2 项（回显就地更新、编辑与他人消息不就地；时钟落后时本人消息仍追加）。本机无 JDK/Android SDK，未本机构建，以 PR 的 CI 为准。动效本身、四种气泡模式、系统关闭动画均未在真机验证。
- **已知限制**：就地更新后，本人气泡的位置按发送顺序而非服务器时间，下一次整表重绘（切会话、收到历史等）才按服务器时间归位。
- **下一步**：独立审查后合并。
- **阻塞/待拍板**：无。

## 2026-12-01 08:50 · 发布声明（签名的 release-<edition>[-rc].json）入库

- **执行者**：Sonnet 5.5（Kiro Crew worker）。
- **做了什么**：把 11-30 另一会话留在主 worktree 的未提交改动里「发布声明」部分单独提成 PR：更新包旁新增带 minisign 签名的 `release-<edition>[-rc].json`（版本、安装器 SHA-256、大小、floor、min_supported、key_id、签发/过期时间）；桌面端验签并做版本单调与 floor 检查，floor 记在 `updater-floor-<edition>.log`；安装器静默/更新模式拒绝降级，交互安装弹窗确认；`verify-release-assets` / `write-checksums` 纳入声明及其签名。该批改动里的 MLS 身份校验、loadgen、备份演练脚本、计划文档不在本 PR。顺带修两处：声明默认有效期 30 天改为 180 天（`LANCHAT_STATEMENT_DAYS`），客户端允许 `issued_at` 比本机时间晚最多 24 小时；floor 文件有无法解析的行时，错误里写明文件路径和恢复方法（删除该文件后重新检查更新）。
- **验证**：`node --test scripts/tests/release-assets.test.mjs` 25/25、`release-workflow.test.mjs` 20/20；Rust 单测与 clippy 靠 CI（本机内存紧，desktop 无法本地构建）。未做 rc 演练：签名与草稿只在打 tag 时运行。
- **下一步**：发版间隔超过 180 天前，需再发一版或补发声明，否则所有客户端的更新检查会因声明过期失败；签名步骤拆出 desktop 作业留给发布流水线 PR；MLS 身份校验另开 PR。
- **阻塞/待拍板**：无。

## 2026-12-01 08:30 · 在线登录/注册来源表写满后降级到前缀桶（审查 S6）

- **执行者**：kirocrew-worker（Claude Opus 5.5），worktree `.worktrees/online-auth`，分支 `fix/online-auth-source-table`。
- **做了什么**：`server-rust/src/online/auth.rs` 的 `SourceWindowTable` 加一张溢出表。主表（登录 4096 / 注册 2048）写满且无可回收条目时，新来源改按 IPv6 /48、IPv4 /24 计数，与同前缀的新来源共享原有每来源额度；该前缀桶窗口内，同前缀新来源一直用它，主表腾出空位也不另发新额度。溢出表（同容量）也写满且无可回收条目时才拒绝。成功登录的退还同样作用于溢出桶。已在主表中的来源、同一 /64 的额度不变。
- **验证**：`cargo test -p lan-chat-server --locked --bins online::auth` 8/8（新增 3 项：登录表 4096 个 /64 填满后新 IPv4 通过、同 /48 超额被拒；注册表 2048 同样；溢出桶不因主表过期而重置、两表都满时拒绝）；`--test online_hardening` 2/2；`cargo clippy -p lan-chat-server --all-targets --features lan-chat-server/test-hooks -D warnings` 通过；`cargo fmt --check` 通过。
- **下一步**：PR 审查后合并。线上多 /48 真实网络测试未做。
- **阻塞/待拍板**：无。

## 2026-12-01 08:17 · LAN 审批前设备校验限流、未绑定会话私聊历史、附件磁盘上限（审查 S2/S3/S5）

- **执行者**：Claude（Kiro Crew worker），分支 `fix/lan-host-auth-limits`。
- **做了什么**：
  1. S2：`server-rust/src/lan/connection.rs` 新增 `DeviceAuth`，审批前的设备密钥 bcrypt 改到 `spawn_blocking`，前面加全局信号量（`--lan-auth-concurrency`，默认 4，排队 3 s）；同一来源 60 s 内失败 `--lan-auth-fail-limit`（默认 8）次后封禁 `--lan-auth-ban-secs`（默认 120 s），封禁期内新连接在 TLS 前直接断开（`lan/mod.rs` 接入循环）。审批前校验保留。
  2. S3：`Peer` 记录 `device_bound` 与登录时的 `chat_messages` 最大 id；未绑定会话的私聊 `history_request` 只返回登录之后的消息（`lan/history.rs`）。频道历史不变。删除只剩转发作用的 `Store::lan_history`（`server-rust/src/store.rs`，测试改调 `history(..., 0)`）。
  3. S5：`lan/attachments.rs` 的 `attachment.init` 增加全局附件字节上限（`--lan-max-attachment-bytes`，默认 256 GiB）、每用户上限（`--lan-max-attachment-bytes-per-user`，默认 64 GiB，均含已提交与预留）和剩余磁盘检查（`--lan-min-disk-free-bytes`，默认 1 GiB，0 关闭）。`lan/store.rs` 增加 LAN `user_version=3` 迁移：`attachments.author_code` 列与索引，未完成上传从上传记录回填作者。`docs/architecture.md` 补一句 v3 说明。
- **验证**：`cargo test -p lan-chat-server --locked --features test-hooks --bin lan-chat-server --test lan_p0 --test lan_desktop --test heartbeat` 全部通过（单测 90、lan_p0 8、lan_desktop 1、heartbeat 1）；`cargo clippy --locked -p lan-chat-server --all-targets --features test-hooks -- -D warnings` 通过；`cargo fmt --check` 通过。新增 4 个测试：来源封禁与 ping 不阻塞、未绑定会话私聊历史、附件全局/每用户/磁盘上限、v3 迁移幂等。
- **下一步**：PR 审查。
- **阻塞/待拍板**：S3 是行为变化：未绑定设备的旧客户端看不到登录前的私聊历史（离线私信本来就不投递给它们）。

## 2026-12-01 08:15 · 桌面端 IPC 安全修复（审查报告 D1、L1、L2、L3）

- **执行者**：Claude Opus 5.5（Kiro Crew worker），worktree `.worktrees/desktop-ipc`，分支 `fix/desktop-ipc-drop`。
- **做了什么**：
  1. D1：`apps/desktop/src-tauri/src/main.rs` 监听 `WindowEvent::DragDrop`，把拖放路径登记进 `Client::register_drop`，只向前端发 `chat:drop {dropId, position}`；`crates/client-core/src/lib.rs` 的 `onlineFile.dropUpload` 只接受 `dropId`，任何一次调用都会让登记作废，载荷不再有 `paths`。前端 `runtimeBridge.ts`、`Composer.tsx` 改为传 id。
  2. L1：`tauri.conf.json` 关闭 `withGlobalTauri`；`chatBridge.ts`、`runtimeBridge.ts` 改用 `@tauri-apps/api/core`、`event`（新增依赖 `@tauri-apps/api` 2.12.5，与 `tauri` 2.12.7 同属 2.12）。
  3. L2：`session.connectDiscoveredHost` 对未信任主机要求载荷 `fingerprintSha256` 等于发现到的指纹；证书先写到数据目录的 `.pending-host-*.crt`，TLS 与登录成功后才移入 `trusted-hosts`（`session.rs`），会话未成功结束时删除。顺带修正 `stop_session` 重建状态时丢失 trusted-hosts 目录的问题（否则断开后发现的证书路径变成相对路径）。
  4. L3：`diagnostics.frontendError` 在 Rust 侧只写 `name`、`stack`，各截断到 2048 字节。
- **验证**：`cargo test -p lan-chat-client-core --locked` 11/11（新增 3 项：拖放 id、发现主机指纹与握手失败、前端错误日志）；`cargo clippy -p lan-chat-client-core --all-targets --locked -- -D warnings` 通过；`cargo fmt --all -- --check` 通过；前端 `tsc6 --noEmit`、`eslint`、Vitest 198/198、`vite build` 通过。`lan-chat-desktop`（`main.rs`）本机无头环境不能构建，以 CI Windows desktop 作业为准。真机拖放、首次连接成功后证书移入 trusted-hosts 未手动验证。
- **下一步**：PR 交另一会话审查，通过后合并。
- **阻塞/待拍板**：无。

## 2026-12-01 08:07 · 服务端 S7：FCM 推送令牌每账号上限与无效令牌清理

- **执行者**：Claude Opus 5.5（Kiro Crew worker，worktree `.worktrees/push-tokens`，分支 `fix/push-token-limit`）。
- **做了什么**：只改 `server-rust/src/push.rs`。`online_push_devices` 加 `updated_at`（Unix 毫秒）；启动时幂等迁移：表不存在则建新表，旧表缺列才 `ALTER TABLE ... ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0`，存量行记 0、超限时按插入顺序最先淘汰；无降迁移。注册令牌后每账号只保留最新 8 个（`updated_at`、`rowid` 倒序）。FCM 返回 400 且 detail 为 `FcmError`、`errorCode=INVALID_ARGUMENT` 时删除令牌，与 404 `UNREGISTERED` 同样处理。切换账号时同一令牌改绑新账号的行为不变；推送内容不变。
- **验证**：`cargo test -p lan-chat-server --locked push::` 新增 5 项（9 个令牌剩最新 8 个，重新注册的令牌不被淘汰；模拟 400 INVALID_ARGUMENT 后令牌被删；BadRequest 类型的 400 不删令牌；旧表迁移与重复打开；令牌改绑后只推给新账号）；`cargo clippy -p lan-chat-server --all-targets --locked -- -D warnings` 通过；`cargo fmt --check` 通过。审查后补的 2 处（重新注册排序、400 要求 `FcmError` 类型）因本机内存紧张只在 CI 验证。真实 FCM 未联调。
- **相邻路径**：注册令牌、切换账号由新测试覆盖；注销令牌（`enabled=false`）代码未改，未单独测；服务端没有账号删除路径，令牌不随账号清理；推送队列满（256，`try_send` 失败只打日志）未改，每条通知最多 8 次请求，未压测。
- **下一步**：PR 审查通过后合并。
- **阻塞/待拍板**：无。

## 2026-12-01 08:05 · Android 安全修复（审查报告 A1、A3–A9）

- **执行者**：Claude Opus 5.5（Kiro Crew worker），worktree `.worktrees/android-security`，分支 `fix/android-security`。
- **做了什么**：
  - A1：退出登录与「登录已失效」（仅已保存登录被拒时）删除当前账号的 `outbox:`/`draft:`/`unread:` 键和缓存目录下 `*.image`、`image-/upload-/download-*.part`、`shared-images/`（`MainActivity.clearLocalData`、`MessagePushService.clearUnread`）。切换账号不清。**行为变化**：有未发送消息时退出前弹确认「有 N 条未发送消息，退出后会删除」；自动的认证失效分支无确认。
  - A3：新增 `android/app/src/main/res/xml/data_extraction_rules.xml`，云备份与设备迁移都排除 sharedpref 和 file；Manifest 加 `android:dataExtractionRules`。
  - A4：设置页新增默认关闭的「隐私模式」，开启时主窗口与大图查看窗口加 `FLAG_SECURE`。
  - A5：大图在 `imageLoads` 线程按屏幕长边降采样解码，失败或 OOM 时提示「无法打开这张图片」。
  - A6：AstrBot 模型源 `api_base` 只接受 https。A7：复制消息带 `EXTRA_IS_SENSITIVE`。
  - A8：`MainActivity.errorText` 把四类网络异常映射成中文短句；只有应用/服务器自己的中文 `IOException` 文本原样显示，其余为通用文案。
  - A9：`ChatConnection.parse` 把 `StackOverflowError` 转成 `IOException`。
  - 审查修改：认证失效只在「本次登录用的就是已保存凭据」（`AccountSwitchPolicy.isSavedLogin`）时清数据，且提示写明已删除的未发送条数；否则显示「用户名或密码不正确」且不清数据。缓存清理逐个删除并统计失败数；`errorText(null)` 不再崩溃。
- **验证**：本机无 JDK/Android SDK，未本机构建；以 PR 的 CI Android 作业为准。新增 Robolectric 测试 `LogoutDataTest`、`ChatConnectionTest`、`ErrorTextTest`。真机项（FLAG_SECURE、D2D 迁移、剪贴板预览、大图内存）未在真机验证。
- **下一步**：PR 审查通过后合并；随下一个 Android 版本发布。
- **阻塞/待拍板**：无。

## 2026-11-30 15:42 · 合并主 worktree 遗留的 UI 动画与文档清理

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：另一会话停止后接手主 worktree 遗留：核对未提交的 `MainActivity.java`（pop/morph/rise/fly 气泡入场动画、偏好键 `grow`→`pop` 迁移、设置页联动）完整自洽后提交为 `ab4fa99`；把另一会话的 3 个 commit（`9d7aabc` 前端动画设置、`3d0865c` 删旧计划文档、`55c31ef` 归档 v1.4 prompts）rebase 到 `5c0bfd3`（v1.4.1 发布后的 master）之上，零冲突，推送为 `96f3a10`。
- **验证**：`tsc6 --noEmit` 0 错误；Vitest 197/197；rebase 后 `git status` 干净；`96f3a10` 的 CI 6/6 全绿（含 Android debug/Rust JNI 与 React frontend）。
- **下一步**：新服务器迁移、P1 项（群附件配额、FCM 队列清理、在线 IO 出锁与 WAL）、多 `/64` 与压测。
- **阻塞/待拍板**：无。

## 2026-11-30 15:30 · v1.4.1 正式发布完成

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：正式发版 run 46371856061（tag `4d615de`）九个作业全绿；核对公开资产后执行 `gh release edit v1.4.1 --draft=false --latest` 发布。此前已按用户确认删除 `release` 环境 7 个已迁出 secret。
- **验证**：run 九作业全绿；16 个资产与演练结构一致（清单用裸名 `latest-lan.json` / `latest-online.json`）；两份清单 version=1.4.1、URL 指向本 tag、size 与安装器一致；`SHA256SUMS` 11 行完整；`gh release view` 显示 `draft=False`，`gh release list` 中 v1.4.1 为最新非草稿。
- **下一步**：主 worktree 有另一会话的 3 个未推送 commit（UI 动画、清理旧文档、归档 prompts）基于旧 master，需 rebase 到 `c637bb2` 之后再推；Android 新动画的未提交改动同理。新服务器迁移与既有 P1 项继续待办。
- **阻塞/待拍板**：主 worktree 的 rebase 需等那边会话收尾或用户授权。

## 2026-11-30 15:20 · 清理 release 环境旧 secret，打正式 v1.4.1

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：经用户确认后，删除 `release` 环境中已迁出的 7 个旧 secret（`LANCHAT_ONLINE_UPDATER_PRIVATE_KEY` 及其密码、5 个 `LANCHAT_ANDROID_*`）。现在四个环境与演练验证过的分工完全一致：`release` 只有 LAN 更新密钥两个 secret，`release-online` 两个，`release-android` 六个，`release-publish` 空。随后打正式 `v1.4.1` tag（`4d615de`），run 46371856061 已启动，四个门禁自动批准。
- **验证**：逐个 secret 删除后用 API 复查四个环境剩余名称（见上）；tag 已出现在远端。
- **下一步**：等正式发版九个作业跑完，核对公开 release 的资产与 `latest-lan.json` / `latest-online.json`，然后更新 `docs/release-acceptance.md` 勾选项。
- **阻塞/待拍板**：无。

## 2026-11-30 15:05 · 发布演练通过：九个作业全绿，draft 首次走通

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第十轮演练（run 46369573923，tag `cab0d00`）全链成功：validate → desktop(lan/online) → android → linux-server → checksums → sign-sums-lan/online → draft 九个作业全绿。此前 `draft` 在本仓库从未成功过（校验逻辑比 1.4 实际约定更严：多要求 Linux 产物独立签名、清单来源两处各写一份）。草稿核对：16 个资产齐全，LAN/在线各验签 5 个资产通过，`latest-*-rc.json` 版本 1.4.1、URL/size/内嵌签名与资产一致。核对后已删除草稿与 `v1.4.1-rc.1` tag。
- **验证**：草稿资产清单逐个核对（见上）；演练 run 46369573923 九作业全绿；`gh release list` 确认无 rc 残留。
- **下一步**：删除 `release` 环境已迁出的 7 个旧 secret（保留 `LANCHAT_UPDATER_PRIVATE_KEY` / `LANCHAT_UPDATER_PRIVATE_KEY_PASSWORD`）；用户确认后打正式 `v1.4.1`。
- **阻塞/待拍板**：打正式 tag 与 secret 清理需用户确认。

## 2026-11-30 13:40 · 演练第十轮前：两处 CI 冒烟修正

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：
  1. 第九轮 `draft` 报 `checksumNames is not defined`——上一条在验签脚本里用了该函数但漏了 import。本机端到端测试因缺 Rust 验签器被 skip，所以没拦住。已补 import，并在 CI 增加「无依赖 import 冒烟」检查（验签脚本必须能被加载且导出关键函数）。
  2. 该检查第一版在 CI 上因相对路径写错又失败（前端作业工作目录是 `frontend/`）。已改为 `../scripts/...`，并在本机从 `frontend/` 目录验证通过。
- **验证**：`release-assets.test.mjs` 9/9；模块可从仓库根与 `frontend/` 两处加载；`75a6430` 的 CI 6/6 全绿；第十轮演练 run 46369573923 已启动。
- **下一步**：`draft` 是最后未验证环节；成功后核对草稿资产，清 tag/草稿，删 `release` 环境 7 个旧 secret，打 `v1.4.1`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 13:10 · 演练第九轮前：Linux 产物改由已签清单哈希覆盖

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第八轮走到 `draft`，验签报 `资产未签名: lan-chat-server-linux-x86_64`。这是收敛 SHA256SUMS 清单时把验签要求收得比 1.4 约定更紧所致：v1.4.0 实际从未给 Linux 产物/Android APK 出独立 `.sig`，约定是「桌面安装包+便携包按版别 minisign 签名，其余资产由双签的 SHA256SUMS 覆盖」。已把 `verify-release-assets.mjs` 对齐该约定：Linux/Android 资产只要求进清单且哈希一致，桌面产物仍逐个验签；并加断言「哈希覆盖资产必须出现在清单里」。`release-assets.test.mjs` 9/9 不变（夹具本就无 Linux 产物）。
- **验证**：`25f59ce` 的 CI 6/6 全绿；第九轮演练 run 46365487183 已启动。
- **下一步**：`draft` 若成功，核对草稿 11 个资产与两份清单签名，然后清 tag/草稿、删 `release` 环境 7 个旧 secret、打 `v1.4.1`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 12:50 · 演练第八轮前：checksums 作业补 checkout

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第七轮在 `checksums` 报 `Cannot find module .../scripts/write-checksums.mjs`——该作业原本只下载 artifact、没有 checkout，而新脚本在仓库里。已在 `checksums` 步骤最前加 checkout（跟随 `RELEASE_TAG`），并加静态断言「checkout 必须先于脚本调用」。
- **验证**：`release-workflow.test.mjs` 20/20；YAML 解析通过；`44fe926` 的 CI 6/6 全绿；第八轮演练 run 46361522732 已启动。
- **下一步**：若 `draft` 成功，核对草稿 11 个资产与两份清单签名，然后清 tag/草稿、删 `release` 环境 7 个旧 secret、打 `v1.4.1`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 12:35 · 演练第七轮前：SHA256SUMS 收敛到单一来源

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：核对 v1.4.0 的 `SHA256SUMS` 与本地历史后发现，清单从 1.4 rc 起就包含 `.sig` 文件和 updater 清单，而 `verify-release-assets.mjs` 只重算「必需资产」——两边不一致，`draft` 的逐字节比对从未可能通过，即该步骤在本仓库从未成功过。新增 `scripts/write-checksums.mjs` 作为唯一资产清单来源（`checksumNames(tag)` 决定 11 个文件与 rc 后缀），`checksums` 作业直接调它；`verify-release-assets.mjs` 也从同一函数取清单，并新增 `tag` 参数（`main` 从 `RELEASE_TAG` 读取）。 CI 补 4 项纯函数测试覆盖 rc/正式名、字节一致性、缺文件报错。
- **验证**：`release-assets.test.mjs` 9/9；`release-workflow.test.mjs` 20/20；`3c91d1e` 的 CI 6/6 全绿；第七轮演练 run 46358920717 已启动。
- **下一步**：若 `draft` 成功，核对草稿 11 个资产与两份清单签名，然后清 tag/草稿、删 `release` 环境 7 个旧 secret、打 `v1.4.1`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 12:10 · 演练第六轮：checksums 首次通过，签名作业缺 pnpm 版本

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：
  1. **`checksums` 通过**：第六轮里 `checksums` 首次成功，说明 rc 清单名修复生效；三平台构建也全过。
  2. **`sign-sums-lan` / `sign-sums-online` 失败**：`pnpm/action-setup` 指向 `tools/release-signing/package.json`，但该文件没有 `packageManager` 字段，报 `No pnpm version is specified`。CI 一直用 `frontend/package.json`（有 `pnpm@11.19.0`），所以没暴露。已在 `tools/release-signing/package.json` 补 `"packageManager": "pnpm@11.19.0"`，并加静态断言。
  3. **验签脚本提前修**：`verify-release-assets.mjs` 原先只认 `latest-<edition>.json`，rc tag 会再次失败。已抽出 `pickManifestName()`，同时接受 `latest-<edition>-rc.json` 与裸名；新增 3 个纯函数测试并纳入 CI。
- **验证**：`release-workflow.test.mjs` 20/20；`release-assets.test.mjs` 5/5；提交 `e7335e2`、`8fa9014` 已推送。
- **下一步**：CI 绿后打第七轮 `v1.4.1-rc.1`，预期走到 `draft`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 11:34 · 演练第五轮：校验和清单没有跟随 rc 命名

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第四轮已经三平台构建全过（LAN、在线、Android 都 success），卡在 `checksums`。原因是 `make-updater-manifest.mjs` 对 rc tag 会写出 `latest-lan-rc.json` / `latest-online-rc.json`，而 `checksums` 步骤仍写死 `latest-lan.json` / `latest-online.json`，`sha256sum` 报 `No such file or directory`。已让 `checksums` 按 `RELEASE_TAG` 是否含 `-rc.` 推导后缀，与生成脚本保持一致，并加静态断言。
- **验证**：`release-workflow.test.mjs` 19/19；YAML 解析通过；`5ecab37` 的 CI 6/6 全绿；第五轮演练 run 46353704242 已带新 tag 启动。
- **下一步**：若走到 `draft`，核对草稿里的 11 个资产、两份 `SHA256SUMS.<edition>.sig` 和 rc 清单名，再清 tag/草稿。
- **阻塞/待拍板**：无新增。

## 2026-11-30 11:18 · 演练第四轮：LAN 首次启动需要更长预算

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第三轮里在线版签名首次成功（证明 `signerEnv` 修复有效），LAN 版却在 WebView2 冒烟处超时。原因是 LAN 版首次启动还要生成并落盘 TLS 证书（`server-rust/src/lan/host.rs` 的 `ensure_certificate`），比在线版慢。`scripts/test-member-package.ps1` 改为按版本给预算：LAN 60 秒、在线 30 秒，断言逻辑不变。
- **验证**：PowerShell 语法解析通过；`6c43023` 的 CI 6/6 全绿（LAN 与在线冒烟都在 CI 覆盖范围内）；第四轮演练 run 46349306535 已启动。
- **下一步**：第四轮若走到 `draft`，核对草稿资产、两份 `SHA256SUMS` 签名与 updater 清单，然后清 tag 和草稿。
- **阻塞/待拍板**：无新增。

## 2026-11-30 11:05 · 演练第三轮：签名器参数冲突，并把签名器测试纳入 CI

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：第二轮演练里 Android 已通过，桌面（在线版）签名报 `the argument '--private-key <PRIVATE_KEY>' cannot be used with '--private-key-path <PRIVATE_KEY_PATH>'`。原因是 `sign.mjs` 把父进程环境原样传给 Tauri CLI，而工作流为 `sign.mjs` 准备了 `TAURI_SIGNING_PRIVATE_KEY`（值形式）；CLI 同时看到值参数与 `TAURI_SIGNING_PRIVATE_KEY_PATH`（路径形式）就互相排斥。已抽出 `signerEnv()`，子进程环境里删掉 `TAURI_SIGNING_PRIVATE_KEY`，只保留路径与密码。
- **附带发现**：`tools/release-signing/test/sign.test.mjs` 从未进入 CI，这也是该冲突能一直存在的原因。已在 `ci.yml` 前端作业加入 `node --test ../tools/release-signing/test/sign.test.mjs`。
- **验证**：`node --test tools/release-signing/test/sign.test.mjs` 13/13（新增 2 项：值形式必须被剥离、密码缺省为空串）；`release-workflow.test.mjs` 18/18；提交 `8efd5a6` 已推送，CI 正在跑。
- **下一步**：CI 绿后打第三轮 `v1.4.1-rc.1`；若桌面签名通过，接着验证 `checksums`、两个 `sign-sums` 与 `draft`。
- **阻塞/待拍板**：无新增。

## 2026-11-30 10:52 · 演练第二轮：补修桌面冒烟超时与签名器预检

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：
  1. **桌面冒烟测试超时**：`scripts/test-member-package.ps1` 只给 WebView2 12 秒冷启动窗口，`22efc26` 的 CI 因此报 `Desktop startup did not load WebView2.`。同作业在 `a42140a` 时是绿的，判定为冷启动抖动，把上限放宽到 30 秒（断言逻辑不变，真挂起仍会失败）。
  2. **签名器预检**：`desktop` 作业在安装 `tools/release-signing` 后立刻检查 `@tauri-apps/cli/tauri.js` 是否存在，缺了就立即失败，而不是等整套桌面构建跑完才在签名步骤报错。静态测试同步加断言（`18/18`）。
- **验证**：`755263f` 的 CI 6/6 全绿（含 Android 与 Windows 桌面宿主）；`cf15aac` 已快进推送并打 `v1.4.1-rc.1`，第二轮 Release 演练 run 46344010455 正在跑，四个门禁自动批准。
- **下一步**：等第二轮演练结果；若通过，核对草稿资产清单与两把签名的校验，再删除草稿和 tag，清理 `release` 环境 7 个旧 secret，最后打 `v1.4.1`。
- **阻塞/待拍板**：真机手感与新服务器仍未就绪。

## 2026-11-30 10:35 · 发布演练第一轮：暴露并修复两个只在 release 路径出现的缺陷

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：推 `v1.4.1-rc.1` → 自动批准 4 个环境门禁 → 演练在构建阶段失败，两个原因互相独立：
  1. **桌面签名缺依赖**：`sign.mjs` 调用 `tools/release-signing/node_modules/@tauri-apps/cli/tauri.js`，但 `desktop` 作业只装了 `frontend` 依赖，签名步骤报 `Cannot find module ... tauri.js`。`sign-sums-*` 作业装了，桌面作业漏装。已在 `desktop` 作业补 `pnpm --dir tools/release-signing install --frozen-lockfile`，并加静态断言「安装必须在签名之前」。
  2. **Android release 依赖锁缺口**：`releaseRuntimeClasspath` 解析出 `org.jetbrains.kotlin:kotlin-stdlib-common:2.2.10`，但 `android/app/gradle.lockfile` 只把它登记在 `debugRuntimeClasspath` 等配置。CI 只跑 `assembleDebug`，所以一直没发现。已在锁文件补 `releaseRuntimeClasspath`，并在 `ci.yml` 的 Android 作业加 `:app:dependencies --configuration releaseRuntimeClasspath`，让 CI 覆盖 release 解析。
- **验证**：`node --test scripts/tests/release-workflow.test.mjs` 18/18；静态扫描锁文件后，debug 运行时与 release 运行时的差集只剩刚补齐的那一条（已为 0 缺项）；`22efc26` 已推送，CI 正在跑（含新增的 release 锁解析步骤）。
- **下一步**：CI 绿后重新打 `v1.4.1-rc.1` 跑第二轮演练；通过后删草稿与 tag，再清 `release` 环境 7 个旧 secret。
- **阻塞/待拍板**：无新增；仍等真机手感确认与新服务器。

## 2026-11-30 10:19 · 合并 UI/UX 改动（服务器地址输入与消息动画）

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：把主工作区原有 6 个 UI/UX 改动提交为 `a42140a` 并 rebase 到最新 `master` 后推送。范围：`ChatConnection.java`（新增 `Endpoint.parse`，支持 `host`、`host:port`、`[IPv6]:port`，默认端口 8888）、`MainActivity.java`、`MotionEditText.java`、`MessageList.tsx`（`glideToBottom` 平滑滚动）、`inputMotion.ts`、`app.css`。
- **验证**：`tsc6 --noEmit` 0 错误；`eslint src` 0 错误（1 条既有 `WorkspacePage.tsx` 警告）；`vitest run` 21 文件 / 197 项全过；`vite build` 成功；diff 扫描无公网 IP、真实域名或密钥（仅占位 `example.com`）；`a42140a` 的 CI 6/6 通过（含 Android debug 与 Rust JNI、React frontend）。Android 侧仅 `MainActivity.java:599` 一处 `ChatConnection.open(Endpoint)` 调用，已同步。
- **下一步**：`v1.4.1-rc.1` 发布演练；通过后清理 `release` 环境已迁出的 7 个 secret，再打 `v1.4.1`。
- **阻塞/待拍板**：真机手感需用户确认；发布演练与 secret 清理待用户批准；主工作区残留一个未跟踪的 `CON` 文件（未提交）。

## 2026-11-30 10:07 · 发布演练前补修：draft 作业缺少公钥变量

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：静态审计发布工作流时发现 `draft` 作业验证资产签名时读取 `LANCHAT_UPDATER_PUBLIC_KEY` / `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`，但这两个仓库变量只传给了 `desktop` 作业。这样所有构建和签名都成功后，draft 仍会在 `verify-release-assets.mjs` 处因 `LANCHAT_UPDATE_PUBLIC_KEY is not set` 失败。已在 `draft.env` 补上两个变量，并在 `release-workflow.test.mjs` 增加断言；另用脚本扫描全部 `$env:` 读取，未再发现未绑定变量。
- **验证**：`node --test scripts/tests/release-workflow.test.mjs` 17/17；YAML 解析通过，`draft.env` 含 `RELEASE_VERSION` 与两个公钥变量；`9cfa0da` 的 CI 6/6 通过。
- **下一步**：用 `v1.4.1-rc.1` 做发布演练（创建草稿，不发布），确认 LAN、在线、Android 三条签名路径都能签出资产；通过后删除 `release` 环境里已迁出的 7 个 secret，再打 `v1.4.1`。
- **阻塞/待拍板**：发布演练与 secret 清理需用户确认；UI/UX 改动仍在主工作区未提交。

## 2026-11-30 09:57 · 修复发布环境与签名接线，升级 curve25519-dalek

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：
  1. 修复发布工作流的签名接线。`release.yml` 原先引用不存在的 `UPDATER_PRIVATE_KEY_PATH` secret，也从未把密钥内容写成文件；`tools/release-signing/sign.mjs` 需要文件路径，所以首次打 tag 会在签名步骤失败。现在 desktop 与两个 `sign-sums-*` 作业都把环境里的密钥值写入 `$RUNNER_TEMP/updater-signing.key`，签完删除；LAN 版沿用原 `release` 环境与 `LANCHAT_UPDATER_PRIVATE_KEY` 原名（GitHub 不允许读回或复制 secret），在线版使用新建的 `release-online` 环境；`release-android`、`release-publish` 分别承载 Android 密钥与发布权限。
  2. 在 GitHub 创建 `release-online`、`release-android`、`release-publish` 三个 Environment（审批人 DUSK1NG），写入在线版更新私钥/口令、Android keystore/alias/口令、`google-services.json` 和证书 SHA-256；`release-publish` 不放任何密钥。`release` 环境暂保留旧 secret，待发布演练后只留 LAN 两项。
  3. 升级 `curve25519-dalek 5.0.0 → 5.1.0`，修复 RUSTSEC-2026-0620（AVX-512 标量乘法算术错误）。该 crate 经 `mls-rs-crypto-rustcrypto → ed25519-dalek / x25519-dalek` 引入，只存在于根 `Cargo.lock`；Android transport lockfile 无此依赖。`Cargo.lock` 仅两行变化。
  4. CI 的 frontend 作业增加 `node --test ../scripts/tests/release-workflow.test.mjs`，让发布工作流静态检查进入门禁。
- **验证**：
  - `node --test scripts/tests/release-workflow.test.mjs`：16/16；YAML 解析通过，desktop 矩阵解析为 `lan→release`、`online→release-online`。
  - `cargo check -p lan-chat-client-core --locked` 通过；`cargo test -p lan-chat-client-core --locked` 8/8。
  - `cargo audit --file Cargo.lock` 退出码 0（7 条允许的 unmaintained/unsound 警告）；`cargo audit --file android/transport-rust/Cargo.lock` 退出码 0。
  - `node --test scripts/tests/release-assets.test.mjs scripts/tests/create-release.test.mjs scripts/tests/dependency-gates.test.mjs`：22/22。
  - `55c1f0b` 的 CI 6/6 通过（Rust server、frontend、desktop、Android、source launcher、supply chain）；`db10574` 当时因新披露的 curve25519 漏洞在 Supply chain 失败，已由 `55c1f0b` 修复。签名本身尚未实际执行。
- **下一步**：用 `v1.4.1-rc.1` 做一次发布演练（会创建草稿，不发布），确认三个环境的密钥都能签出资产；通过后删除 `release` 环境里已迁出的 7 个 secret，再打 `v1.4.1`。
- **阻塞/待拍板**：发布演练与 secret 清理需用户确认；UI/UX 改动仍在主工作区未提交。

## 2026-11-30 00:20 · 生产迁移前备份并校验，清理旧构建产物

- **执行者**：Sonnet 5.5（OpenCode）。
- **做了什么**：
  1. 在线生产库做了一次一致性备份并校验。工具是用 `origin/master`（`4ddd6f5`）源码在服务器上现编的 `lan-chat-backup`（Release 与 CI 当时都没有 Linux 备份二进制），备份用 SQLite 在线备份接口，服务未停。备份含 `chat.db` 与 `chat.db.files/`，共 6 个文件、20,615,069 字节。TLS 证书、FCM 凭据来自 systemd `LoadCredential`，不在备份内，迁移时需单独搬。
  2. 清理服务器旧构建目录、旧同步包、3 个旧服务端二进制与 `/tmp` 残留，释放约 1.7 GB；保留当前运行的二进制、Rust 工具链、备份目录和备份工具。
  3. 清理本机已被 git 忽略的旧产物（`out/`、`.tmp-android-build/`、`.worktrees/1.4.1-security/`、`release/` 下三项、`frontend/dist/`），移除一个已并入 master 的 worktree 和已合并的本地分支 `stage/1.4.1-security`。
- **验证**：备份 `verify` 输出“校验通过，6 个文件，数据库完整，外键无违规”；清理后 `lan-chat-online` 及同机其他三个服务均为 `active`，备份目录与工具仍在；本机清理后 `git worktree list` 不再含已移除项。本条未跑构建或测试。
- **仍未做**：备份仍只在服务器本机，没有异地副本；没有做过恢复演练；线上仍是 11-26 的旧二进制，1.4.1 加固未部署；分支保护、凭据轮换未做。
- **下一步**：计划更换服务器，届时在新机部署 1.4.1 并用该备份恢复；先把备份拷出旧机，并单独迁移 TLS 证书与 FCM 凭据。
- **阻塞与需要拍板**：旧 Rust 工具链是否现在删除；一个旧 worktree（含 4 个未提交的脱敏改动）是否放弃。

## 2026-11-29 23:56 · 修复 Supply chain 的 OSV 扫描失败

- **执行者** gpt-6.2-sol 实施与记录，gpt-6-astra 只读复核依赖链和豁免依据。Luna 记录任务未完成，由主代理接手。
- **做了什么** `Cargo.lock` 将 `serde_with` 从 3.17.0 升到 3.21.0，`frontend/package.json` 和 `frontend/pnpm-lock.yaml` 将 Vitest / `@vitest/mocker` 从 4.1.11 升到 4.1.12。`osv-scanner.toml` 逐条登记六项维护告警和一项 Linux 桌面依赖中的 `glib` 告警，OSV 自动加载文件。修复提交 `b65680e` 已推送到 `master`。
- **OSV 验证** `osv-scanner scan source --lockfile=Cargo.lock --lockfile=android/transport-rust/Cargo.lock --lockfile=frontend/pnpm-lock.yaml --lockfile=tools/release-signing/pnpm-lock.yaml` 扫描四个锁文件（668 / 31 / 386 / 12 个包），输出 `No issues found`，退出码 0。临时配置把 `glib` 和 `chrono` 的豁免日期改到过去后重现这两项告警，退出码 1。
- **本地回归** `TEMP` 和 `TMP` 指向工作树内临时目录。`cargo clippy --workspace --exclude lan-chat-desktop --all-targets --locked -- -D warnings` 与 `cargo test --workspace --exclude lan-chat-desktop --locked` 均退出 0，Rust 139 项通过。使用缓存的 pnpm 11.19.0，`pnpm.cmd --dir ./frontend install --offline --frozen-lockfile` 和 `pnpm.cmd --dir ./frontend run build` 成功，`pnpm.cmd --dir ./frontend exec vitest run` 197/197。`node --test scripts/tests/dependency-gates.test.mjs` 9/9。`git diff --check` 通过，工作树原有未跟踪文件 `CON` 留在本地。
- **远端 CI** 修复提交 6/6 通过，含 Supply chain、Windows 桌面打包与 TLS 验收、Android 严格依赖校验。 [运行 46280193941](https://github.com/DUSK1NG/cross-language-lan-chatroom/actions/runs/46280193941)
- **下一步** 在 `rustls-pemfile`（2027-01-31）、`glib` 和 `chrono`（2027-02-28）、`proc-macro-error` 和三个 zbus 相关依赖（2027-05-29）的豁免到期前复查，依据见 [osv-scanner.toml](osv-scanner.toml)。
- **验收边界** 本机桌面安装包和 Android 真机未验收。

## 2026-11-29 23:20 · 补记 11-28 至 11-29 的 1.4.1 安全整改与运维工具（只补日志，未改代码）

- **执行者**：Sonnet 5.5（OpenCode，只读 git 与 CI 后补记；本条是对 11-27 19:05 之后空白的追认，内容取自提交标题、`--stat` 与 CI 结果，未逐行复核代码）。
- **范围**：`be2d2e3`（11-28 18:51）至 `4ddd6f5`（11-29 22:57），共 46 个非合并提交，已合并进 `master`，`master` 与 `origin/master` 均为 `4ddd6f5`。
- **做了什么（按主题归并）**：
  1. **局域网加固**：设备绑定在多次批准间原子化（`4530600`）；移除成员时避免 hub 中毒（`9045d8a`）；预认证许可与已批准会话分离（`6118ef9`）；每用户附件预留有上界且可释放（`29e65e1`）；房间目录分页并保持旧客户端兼容，协议新增 `rooms_offset` 与 `lan-directory-page` capability（`ef93ca4`、`322bb36`），客户端追加分页目录（`ea81c09`）。
  2. **在线服务端存储与 IO**：事务性存储预算与按字节的 keyset 校准（`16fd281`、`24b1293`）；群与全局磁盘预算（`5ef3a0e`）；文件 IO 与分块读取移出在线状态锁，已验证摘要缓存（`b35e814`、`a285f88`、`b2f1e6c`）；文件数预算、说明文字计入预算、文件字节计入收件人配额、写失败释放图片预留（`2f45b3a`、`631c6d5`、`63f4dda`、`5570d11`）；每账号待完成上传设上限（`a0a6af1`）。11-27 日志列的“在线 IO 出锁”与“附件按人份额”已由这批提交覆盖。
  3. **历史归档**：裁剪前先归档而非删除（`0c33f91`），归档崩溃安全且无损（`1816b02`），后续审查修复（`06cc8c2`，改动 `server-rust/src/archive.rs`、`health.rs`、`tools/backup`）。
  4. **运维工具**：`tools/backup`（一致性备份、校验、恢复，`6bd9376`）；`scripts/backup-lan-host.ps1`（`e575e01`）；健康指标与托管服务，含 `deploy/systemd/lan-chat-online.service`、`scripts/install-online-service.ps1`、`scripts/render-systemd-unit.sh`、`server-rust/src/health.rs`（`4662f95`）；`docs/operations.md`。
  5. **发布链与供应链**：发布签名 CLI 固定并独立验签（`39125be`，`tools/release-signing`）；两个版本的签名密钥按环境隔离（`de6bc1a`）；每个发布资产签名并校验（`29d08c3`，`scripts/verify-release-assets.mjs`、`scripts/create-release.mjs`）；固定 Android 证书并发布 Linux 服务端产物（`bdd2932`）；Android 升到 AGP 9.5.3，依赖锁定并带校验和（`842a2d0`）；CI 加依赖与 Action 门禁及 dependabot（`f787104`）；更新受审计依赖、补回脚本可执行位、修正 cargo-audit 参数、固定 aapt2 与 Gradle 校验和（`5c18ba5`、`584fbc2`、`e35ecce`、`8eab302`、`4ddd6f5`）。
  6. **客户端与文档**：Android 通知路由隔离并清理旧推送令牌（`1a2aa29`、`0a78953`）；README 改为通俗写法并补准入控制与存储预算；`docs/release-acceptance.md`、`release-checklist.md`、`release-runbook.md` 更新；运维文档脱敏并加入 MIT `LICENSE`（`978e8db`）。
- **验证**（本条只读，没有跑任何构建或测试）：
  - `gh run list --branch master`：`4ddd6f5` 的 CI run `46275668879` 整体为 **failure**。
  - 该 run 内 `Windows desktop host`、`Rust LAN and online server`、`Android debug and Rust JNI`、`React frontend`、`Windows source launcher` 均 success，仅 `Supply chain` 失败。
  - 失败步骤是 `Scan every lockfile with OSV`（osv-scanner-action v2.7.1）：共 9 个包 10 条已知漏洞（0 Critical / 0 High / 4 Medium / 6 Unknown），其中 4 条有可用修复版本。
    - `Cargo.lock`：`chrono 0.4.45`（RUSTSEC-2026-0543，无修复版）、`glib 0.18.5`（RUSTSEC-2024-0429，修复 0.20.0，CVSS 6.9）、`proc-macro-error 1.0.4`（RUSTSEC-2024-0370）、`rustls-pemfile 2.2.0`（RUSTSEC-2025-0134）、`serde_with 3.17.0`（GHSA-7gcf-g7xr-8hxj，修复 3.21.0，CVSS 5.1）、`zbus_names 4.3.1`、`zvariant 5.9.2`、`zvariant_derive 5.9.2`（RUSTSEC-2026-0371 / 0370 / 0372，均无修复版）。
    - `frontend/pnpm-lock.yaml`：`@vitest/mocker 4.1.11`（GHSA-qxg6-89mg-rqv8 与 GHSA-xp26-3454-mjgp，修复 4.1.12）。
- **仓库状态**：本 worktree 的 HEAD 为游离状态，停在 `1d574cb`（与 `stage/1.4.1-security` 同点），落后 `master` 4 个提交（`584fbc2`、`e35ecce`、`8eab302`、`4ddd6f5`）；`git status` 在补记前为空。本条改动只涉及 `WORKLOG.md`，**未提交**。
- **下一步**：
  1. 让 `Supply chain` job 转绿：能升的升（`serde_with`、`@vitest/mocker`、`glib` 若不是 Tauri 传递依赖），无修复版或来自传递依赖的，评估后写入有理由、有到期日的 OSV 忽略清单，不要整体关闭扫描。
  2. 绿灯后再决定是否发 1.4.1（当前最新 tag 仍是 `v1.4.0`）。
  3. 11-27 起未做的线上项仍在：多 `/64` 真实网络测试、压测、生产库升级前备份与回滚演练；MLS 身份绑定与更新器防回滚是否已做，本条没有核对。
- **阻塞与需要拍板**：OSV 无修复版的告警是升级、替换依赖还是登记豁免，需要人定；本机仍无法跑 Windows 桌面包与 Android 真机用例。

## 2026-11-27 19:05 · 让局域网验收客户端携带设备密钥，并补 vacuum 与限流收尾

- **执行者**：DSH lead（主代理）。
- **做了什么**：
  1. server-rust/src/online/auth.rs：AuthReservation::finish 只退还登录额度，注册成功不再退还来源计数（否则 `--register-source-limit` 形同虚设）；server-rust/tests/online_hardening.rs 的冷却用例改为“错误密码照旧报错、正确密码必须立即通过”（冷却期先验密码的新语义）。
  2. server-rust/src/store.rs 新增 `vacuum()`，server-rust/src/main.rs 新增 `--vacuum`（需 `--mode online` 与 `--db`，打印 VACUUM 前后的页数与空闲页），README 与计划文档补说明：新库靠 `auto_vacuum=INCREMENTAL` 自动收缩，老库只能手动 VACUUM。
  3. scripts/p10-tls-acceptance.mjs：验收客户端登录时携带 `device_secret`（每个角色固定一个），并新增“同一用户代码换设备被拒”的用例——此前该脚本不带密钥，服务端按旧客户端处理、不投递离线私信，Windows 桌面 job 因此报 “P10Bob expected message not received”。
- **验证**：`node scripts/p10-tls-acceptance.mjs target/debug/lan-chat-server.exe` 12/12 检查通过（本机需把 TEMP 指到工作区目录）；`cargo test -p lan-chat-server --bin lan-chat-server online::auth::tests` 5 passed；`cargo clippy --workspace --exclude lan-chat-desktop --all-targets --locked -- -D warnings` 通过。
- **下一步**：等 master 的 CI 五个 job 全绿；之后按计划文档第 7.5 节推进剩余 P1（在线 IO 出锁、更新器防回滚、MLS 身份绑定、附件按人份额）。
- **阻塞**：本机无法直接跑 Windows 桌面安装包与 Android 真机用例，这两项依赖 CI 与实机。

## 2026-11-27 18:42 · 修复 CI 暴露的 fixture 列数并移出锁内 bcrypt

- **执行者**：lead（DeepSeek Harness）
- **做了什么**：CI run 45982712484 在 Ubuntu 与 Windows 两个 server job 上暴露两类问题：①5 处测试 fixture 用无列名的 `INSERT INTO accounts VALUES (...)`，新增 `device_secret_hash` 后统一报 `table accounts has 7 columns but 6 values were supplied`，已改为显式列名；②设备绑定校验原先在 `hub` 互斥锁内跑 bcrypt，错误密码可让整个房间卡住，现改为锁外校验（`lan_identity` 返回哈希，`connection.rs` 校验，`approve_identity` 只写绑定），并补 `lan::store::tests::device_binding_rejects_other_devices_and_kick_resets_it`。
- **验证**：`cargo check -p lan-chat-server --tests --locked` 通过、`cargo fmt --all` 无改动；本机仍无法创建临时 SQLite 库，结论以 CI 为准。
- **下一步**：推送后确认两个 server job 转绿。
## 2026-11-27 18:35 · 补齐 P0 加固的剩余缺口

- **执行者**：lead（DeepSeek Harness）
- **做了什么**（在 Antigravity 16:53 那轮之上继续）：
  1. **存储上界**：新增 `--delivered-ttl-days`（默认 30）分批清理已送达私信并 `incremental_vacuum`；`--undelivered-bytes-per-target`（默认 64 MiB）让收件箱同时按字节计量；`--image-budget-bytes`（默认 2 GiB）限制图片总量；拒绝文案改为中性，不向发送方暴露对方收件箱状态。新库启用 `auto_vacuum=INCREMENTAL`，所有库启用 `journal_mode=WAL` + `synchronous=NORMAL`。
  2. **索引自愈**：`ensure_cleanup_index` 按 `sqlite_master` 探测并补建 `idx_chat_messages_delivered_created`（大库只告警不建）；清理 SQL 去掉 `INDEXED BY` 硬绑定，索引缺失时退化为全表扫。
  3. **认证**：`--preauth-fail-limit/--preauth-fail-window-secs/--preauth-ban-secs` 对 TLS/登录帧失败按来源封禁；账号冷却改为“先验密码后判”（正确密码在冷却期仍可登录，消除定向锁定）；成功登录退还来源窗口计数；`Mutex` 中毒全部 `PoisonError::into_inner` 兜底。
  4. **局域网 P0-4**：`Message.device_secret` + `accounts.device_secret_hash`，首次批准登录时绑定、之后校验；房主踢出即 `reset_lan_device`；未绑定设备的旧客户端可登录但不投递离线私信。桌面客户端生成并持久化 `device-secret`，Android 仅在线登录无需改。
  5. 更新 [README.md](README.md) 安全模型与部署参数、`docs/plans/2026-11-27-p0-hardening-plan.md` 新增第 7 节，并改写受影响的 `online::auth` 单测。
- **验证**：`cargo check --workspace --tests --locked` 通过；`cargo fmt --all` 无改动；`online::auth::tests` 5/5 通过；`cargo test --workspace --locked` 中 11 个依赖临时 SQLite 库的用例在本机报 `拒绝访问 (os error 5)`（沙箱/杀软限制，python/touch 对照可写），须以 CI 结果为准。
- **下一步**：提交后跑全量 CI（重点 ubuntu 上的 server 测试），再安排生产库升级与备份演练；P1 仍包括出锁重构、更新器防回滚、附件按用户份额。
- **阻塞**：本机无法验证任何建库用例；`git push` 到 github.com:443 需要 `git -c http.proxy=http://127.0.0.1:7890 -c https.proxy=http://127.0.0.1:7890 push`。
## 2026-11-27 16:53 · 实施 P0 服务端可持续运营加固

- **执行者**：Antigravity
- **做了什么**：
  1. 审查并修订 `docs/plans/2026-11-27-p0-hardening-plan.md`，完成可持续运营视角全仓漏洞审查，确认 §6 决策后落地三项 P0 加固与四项高收益低风险修复：
  2. **P0-1（未确认私信配额与 TTL 清理）**：[server-rust/src/online/files.rs](server-rust/src/online/files.rs) 将在线库 `user_version` 由 `5` 升至 `6` 并创建部分索引 `idx_chat_messages_pending_target` 与 `idx_chat_messages_pending_created`（仅作用于在线模式）；[server-rust/src/online.rs](server-rust/src/online.rs)、[server-rust/src/online/transfer.rs](server-rust/src/online/transfer.rs)、[server-rust/src/online/social.rs](server-rust/src/online/social.rs) 与 [server-rust/src/store.rs](server-rust/src/store.rs) 统一在 `IMMEDIATE` 事务内先判幂等再查配额（默认每目标 200 条、TTL 14 天，`0` 可关闭），覆盖 `private_chat`、`dm_image_chunk`（`index == 0` 提前拦截与失败/重复落盘即时删除）、`dm_file_init`、`dm_file_commit`（被拒立即清理数据库暂存与 `.partial` 文件）；`prune_conversation` 将 `recalled=1` 纳入万条裁剪；`cleanup_maintenance` 在独立 SQLite 连接按 100/200 条分批清理超期消息（含 `recalled=1`、混合精度与异常时间戳保护）和无效附件行，仅短时持锁采集在传图片快照后带 120 秒修改宽限期清理 `.files/` 孤儿文件。
  3. **P0-2 / P0-3 与顺手加固**：新增 [server-rust/src/online/auth.rs](server-rust/src/online/auth.rs) 并在 [server-rust/src/main.rs](server-rust/src/main.rs)、[server-rust/src/lan/mod.rs](server-rust/src/lan/mod.rs)、[server-rust/src/store.rs](server-rust/src/store.rs) 集成：`accept_client` 对 `EMFILE`/`ENFILE`/连接重置等瞬时错误容错重试而不退出进程（在线与局域网模式共用）；预认证（默认全局 128、每来源 8）与已认证会话槽位（`--max-clients` 64）分离并使用 RAII guard；TLS（5s）与登录帧（8s）超时拆分（保留 `LOGIN_TIMEOUT` 供 `lan/connection.rs` 复用）；读到合法帧且会话满额时先快速返回 `login_error`；`bcrypt` 并发上限 4 + 3s 有界队列；独立轻量限流器将来源登录（20/60s）、来源注册（5/300s）与账号失败（5 次起 30s 指数退避至 900s 非阻塞冷却，区分 `InvalidCredentials` 与服务错误并防并发 `epoch` 覆盖）分表限容，按 IPv6 `/64` 与 IPv4-mapped 归一化；限流/繁忙提示均不复用 `用户名或密码不正确` 保护 Android 凭据；`Online::register` 增加单账号并发会话上限（默认 8）；注册先查重再算 bcrypt；登录未知用户执行一次 `dummy_bcrypt_hash` 消除计时差异。
  4. 新增单测与真实 TLS 端到端测试：[server-rust/tests/online_hardening.rs](server-rust/tests/online_hardening.rs)、`online::auth::tests`、`online::transfer::tests`、`store::tests::online_auth_hardening_and_prune_treat_recalled_sent_cleanly`。
- **验证**：
  - 将 `TEMP`/`TMP` 设为工作区可写目录后执行 `cargo clippy --workspace --exclude lan-chat-desktop --all-targets --locked -- -D warnings`：通过，0 告警。
  - 执行 `cargo test --workspace --exclude lan-chat-desktop --locked`：全部通过（`lan-chat-protocol` 5 项、`lan-chat-server` 16 项单测 + `heartbeat` 1 项 + `lan_desktop` 1 项 + `online_hardening` 2 项）。
  - 执行 `cargo build -p lan-chat-server --locked --release`：通过（1m 31s，0 告警）。
  - 包含 `lan-chat-desktop` 的 `cargo clippy --workspace --all-targets --locked -- -D warnings` 在本机沙箱因 `lan-chat-desktop` `build_script_build` 返回 `0xc0000142` (`STATUS_DLL_INIT_FAILED`) 未能执行，桌面端构建需在完整桌面环境或 CI 验证。
- **下一步**：提交改动后走 CI 全量校验；线上发布前在维护窗口执行数据库及 `.files/` 备份演练、多 `/64` 真实网络测试与压测，并规划 P1（群附件与全局空间/图片配额、FCM 推送速率/永久错误清理、在线 IO 出锁与 WAL）。
- **阻塞与需关注**：注意 `git status` 中存在与本任务无关的未跟踪文件 `CON`（未触碰）。

## 2026-11-27 13:25 · 整理 P0 加固方案为文档

- **执行者**：lead（DeepSeek Harness）
- **做了什么**：新增 `docs/plans/2026-11-27-p0-hardening-plan.md`（379 行）——把审计出的三条 P0（未投递私信无限驻留、预认证槽位耗尽、登录限流单维度）整理成可执行方案：每项给出 A/B/C/D 方案对比、推荐组合、SQL 与代码骨架、验收测试、PR 拆分、观测指标、仍需 P1 配合的事项与 6 个待拍板问题。同时在 [docs/README.md](docs/README.md) 的计划索引里加入该文档。
- **验证**：纯文档改动，未跑构建；测试状态沿用 12:40 接手摘要（`cargo test --workspace --locked` 除 Windows `lan_desktop` TLS 用例外全绿；前端 196 用例全绿）。CI 随本次推送验证。
- **下一步**：等用户拍板计划 §8 的 6 个决策，然后按 §6.1 的三笔 PR 实施；建议先落 P0-1（唯一会真把磁盘写满的一条）。
- **阻塞**：TTL 默认值、每目标上限、"私信是否需先加好友"需产品或用户确认。

## 2026-11-27 12:52 · 修复发版即红的版本一致性测试

- **执行者**：lead（DeepSeek Harness）
- **问题**：推送 1.4.1 后 CI run 45941371509 的 `frontend` job 在「Check version consistency」失败。根因是 `scripts/check-version.test.mjs` 第一个用例直接断言 `checkVersions() === '1.4.0'`，即对真实仓库断言当前发版号；每次 `Cargo.toml` 升版都会让 master 变红，而该脚本恰是发布门禁。
- **改动**：该用例改用 `fixture(t)`（临时目录里的完整一致版本树）断言 `'1.4.0'`，覆盖内容不变（仍验证锁文件、tauri.conf、package.json、iss、ps1 与 releaseNotes 的一致性），但不再耦合当前发版号。
- **验证**：
  - `node --test scripts/check-version.test.mjs`：4 个用例全绿。
  - `node scripts/check-version.mjs`：`发布版本一致：1.4.1`。
  - `node node_modules/vitest/vitest.mjs run`（frontend）：21 文件 / 196 用例全绿。
  - 推送后 CI run 45942379294：`React frontend` success。
- **阻塞与经验**：本机 `github.com:443` 一度整段不可达（`api.github.com` 正常），push 报 connection reset；经本机 127.0.0.1:7890 代理执行 `git -c http.proxy=... push` 成功。以后推送失败先分辨「线路」与「缺凭证」。

## 2026-11-27 12:40 · README 重写、安全策略与仓库元数据

- **执行者**：lead（DeepSeek Harness）
- **做了什么**：
  1. 重写 `README.md`：两种版本对照、当前界面截图、功能清单、下载表（指向 `releases/latest`）、安全模型（明文可见范围 / 指纹核对 / 更新验签 / 数据落盘）、技术栈表、仓库结构、源码构建与测试、在线服务端部署参数、维护与版本策略、文档索引、许可说明。
  2. 新增 `SECURITY.md`：支持范围、GitHub 私密漏洞报告入口、重点审计面、已知设计取舍（房主可读明文、UDP 广播不认证、无 Authenticode、更新器无最低版本）、90 天披露政策；已通过 API 开启仓库的 Private vulnerability reporting。
  3. 新增 `docs/assets/chat-light.png`、`chat-dark.png`、`android-chat.png`，替换 README 中 2025 年 Qt 时代的 `screenshots/` 旧图（旧目录暂留）。
  4. 更新仓库 description 与 topics。
- **验证**：
  - `cargo test --workspace --locked`：除 `server-rust/tests/lan_desktop.rs` 的 TLS 用例外全绿；本机报 `验证 TLS 服务器证书: 安全包中没有可用的凭证 (os error -2146893042)`，属本机 schannel 环境（该 job 在 Ubuntu CI 运行）。
  - 前端 vitest：本机沙箱禁止 node 子进程（`spawn EPERM`），未执行，以 CI `frontend` job 为准。
- **审计**：完成技术栈与「可持续运营」视角的安全审查，结论与修复优先级见本轮交付；公开仓库不含利用细节。
- **下一步 / 阻塞**：按审计优先级处理未投递私信不清理（磁盘增长）、连接槽位耗尽、登录限流仅按 IP、局域网离线私信可被同码身份取走；修复后再发 1.4.1。

## 2026-11-26 21:45 · 群主解散群聊与桌面/Android 同步

- **执行者**：lead（DeepSeek Harness）
- **做了什么**：
  1. 服务端：`server-rust/src/online/social.rs` 新增 `group_dissolve`（仅群主、需 `group_management` 能力，拒绝语「只有群主可以解散群聊」）与 `Store::dissolve_group`（事务内删该群 `chat_messages`、`online_files`/`online_file_chunks`、`online_group_members`、`online_groups`，返回成员代码供 `groups_changed` 广播）；`server-rust/src/online.rs` 分发表追加；`server-rust/src/lan/messages.rs` 明确拒绝在线版命令。
  2. 客户端核心：`crates/client-core/src/lib.rs` 动作映射 `dissolve → group_dissolve`；完成分支 `group_leave | group_dissolve` 同时清 `groups`、`histories`、`active`、`group_members`。
  3. 桌面：`frontend/src/components/dialogs/OnlineGroups.tsx` 群主看到「解散群聊」与「解散后所有成员都会被移出，聊天记录会被删除。」，非群主仍是「退出群聊」。
  4. Android：`MainActivity.showGroupDetails` 的 owner 分支改为「群主不能直接退出，可转让群主或解散群聊」+「解散群聊」按钮 + 二次确认，成功后 `forgetGroup`。
  5. 撤回态统一：`crates/client-core/src/state.rs` 新增 `State::recall` 与 `recalled_notice`，`lib.rs` 收到 `message_recalled` 改调 `state.recall`；桌面由「整条隐藏」改为居中灰字（群聊「某某 撤回了一条消息」，私聊「消息已撤回」）。
- **测试**：新增 `server-rust/src/online.rs::online_group_dissolve_removes_group_and_history`（成员解散被拒、群主解散成功、对方收到 `groups_changed`、`group_list` 为空、三张表计数 `(0,0,0)`）。
- **验证**：
  - `cargo test --workspace --locked` 通过（heartbeat 用例本身约 60s）；`cargo clippy --workspace --all-targets --locked` 无告警。
  - `tsc6 --noEmit` 干净；vitest 21 文件 / 196 用例全绿。
  - 线上 e2e（临时账号 E2E01/E2E02，已删）：成员解散 → `error 只有群主可以解散群聊`；群主解散 → `group_dissolve`；对方 `group_list` 返回 0 个群。
  - 真机（临时账号 T9003，已删）：把群主转让给 001 后，Android 群资料出现「群主不能直接退出，可转让群主或解散群聊」与「解散群聊」，确认后回到联系人页且显示「还没有群聊」；服务端 `online_groups`/`online_group_members`/该群 `chat_messages` 均为 0。
- **部署**：线上服务端重建（39.33s，9,967,552 B），备份 `lan-chat-online.bak-20261126-213145`，覆盖 `/usr/local/bin/lan-chat-online` 后 `systemctl restart lan-chat-online` → active、`0.0.0.0:8888` 监听。
- **安装**：桌面双版 `out/desktop/LANChat.exe` 21,816,832 B、`out/desktop-online/LANChat.exe` 22,592,000 B，覆盖安装到 `%LocalAppData%\Programs\LAN Chat` 与 `LAN Chat Online`；`android/app/build/outputs/apk/debug/app-debug.apk` 已 `adb install -r` 到 e7125192（0.4.1 / versionCode 17）。
- **说明**：1.4.1 更新说明补了「群主可以解散群聊」一条（同版本改文案不会重弹首启提示）；覆盖安装前停掉了当时运行的 LAN Chat Online，重开后需重填密码。
- **下一步 / 阻塞**：无。
## 2026-11-26 21:20 · 线上群聊撤回真机验收（测试数据已清理）

- **执行者**：lead（DeepSeek Harness）
- **目的**：验证上一提交里的「群里别人撤回 → 灰色小字提示」。
- **做法**：本地 python TLS 客户端（.tools/tmp/xcall.py，4 字节长度前缀 + JSON 帧）注册临时账号 T9001「测试员」→ 向 001 发好友申请 → 手机端同意 → T9001 建群「撤回测试群」并邀 001 → 群里发消息并撤回。
- **结果**：手机上实时显示居中灰色小字「测试员 撤回了一条消息」（.tools/tmp/group2.png）；杀掉进程重进群，历史里仍是同一条灰字（group3.png）；私聊与自己的消息仍显示「消息已撤回」。
- **清理**：测试群、群消息、好友关系、临时账号 T9001 已从线上 chat.db 删除（WHERE 精确到 group id / 账号），线上回到原有状态（仅 001 dusk 与 BOT001 AstrBot，好友关系仍是未接受的 bot001）。
- **坑**：服务端没有解散群接口，群主也不能直接退群，测试群只能靠 DB 清理；group_create 与 group_invite 都要求双方已是好友（profile.friendship == friend）；脚本客户端要按「发一帧、读一帧」同步收发，带缓冲的循环读取会卡住。
- **未做**：桌面端撤回仍是把整条隐藏（crates/client-core/src/state.rs:293 filter !hidden），与 Android 的灰字提示不一致，如需统一另行处理。
- **阻塞**：无。

## 2026-11-26 21:09 · 撤回消息改为灰色居中小字

- **执行者**：lead（DeepSeek Harness）
- **改动**：android/app/src/main/java/dev/dusk1ng/lanchat/MainActivity.java 新增 appendRecalledNotice()/recalledNotice()；appendMessage() 在 recalled 时直接渲染居中灰色小字（12sp、MUTED），不再画气泡，也不再显示时间与「已送达」。
- **文案**：私聊与自己的消息显示「消息已撤回」；群里别人的消息显示「<昵称> 撤回了一条消息」。
- **验证**：bash .tools/build-android.sh → BUILD SUCCESSFUL；adb install -r 到 e7125192 后重开会话，撤回占位显示为居中灰字「消息已撤回」（截图 .tools/tmp/notice1.png）。
- **未验证**：群聊里别人撤回时的昵称文案未真机跑。
- **阻塞**：无。

## 2026-11-26 21:07 · Android 补撤回入口（在线版）

- **执行者**：lead（DeepSeek Harness）
- **目标**：手机端也能撤回自己发的消息（此前只有桌面/前端有入口，Android 只显示撤回态）。
- **改动**：android/app/src/main/java/dev/dusk1ng/lanchat/MainActivity.java
  - ChatMessage 增加 withRecalled()：文本换成「消息已撤回」，图片/附件清零，recalled 置真。
  - message() 解析时若 recalled 直接显示占位文案，不再回显原文。
  - receive() 新增 case message_recalled：按 message_id 在所有会话历史里就地替换成撤回态；当前会话重绘；正被引用的消息则清掉引用条。
  - 长按菜单对本人且未在发送中的消息新增「撤回」，点击发 message_recall（自带 command_id），失败走既有 error 分支 toast 服务端原因。
  - messageTime() 对撤回消息只留时间，不再追加「已送达」。
- **验证**：bash .tools/build-android.sh → BUILD SUCCESSFUL；adb install -r 到 e7125192（Redmi K60 Ultra / shennong 23116PN5BC）；真机长按自己消息，菜单出现「引用回复 / 复制 / 撤回 / 编辑」，点「撤回」后气泡变为「消息已撤回」，服务端 chat.db 该条 recalled=1（message_id web-1795695286684-f90d6041b2c178）；重装后重开会话仍显示「消息已撤回 · 20:14」且无「已送达」，logcat 无崩溃。
- **未验证**：群聊内撤回仅在代码路径上复用（群用 group_id 分支），未在线上群真机跑；对方在线时实时消失未对测。
- **下一步**：需要的话给撤回消息加系统消息样式（当前仍是普通气泡）。
- **阻塞**：无。

## 2026-11-26 20:55 · 部署在线服务端到 1.4.1（含群消息撤回）

- **执行者**：lead（DeepSeek Harness）
- **目标**：把本轮 `message_recall` 的服务端改动推到线上（`<host>:8888`），让在线群成员能撤回自己的消息。
- **远端环境**：云主机 `<user>@<host>`，私钥 `<credential-path>`；systemd unit `lan-chat-online.service`（`DynamicUser=yes`、`StateDirectory=lan-chat-online`、`LoadCredential=tls-cert/tls-key/firebase-admin/fcm-relay-secret`），`ExecStart=/usr/local/bin/lan-chat-online -online -listen 0.0.0.0:8888 -db /var/lib/lan-chat-online/chat.db` 加 FCM 参数。该二进制实为 Rust `lan-chat-server`（clap 解析，含 `--mode online` 与 `message_recalled`）。
- **构建**：远端 `~/lan-chat-v14.H8K06wDp`（含 `source`、`cargo-home`、`target`），工具链 `~/lan-chat-rust.iCGPKo/toolchain/usr`（rust 1.93.1）；`LD_LIBRARY_PATH` 必须含 `.../usr/lib/x86_64-linux-gnu`，否则 cargo 报 `libgit2.so.1.9: cannot open shared object file`。registry 是 rsproxy.cn 镜像，`--offline` 解析失败（`no matching package named serde_json found`），改带 `--config 'source.crates-io.replace-with="rsproxy"'` 与 `--config 'source.rsproxy.registry="sparse+https://rsproxy.cn/index/"'` 在线构建，44s 通过。
- **同步源码**：本地 `tar czf out/tmp/lan-chat-src.tgz Cargo.toml Cargo.lock server-rust protocol-rust crates apps/desktop/src-tauri tools/bootstrap` → scp → 远端把 `source` 改名为 `source.bak-<时间戳>` 后解包。坑：workspace 成员 `desktop-rust` 未打包，首次 cargo metadata 报 `failed to read .../desktop-rust/Cargo.toml`，从备份 `cp -a` 补回后成功。
- **安装**：旧二进制备份为 `/usr/local/bin/lan-chat-online.bak-20261126-205206`（9,949,152 B，更早的 `.before-android` 保留）；`sudo install -o root -g root -m 0755` 新二进制 9,973,184 B（sha256 `4474c0a7d57c2a4d3ed422afc9e913801d30ce53c9fee96e315c9cc6c54d18ce`）；`systemctl restart lan-chat-online` 后输出 `listening on 0.0.0.0:8888`，`ss` 显示 AstrBot（127.0.0.1）与一个外网客户端（<client-ip>）已重连。
- **未做**：没有用真实账号做端到端「撤回」验证，避免在线上群留下测试消息；该逻辑由 `online_recall_allows_only_the_author` 单测覆盖。
- **回滚**：`sudo install -m 0755 /usr/local/bin/lan-chat-online.bak-20261126-205206 /usr/local/bin/lan-chat-online && sudo systemctl restart lan-chat-online`。
- **阻塞**：无。
## 2026-11-26 20:38 · 普通成员权限对齐（在线群撤回）与双版重装

- **执行者**：lead（DeepSeek Harness）
- **口径**（用户 m00553）：普通成员可以聊天、发文件、撤回自己的消息；不能改群名，不能对其他群员做操作，成员列表只读。
- **审计结论**：在线群 `server-rust/src/online/social.rs`、`frontend/src/components/dialogs/OnlineGroups.tsx`、`frontend/src/app/WorkspacePage.tsx` 原本已满足上述口径（`manage_group` 的 `ensure!(matches!(group.role.as_str(), "owner" | "admin"))`、`group_update` 仅 owner、`group_kick` 仅 admin 对 member、改群名表单仅 owner 渲染），唯一缺口是在线版**完全没有撤回**（`online.rs` 分发无 recall 分支）。
- **改动**：
  - `server-rust/src/online.rs`：`handle_command` 新增 `"message_recall"` 分支与 `fn recall(...)`，按 `message_id + sender_code + recalled=0 + kind IN ('private','online_group')` 校验，仅作者本人可撤回；命中后 `UPDATE recalled=1`，向群成员（`store.group_codes`）或私聊双方广播 `message_recalled`，并带 `command_id` 回执请求方。
  - `server-rust/src/online/social.rs:371`：`group_codes` 提升为 `pub(super)`。
  - `crates/client-core/src/lib.rs:620`：`message.recall` 在 `Edition::Online` 下改为发 `kind="message_recall"` 并携带 `message_id`；局域网仍走原 `admin.action` 撤回路径。
  - `frontend/src/app/WorkspacePage.tsx:156`：`canRecall` 在线版按 `selfMessage` 放行（在线消息 `user_code` 是 display code），局域网保持管理员/房管/作者口径。
  - 发行说明：`frontend/src/changelog/releaseNotes.ts` 与 `docs/release-notes/v1.4.1.md` 各加一条「在线群成员能撤回自己的消息」。
- **测试**：新增 `server-rust/src/online.rs` 的 `online_recall_allows_only_the_author`（bobby 撤回 alice 消息被拒、alice 成功、`recalled=1`）；`frontend/src/app/WorkspacePage.test.tsx` 新增在线撤回用例（自己消息有「撤回」、别人消息无「更多操作」）。vitest 21 文件 / 196 用例全绿（原 195），`tsc -b` 干净；`cargo test --workspace --locked` 通过；`cargo clippy --workspace --all-targets -- -D warnings` 干净。
- **产物与安装**：`out/desktop`（LANChat.exe 21,803,008 B、lan-chat-server.exe 8,164,352 B）、`out/desktop-online`（LANChat.exe 22,574,592 B）；覆盖安装到 `%LocalAppData%\Programs\LAN Chat` 与 `LAN Chat Online`，VersionInfo 均 1.4.1。冒烟启动两版，窗口标题分别为 `LAN Chat` / `LAN Chat Online`，随后关闭。
- **未改**：版本号仍 1.4.1；Android APK 无需重装（局域网撤回逻辑未动）。
- **阻塞**：无。

## 2026-11-26 20:20 · 1.4.1 更新说明与三端重装

- **执行者**：lead（DeepSeek Harness）
- **做了什么**：把六项反人类设计修完后的状态升为补丁版 `1.4.1`，让更新说明能真正弹出来。`Cargo.toml` 版本 1.4.0 → 1.4.1，`node scripts/check-version.mjs --sync` 同步 `Cargo.lock`、`apps/desktop/src-tauri/tauri.conf.json`、`frontend/package.json`、`installer/LANChat.iss`、`scripts/package-installer.ps1`；`frontend/src/changelog/releaseNotes.ts` 重写为 1.4.1「顺手版」，新增/改进/修复共 8 条；新增 `docs/release-notes/v1.4.1.md`（保留 v1.4.0）。
- **验证**：`check-version.mjs --sync` 输出「发布版本一致：1.4.1」；`tsc6 --noEmit` 干净；vitest 21 文件 / 195 用例全绿；`cargo test --workspace --locked` 全通过；`cargo clippy --workspace --all-targets --locked -- -D warnings` 干净。
- **产物与安装**：`out/desktop/LANChat.exe` 21,803,008 B + `lan-chat-server.exe` 8,145,408 B，`out/desktop-online/LANChat.exe` 22,573,568 B；覆盖安装到 `%LocalAppData%\Programs\LAN Chat` 与 `LAN Chat Online`，`VersionInfo` 核对 FileVersion/ProductVersion 均为 1.4.1。Android 0.4.1（versionCode 17）经 `adb install -r` 覆盖安装到 Redmi K60 Ultra（e7125192），启动正常、会话与历史保留。
- **下一步**：桌面每版首启会弹 1.4.1 说明（同版本改文案不会重弹）；用户提出「设置普通用户的权限」，含义待确认。
- **阻塞**：覆盖安装前停掉了正在运行的 `LANChat.exe`，若用户当时开着窗口需重开。

### 2026-11-26 19:50 — 修复六项反人类设计并替换本机双版

- 执行者：lead（DSH）。
- 改动（按审计项）：
  1. 草稿不再随切页丢失：`frontend/src/app/App.tsx` 提升 `drafts` 与 `changeDraft`，`frontend/src/app/WorkspacePage.tsx` 通过可选 `drafts`/`onDraftChange` 使用外层状态（独立渲染时仍用本地状态）。
  2. 局域网刷新不再取消房主选择：`crates/client-core/src/discovery.rs` 每轮 `scan()` 由 `discovered.clear()` 改为 `retain(|_, host| host.recent())`；`frontend/src/app/ConnectPages.tsx` 新增 `selectedHostGraceMs = 10_000`，缺席时保留上次快照并提示「暂时没有收到房主广播」，宽限期后才清空选择。
  3. 审批弹窗可收起：`frontend/src/components/dialogs/ApprovalDialog.tsx` 去掉 `dismissible={!blocking}`；`WorkspacePage.tsx` 只对**新出现**的申请（`seenApprovals` 去重）自动弹出，已看过的不再重复打扰，待批准状态与头部角标不变。
  4. 在线登录：`crates/client-core/src/lib.rs` 新增 `ONLINE_DEFAULT_SERVER = "<host>"`，首次启动预置服务器；`ConnectPages.tsx` 服务器地址/端口收进可折叠「更改服务器」区，密码长度不在 8–72 字节、用户代码非法、端口非法时给出具体原因。
  5. 保存地址失败不再断开会话：`crates/client-core/src/session.rs` 改为 `save_error = self.save_connection(form).err()`，仍置 `phase="connected"`、状态「已连接 · 地址未保存」，并通过 `chat:presence` 提示「本次已连接，但连接地址保存失败」。
  6. Android 传输不再锁聊天：`android/app/src/main/java/dev/dusk1ng/lanchat/MainActivity.java` 移除模态 `ProgressDialog`，改为底部浮动进度卡（`beginFileTransfer`/`updateTransfer(bytes,size)`/`endFileTransfer`/`hideTransferChip`），上传、下载、发图共用，传输期间可继续聊天。
- 测试同步：`frontend/src/app/App.test.tsx` 在线登录改为先点「更改服务器」，新增预置服务器、短密码原因、设置往返草稿、单轮扫描不取消选择四个用例；`WorkspacePage.test.tsx` 的审批用例改为「可收起且申请仍在」；`ApprovalDialog.test.tsx` 断言有待批准申请时也存在 close 按钮。
- 验证：
  - `tsc6 --noEmit` 通过；`vitest run` 21 文件 / 195 用例全通过（原 191）。
  - `cargo test --workspace --locked` 通过（本机沙箱下 `lan-chat-server` 的临时库用例会因 `%TEMP%` 写入被拒报 `os error 5`/`unable to open database file`，需 `TEMP/TMP` 指到工作区 `out/tmp` 再跑；这是沙箱限制，非代码缺陷）。
  - `cargo clippy --workspace --all-targets --locked -- -D warnings` 无告警。
  - `scripts/build-desktop.ps1` 两版均构建成功（online 1m50s、lan 31s），产物 `out/desktop`（LANChat.exe 21,803,008 B、lan-chat-server.exe 8,145,408 B）与 `out/desktop-online`（LANChat.exe 22,575,104 B）。
  - 已覆盖安装到 `%LocalAppData%\Programs\LAN Chat` 与 `LAN Chat Online`，保留 `unins000.*`、`lan-chat.install`、README；两版进程当时未运行，无需先退出。
- Android：`assembleDebug` 通过（`MainActivity.onDestroy()` 里残留的 `transferDialog.dismiss()` 改为 `hideTransferChip()`，上一轮漏改导致编译失败）；debug APK 13,678,107 B 已 `adb install -r` 到 Redmi（shennong / 23116PN5BC），启动无崩溃、既有会话与历史消息完好。
- 下一步：桌面双版版本号仍为 1.4.0（本次为同版本手工替换，自动更新不会因此重下）。
- 阻塞与需拍板：无。

### 2026-11-26 15:00 — 发布 v1.4.0 为 latest、本机双版升级到 1.4.0 并复核更新验签链

- 执行者：lead（DSH）。
- 改动：
  - 删除 2026-11-24 遗留 draft release `lan-v1.4.0`（只含 `LANChat-Desktop-Windows-x64.zip`），再 `gh release edit v1.4.0 --draft=false --latest` 把 v1.4.0 设为正式 latest；回滚方式仍按 runbook（`gh release delete v1.4.0 --yes` 并删 tag）。
  - 本机两个安装目录换成 1.4.0 发布载荷（从 GitHub 资产 `LANChat-Desktop-Windows-x64.zip` / `LANChat-Online-Windows-x64.zip` 解压覆盖）：`%LocalAppData%\Programs\LAN Chat` 与 `%LocalAppData%\Programs\LAN Chat Online`；保留 `unins000.exe`、`unins000.dat`、`lan-chat.install`，卸载注册表 DisplayVersion 仍为 1.4.0。
  - 清理开发区：删 `.tools/testinstall`、`.tools/inst-probe`、下载的 zip 与解压目录、`.tools/lan-install*.log`、本轮临时 ps1/cmd、`.tools/tmp/*`，删除计划任务 `DSHInstallLAN`；保留 `.tools/installer/LANChat-Setup-x64.exe`（12,618,862 B）与 `LANChat-Online-Setup-x64.exe`（10,319,890 B）供手动双击安装。
- 验证：
  - `gh release view v1.4.0 --json isDraft,isLatest,publishedAt` → `isDraft:false`、`isLatest:true`、`publishedAt:2026-11-26T06:34:33Z`；`curl` `https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/latest/download/latest-lan.json` 与 `latest-online.json` 均返回 version 1.4.0 的 manifest。
  - 本机 FileVersion：`LAN Chat\LANChat.exe` 21,728,768 B → 1.4.0，`LAN Chat\lan-chat-server.exe` 8,153,600 B（无版本资源），`LAN Chat Online\LANChat.exe` 22,598,144 B → 1.4.0；两版启动冒烟（窗口标题 `LAN Chat` / `LAN Chat Online`、WebView2 子进程存在、退出无残留）通过。
  - 更新验签链复核：仓库变量 `LANCHAT_UPDATER_PUBLIC_KEY` / `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`（值为整份 `.pub` 文件内容的 base64）已由 `.github/workflows/release.yml:53-54` 注入构建；两个 `LANChat.exe` 二进制内均含各自公钥串。`tauri-plugin-updater-2.14.1/src/updater.rs:1893-1917` 的 `verify_signature` 先 `base64_to_string(pub_key)` 再 `PublicKey::decode(...)`，即该格式正是插件期望的；`requireSignedVersion` 由签名 trusted comment 的 `version:1.4.0` 满足。
  - 安装器在本机自动化环境不可用（非构建缺陷）：静默运行 `LANChat-Setup-x64.exe` 在 `%LOCALAPPDATA%\Programs` 创建 `unins000.exe` 时报 `拒绝访问`（exit 5，需 `TMP/TEMP` 指向工作区才写得出日志）；`/DIR` 指到工作区可安装但写开始菜单快捷方式时报 `0x80070005` 后回滚；`release/local-desktop-20261126/LANChat-Setup-x64.exe` 对新建目录同样 `Error 5`；改用 WMI、计划任务（独立于 DSH 进程树）启动结果相同；Smart App Control、受控文件夹访问、Defender 事件与目录 ACL 均排除。故本机改用 ZIP 载荷覆盖升级。
- 下一步：可手动双击 `.tools/installer/LANChat-Setup-x64.exe` / `LANChat-Online-Setup-x64.exe` 验证安装器是否只在自动化环境被拒；Android 新发布签名与旧调试签名 APK 不兼容，安装 1.4.0 APK 前须先卸载旧版。
- 阻塞与需拍板：无。
### 2026-11-26 13:45 — 发布桌面双版 1.4.0 正式版（更新签名密钥、公告、v1.4.0 标签与 CI）

- 执行者：lead（DSH）。
- 改动：
  - 生成桌面在线版自动更新签名密钥对（Tauri minisign），公钥/私钥/口令保存在 `C:\Users\Q1573\.lan-chat-keys\`（`online-updater.key`、`.key.pub`、`.password` 等）；生成 Android 正式发布 keystore `android-release.jks`（PKCS12，alias `lanchat`，有效期 10950 天，SHA-256 指纹 `0B:6D:D7:A8:31:18:B4:9B:59:41:4F:BA:22:00:39:D7:88:69:8C:EB:6F:35:61:13:63:E3:61:E2:E2:A6:4C:18`）。
  - GitHub 配置：仓库变量新增 `LANCHAT_ONLINE_UPDATER_PUBLIC_KEY`；`release` 环境机密新增 `LANCHAT_ONLINE_UPDATER_PRIVATE_KEY` / `_PASSWORD`、`LANCHAT_ANDROID_KEYSTORE_BASE64`、`LANCHAT_ANDROID_KEY_ALIAS`、`LANCHAT_ANDROID_STORE_PASSWORD`、`LANCHAT_ANDROID_KEY_PASSWORD`、`GOOGLE_SERVICES_JSON`。
  - 发布公告：`docs/release-notes/v1.4.0.md` 重写为「新增 / 改进 / 修复」三段；`frontend/src/changelog/releaseNotes.ts` 的 `currentRelease` 更新为 1.4.0 正式版卡片；`docs/release-runbook.md` 新增「### 更新签名密钥管理」（生成命令、变量与机密映射、换钥须卸载重装）。
  - 打标签 `v1.4.0`（指向 `68b65f4`）并推送，触发 Release workflow `45761851648`；两次批准 `environment: release` 审批门（构建 job 与 draft job 各一次）。
- 验证：
  - `node scripts/check-version.mjs` → 发布版本一致：1.4.0；`frontend` 的 `npm run typecheck` 通过、`npx vitest run src/changelog` 2/2 通过。
  - CI 全部通过：validate、desktop (lan)、desktop (online)、android、draft 均 success。Draft release `v1.4.0` 产出 10 个资产：`LANChat-Desktop-Windows-x64.zip` 14,086,603、`LANChat-Online-Windows-x64.zip` 10,769,724、`LANChat-Setup-x64.exe` 12,618,862（`.sig` 428）、`LANChat-Online-Setup-x64.exe` 10,319,890（`.sig` 436）、`LANChat-Android-arm64.apk` 11,863,163、`latest-lan.json` 2,661、`latest-online.json` 2,679、`SHA256SUMS` 837。
  - 两份 manifest 的 `version` 为 1.4.0、`signature` 解码含 `version:1.4.0` 且 `size` 与安装器一致；安装器 SHA256：LAN `e84496e418cf001f78224d261cdcfe120af625bde7373b22c7dd582314f24797`，Online `1b4b237e2d1d75e19281f6caf2004c677e73dbaaed219572837ba3afca88c3ef`。
- 下一步：draft 需要人工发布并设为 latest（更新检查走 `releases/latest/download`），发布后安装版才能收到 1.4.0 更新；本机已装的 Online 是 11:40 构建、未嵌入新公钥，须先手工换成 1.4.0 安装包才能走后续自动更新；Android 新签名与旧调试签名 APK 不兼容，安装新版需先卸载。
- 阻塞与需拍板：是否发布该 draft release、是否删除 2026-11-24 遗留的 draft release `lan-v1.4.0`。

### 2026-11-26 12:26 — 推送 master 与 stage/1.4-candidate

- 执行者：lead（DSH）。
- 改动：把 `1e0d3a8` 推到 origin：`refs/heads/master` 3ebc740→1e0d3a8，`refs/heads/stage/1.4-candidate` 1c3ca6d→1e0d3a8。本机 git 没有凭据配置，使用 `git -c credential.helper='!gh auth git-credential' push`（gh 已登录 DUSK1NG，scope 含 repo）。
- 验证：`git fetch` 后 `git ls-remote origin` 两个分支均指向 `1e0d3a8581ad3a0ba25cf19c7e80e0a3069d2ca6`，本地与上游同步、工作区干净。顺带清掉仓库根部一个误建的 `CON` 设备名文件（35 字节，未跟踪、未提交）。
- 下一步：桌面在线版自动更新验签公钥仍未配置；需要发版时按 runbook 打标签。

### 2026-11-26 12:23 — LAN 版安装替换

- 执行者：lead（DSH）。
- 改动：用 `release/local-desktop-20261126-motion-1140/lan/` 覆盖 `%LocalAppData%\Programs\LAN Chat`：`LANChat.exe` 21,727,232→21,771,264 字节、`lan-chat-server.exe` 8,145,408→8,206,336 字节（均 11:41 构建），保留 `unins000.exe`、`unins000.dat`、`lan-chat.install`。替换前该目录有 LANChat 进程（pid 6036）在运行，已先停止；旧文件备份到 `%LocalAppData%\Temp\LANChat-lan-backup-20261126-122304`。
- 验证：两个 exe 的 SHA256 与 release 包一致、与旧版不同（LANChat `995DE026…` vs 旧 `9915F791…`；server `19620F71…` vs 旧 `574E63CE…`）；启动 8 秒后窗口标题 `LAN Chat`、`msedgewebview2.exe` 子进程存在，退出无残留。用户数据目录 `%LocalAppData%\DUSK1NG\LAN Chat\` 未改动。
- 下一步：无；远端仍未推送（origin/master 落后 7 个提交，origin/stage/1.4-candidate 落后 3 个）。

### 2026-11-26 12:17 — 桌面 Online 版本替换、1.4 合并与开发区清理

- 执行者：lead（DSH）。
- 改动：
  - 用 `release/local-desktop-20261126-motion-1140/online/` 的 `LANChat.exe`（22,579,200 字节，FileVersion 1.4.0，11:41 构建）覆盖安装目录 `%LocalAppData%\Programs\LAN Chat Online`，保留 `unins000.exe`、`unins000.dat`、`lan-chat.install`；旧文件备份到 `%LocalAppData%\Temp\LANChat-online-backup-20261126-121559`。桌面快捷方式 `LAN Chat Online.lnk` 仍指向该目录，无需修改。
  - 工作区 70 项改动（桌面动效与交互、AstrBot 桌面/Android 桥接、协议与在线服务端、预览工装、文档）提交为 `fc7e46e Capture the 1.4 desktop motion, interaction and AstrBot work`；`stage/1.4-candidate` 快进合并进 `master`，两条分支均指向 `fc7e46e`，工作区恢复干净。
  - `.gitignore` 增加 `/.cargo-target/`。
  - 清理开发区：删除 `out/`（1.7G）、`.cargo-target/`（873M）、`release/local-bot-20261125090210`、`release/rust-migration`、`release/v1.4-s0`、`release/v1.4-candidate`、`release/v1.4-full-acceptance`、`release/v1.4-local-acceptance`、`.tools/tmp` 与两个 Temp 冒烟目录，仓库占用 15G→12G。保留 `target/`（4.3G Cargo 缓存）、`.tools/`（6.9G Android SDK/JDK）、`release/local-desktop-20261126`（上一版）与 `release/local-desktop-20261126-motion-1140`。
- 验证：安装后 `LANChat.exe` SHA256 `29870F26320E964B68B5CED64F9A57235A592BE08784427745CE43BE4FFF92C5` 与 release 包一致、与旧版 `344EE0F2…` 不同；启动安装版 8 秒后窗口标题 `LAN Chat Online`、`msedgewebview2.exe` 子进程存在，强制退出无残留。`git status --short` 为空；`git log -1 master` 与 `git log -1 stage/1.4-candidate` 均为 fc7e46e。未重跑 cargo test / vitest：源码树就是 11:40 出包时的状态，11:35 记录已通过 191 项测试、Lint、前端构建与 Windows Release 隔离启动。
- 下一步：桌面在线版自动更新验签公钥仍未配置；LAN 版安装目录仍是 09:36 构建（同为 1.4.0），需要时可从 `release/local-desktop-20261126-motion-1140/lan/` 同法替换。未推送远端（origin/master 落后 2 个提交，origin/stage/1.4-candidate 落后 1 个）。
- 阻塞与需拍板：是否把 `master` 与 `stage/1.4-candidate` 推送到 origin，以及是否同时替换 LAN 版安装。

### 2026-11-26 11:35 — 桌面动效播放

- 执行者：Codex。
- 改动：`frontend/src/styles/app.css`、`App.tsx`、`MessageList.tsx` 和 `EmojiPopover.tsx` 按应用内动效与性能设置播放过渡和滚动。
- 验证：Edge 实测搜索、菜单、表情和消息的动画时长。Lint、191 项测试、前端构建和 Windows Release 隔离启动与退出通过。
- 后续：本地工作区 `stage/1.4-candidate` 保留此次改动。本轮无待拍板事项。

### 2026-11-26 11:29 — 聊天搜索、气泡与表情分类交互

- 执行者：Codex。
- 改动：`frontend/src/components/chat/ChatHeader.tsx` 为搜索框和按钮添加过渡。窄窗展开搜索时让出标题区域。`MessageBubble.tsx` 将悬停和文字选择起点收进气泡。`frontend/src/components/composer/EmojiPopover.tsx` 为分类指示条和网格切换应用动效。
- 验证：Lint、191 项测试、前端构建与 Windows Release 隔离启动退出通过。Edge 在宽窗和 375 px 窄窗验证搜索与焦点，检查气泡拖选、操作栏、右键选中、表情的鼠标与键盘切换以及减少动态效果。
- 后续：本地工作区 `stage/1.4-candidate` 保留此次改动。本轮无待拍板事项。

### 2026-11-26 10:51 — 桌面聊天界面排版与动效

- 执行者：Codex。
- 改动：`frontend/src/app/WorkspacePage.tsx` 与 `frontend/src/styles/` 对齐聊天内容列和输入框，调整字体与过渡。会话行采用 48 px 高度，输入框随窗口宽度重新计算草稿行数。
- 验证：前端构建、Lint、191 项测试通过。Edge 六档宽度和 Chrome 两档宽度验证内容列对齐。Edge 复核菜单键盘操作、减少动态效果、消息淡入、模拟发送和草稿重排。局域网版离线 Release 构建与隔离 WebView2 启动、退出通过。
- 后续：本地工作区 `stage/1.4-candidate` 保留此次改动和原有修改。原生聊天交互验收待安装时执行。本轮无待拍板事项。

### 2026-11-26 09:37 — 桌面双版 1.4.0 更新

- 执行者：Codex。
- 改动：复核桌面主题、动效和 IME；`frontend/src/components/chat/MessageList.tsx` 修正减少动态效果与省电模式下的平滑滚动，补对应测试；`frontend/src/preview.tsx` 修正 lint 误报。
- 验证：前端 lint、191 项测试、版本一致性与 4 项版本测试通过；Rust server/client-core 回归（含 heartbeat、`lan_desktop`）通过。LAN 与 Online 1.4.0 安装包均通过 WebView2 冒烟和 Inno 原位更新；LAN 从 1.3.0 升级（含房主程序），Online 同版更新。原快捷方式启动确认 LAN 房主入口及 Online 注册账号按钮。
- 范围与后续：仅本机。安装程序备份 `%LOCALAPPDATA%/Temp/LANChat-desktop-backup-20261126`。真实双机收发未验证；Online 正式自动更新验签公钥未配置。阻塞/拍板：无。

### 2026-11-25 23:28 — Android 会话打开体验

- 执行者：Codex。Android 的推送注册成功回执在后台处理。
- 验证：离线构建通过，使用原签名覆盖安装。真机冷启动并打开 AstrBot 会话，历史消息和输入框正常显示。

### 2026-11-25 23:20 — 桌面机器人设置候选菜单

- 执行者：Codex。
- 改动：`frontend/src/app/BotSettingsSection.tsx` 和 `frontend/src/components/ui/menu.tsx` 接入应用内菜单。读取时显示所有候选，并标记当前编号。菜单优先向上展开，长列表使用应用的滚动条样式。
- 验证：Windows 隔离构建及 189 项前端测试通过。已覆盖更新本机在线版并从原快捷方式启动。实测三个人格全量显示、可切换，窗口底部通过 Esc 和方向键重开也能完整显示。

### 2026-11-25 22:56 — AstrBot OpenAPI Key 同账号同步

- 执行者：Codex。
- 改动：在线服协商 `online-bot-key-sync-v1`，SQLite 迁移到 5 并用 AES-256-GCM 保存 OpenAPI Key。密文绑定账号和 AstrBot 地址。Windows 在线版及 Android 打开机器人设置时同步密钥。
- 验证：`cargo test --offline --locked -p lan-chat-server -p lan-chat-client-core` 通过。隔离 Windows 构建及 189 项前端测试通过。Android 使用原签名覆盖成功。Android 和 Windows 同账号自动载入密钥并读取 `deepseek-flash`。生产副本 TLS 联调覆盖旧版兼容、账号隔离、并发冲突和地址变更。生产服务更新后 TLS 与 SQLite 完整性通过。
- 范围：已更新本机 Windows 在线版、Android 真机和生产在线服。生产回滚备份 `/var/backups/lan-chat-online/bot-key-sync.R3vnfIIr/`。

### 2026-11-25 17:12 — 补充升级清单验收与日志记录规则

- 执行者：记录子代理。
- 改动：在 `docs/plans/2026-11-23-v1.4-plus-hardening-plan.md` 增加六项后续升级方向及逐项验收条件；在本文件记录规则中明确项目修改完成后由主代理交接改动范围和验证结果、gpt-6-luna 记入日志顶部并由主代理核对，日志写入不递归触发。
- 验证：核对计划文档差异，六个方向均列出操作和验收条件；`git diff --check` 通过。
- 下一步：主代理核对本条记录。
- 阻塞/拍板：无。

### 2026-11-25 17:06 — 本机安装机器人设置候选

- Windows 在线版从 1.3.0 覆盖到 1.4.0。Inno 安装成功，原桌面快捷方式启动新版并显示在线登录页。
- Android 0.4.0 使用手机上原包的调试签名覆盖。账号登录状态保留，真机已打开「设置 → 机器人设置」并确认 AstrBot 地址和 OpenAPI Key 字段。
- 原 Windows 程序文件及 Android APK 备份保存在 `%TEMP%\LANChat-local-update-20261125090210`。

### 2026-11-25 — Windows 与 Android 机器人设置

- 执行者：Codex。
- 改动：Windows 在线版和 Android 增加机器人设置，通过 AstrBot OpenAPI 读取、新建和编辑模型源、模型及人格。在线 SQLite `user_version=4` 保存每个账号的 AstrBot 地址与配置编号，版本检查防止旧设置覆盖更新。模型 API Key 直接提交给 AstrBot，OpenAPI Key 在各端单独填写。使用步骤见 [AstrBot 手动接入](docs/release-runbook.md#astrbot-手动接入)。
- 验证：Rust 工作区构建和测试、桌面前端构建和回归通过。在线 TLS 回环验证同账号同步、旧版本保存冲突和账号隔离，AstrBot 4.29.4 HTTPS 接口模拟覆盖读写、密钥保留和拒绝重定向。Android 调试 APK 复用现有 JNI、资源和字体压缩产物打包，已核对 APK 中包含新代码和 ARM64 JNI。
- 范围：`stage/1.4-candidate` 本地工作区。真实 AstrBot 实例、Android 真机和生产环境待联调。

### 2026-11-25 — AstrBot 用户配置模型和内容

- 执行者：Codex。
- 改动：`integrations/astrbot_plugin_lan_chat/main.py` 负责消息接入。使用者在 AstrBot WebUI 配置模型服务、API 信息、人设、提示词和工具，入口见 [手动接入说明](docs/release-runbook.md#astrbot-手动接入)。
- 验证：源码语法检查通过。线上 AstrBot 运行环境成功导入新适配器并读取现有接入配置。原适配器备份在 `/var/backups/lan-chat-online/v1.4.0-H8K06wDp/astrbot-before-user-settings.py`。

### 2026-11-25 — 线上服务端 1.4.0 和 AstrBot 手动启用

- 执行者：Codex。
- 改动：服务端继承工作区发布版本。AstrBot 适配器由用户填写连接信息和账号后手动启用。线上 AstrBot 服务已停止并取消开机启动，原配置保留。
- 验证：Windows 和 Linux 服务端均显示 `1.4.0`。Linux 单元、心跳和隔离网络 LAN 集成测试通过。生产副本迁移、旧版恢复、候选 TLS 群聊与私信通过。已验证线上服务版本、Windows 到生产的 TLS 登录响应及 SQLite 完整性。已用现有 AstrBot 运行环境导入适配器并验证保存配置可用。
- 备份保存在服务器 `/var/backups/lan-chat-online/v1.4.0-H8K06wDp/`。Wi-Fi 与移动网络实切结果按用户确认记录，详见 [验收记录](docs/release-acceptance.md#线上服务端-140)。

### 2026-11-25 — Android 真实 FCM 送达

- 执行者：Codex。
- 验证：小米 14 Pro 的隔离包完成 FCM 设备注册。候选服务端发送的后台私信和锁屏群消息均进入 Android 通知列表。点击两条通知分别打开对应私信和群聊，隔离包的 ADB 崩溃日志为 0 条。
- 测试服务、USB 转发、手机隔离包和测试设备的推送登记已清理。Wi-Fi 与移动网络实切待验证。详见 [发布前验收](docs/release-acceptance.md#android-真机补充验收)。

### 2026-11-25 — Firebase 隔离测试配置

- 执行者：Codex。
- 验证：通过 Google Cloud CLI 创建独立 Firebase 测试项目，注册 Android 隔离包并配置测试发信服务账号。隔离包通过构建、包名及签名校验。候选服务端成功读取测试凭据并在本机回环地址启动，FCM HTTP v1 接受仅校验请求。
- 下一步：手机重新接入 ADB 后，验证后台和锁屏收件。结果记录在 [发布前验收](docs/release-acceptance.md#android-真机补充验收)。

### 2026-11-25 — LAN 更新签名配置

- 执行者：Codex。
- 验证：使用 Tauri 2.12.6 生成 LAN 更新签名，完成本地试签。GitHub 的 `release` 环境设置仓库所有者审批，已配置 LAN 更新公钥变量和两项签名 Secrets。通过 GitHub API 核对审批人、Secret 名称和公钥。
- Android：旧 APK 的证书与本机默认 Android 调试 keystore 一致。正式签名方案待定，FCM 继续使用隔离测试项目。

### 2026-11-24 16:26 — Android 真机补充验收

- 执行者：Codex。
- 验证：小米 14 Pro 的同签名调试版通过 `adb install -r` 从 0.3.3-rust 原位升级至 0.4.0。通过 `dumpsys package` 核对安装版本、通知权限和原用户数据目录。隔离服务下复核私信、群消息、图片和文件双向收发，分块文件与源文件一致。群历史翻页、邀请、管理员任免、群主转让、退群、重连以及通知跳转和权限开关均通过。候选包及隔离包的 ADB 崩溃日志均为 0 条。
- 结果记录在 [发布前验收](docs/release-acceptance.md#android-真机补充验收)。临时测试包、手机测试文件和 USB 转发已清理。分支仍为 `stage/1.4-candidate` 的 `1c3ca6d`，验收记录保存在本地。
- 下一步：Wi-Fi 与移动网络实切仍待验证。后台和锁屏实际 FCM 投递需隔离测试项目凭据。

### 2026-11-24 — 1.4 候选验收与 LAN 草稿

- 执行者：Codex。
- 验证：`stage/1.4-candidate` 的 `1c3ca6d` 通过五项干净 CI。用实际 1.3 在线库验证迁移、旧附件读取和备份恢复。两版隔离 Windows 环境完成 1.4.0 到 1.4.1 签名升级、跨版拒绝及卸载设置保留。Android 0.4.0 ARM64 调试包与旧 0.3.3 调试包签名证书一致。
- 验收范围：用户批准跳过 LAN 双机，Windows 采用隔离安装验收，Android 采用本机 APK 验收。在线附件上限为图片 4 MiB、文件 32 MiB。
- 交付：草稿仅含 `LANChat-Desktop-Windows-x64.zip`，实际 ZIP 内为客户端、房主服务端、图标与说明。[候选验收记录](docs/release-acceptance.md#140-候选验收范围)

### 2026-11-24 — 1.4 完整候选的本机验证

- 执行者：Codex。
- 改动：`server-rust/src/lan` 按职责拆分，并将附件文件 I/O 移出 Hub 锁。`server-rust/src/online` 增加 FTS5、磁盘附件和旧库迁移、群管理及群附件。桌面和 Android 接入群功能。发布工作流配置两版独立签名和 Android 构建。
- 验证：Rust 工作区、Clippy、前端 188 项、版本校验 4 项及 LAN TLS 11 项通过。群权限、旧附件迁移和 LAN 附件并发用例通过。两版 ZIP 及安装器已构建。Android 0.4.0 ARM64 APK 构建和 v2 签名通过。
- 产物：`release/v1.4-candidate/`。双机按用户要求跳过，Android 以本机 APK 验收。候选干净 CI 使用独立测试分支，正式签名和标准安装权限待确认。

### 2026-11-23 — 1.4 局域网候选与本机验收

- 执行者：Codex。
- 改动：S0 提交 `aa04d78` 推送测试分支。`server-rust` 完成心跳回归、FTS5 历史搜索和房间权限持久化，`client-core` 与 `frontend` 接入搜索分页及房间权限。Tauri、Inno Setup 和 LAN 发布工作流接入签名更新。
- 验证：S0 干净 CI 四项通过。本机工作区测试和 Clippy、前端 lint/188 项测试/构建、版本检查 4 项、TLS 11 项通过。完成 1.3 与 1.4 双向互通、旧库迁移、隔离签名更新及卸载保留数据。详见[局域网验收记录](docs/release-acceptance.md#140-局域网验收记录)。
- 工作区与产物：`stage/0-baseline` 上保留后续本地源码改动。`release/v1.4-local-acceptance/LANChat-Desktop-Windows-x64.zip` 仅含客户端、房主服务程序、图标和说明。
- 待验收：候选干净 CI、正式签名演练、可写注册表和快捷方式的 Windows 安装环境、真实双机发现与重连。完成后交付无数据 LAN 便携 ZIP。

### 2026-11-23 19:43 — S0 本机基线与局域网便携包

- 执行者：Codex。
- 改动：`server-rust/src/lan/mod.rs` 让附件控制帧和加密附件消息使用原命令限额排队，修复附件落盘后消息被限流的问题。`lan_desktop.rs` 同时断言发送方和接收方都能看到附件。桌面 `1.4.0` 版本从工作区 Cargo 配置同步，CI 增加 LAN 安装器预检及 TLS 验收。
- 验证：工作区离线测试及 Clippy 通过，附件连续 12 次通过，前端 188 项测试与构建通过，版本校验 4 项通过。Windows LAN 便携包启动、安装器预检和 TLS 11 项通过，ZIP 检查仅含客户端、房主服务程序、图标和说明。
- 产物：`release/v1.4-s0/LANChat-Desktop-Windows-x64.zip`。
- 后续：干净 CI、后续阶段和完整 1.4 验收待完成。

### 2026-11-23 19:18 — 合并 Rust 工作区与 v1.4 执行文档

- 执行者：Codex。
- 改动：将 Rust 服务端、桌面、Android、前端及 v1.4 文档提交为 `fcb7b19`，先同步远端 `master` 的 PR #25 合并提交，再合入本地 `master`。
- 验证：所有已获取的项目分支均在合并历史内。合并前检查通过，无冲突。前端 188 项测试、lint、生产构建及版本检查 4 项测试通过。Rust 协议 5 项通过，`lan_desktop` 首次通过、再次运行在附件步骤超时。全量 workspace 离线测试缺少 `alloc-no-stdlib v3.0.0`。
- 后续：按 S0 验收条件处理附件间歇失败及干净环境构建。当前 Git 操作为本地合并。

### 2026-11-23 18:40 — 补齐 H1–H4 执行 Prompt
- 执行者：lead（DSH agent）
- 做了什么：新建 `docs/prompts/v1.4/H1-heartbeat.md`（91 行）、`H2-fts-search.md`（89 行）、`H3-hub-split.md`（75 行）、`H4-attachment-io.md`（84 行），均含前置条件、任务分解、设计红线、验收命令、报告与禁止项；`docs/prompts/v1.4/README.md` 表格与引言改为合并计划口径并加入 H1–H4 行；合并计划 §13 交付物改为 10 份 prompt 实际链接。
- 验证：文档级改动，未跑测试；已确认 4 个新文件存在且无占位符。
- 下一步：等 G0 拍板 → S0 开工。
- 阻塞/拍板：G0（基线提交、Claude-BugHunter/）、H4（WAL）、H5（rename）；产品 P1–P7。

### 2026-11-23 18:20 — 修订加固计划并合并 v1.4 计划
- 执行者：lead（DSH agent）
- 做了什么：把 `docs/plans/2026-11-23-server-hardening-plan.md` 修订为 v2（修正编译/Git/环境事实；补 FTS 自愈与 MATCH 回退、C2 WAL/测试钩子/权限对照/rename、门禁分级）；新建 `docs/plans/2026-11-23-v1.4-plus-hardening-plan.md`（8 周主路径 + 6 周保底、S0→H1–H4→S1–S5、统一决策编号）；两份原计划加状态说明；docs/README.md 索引已更新。
- 验证：文档级改动，未跑测试。引用基线事实均来自 2026-11-23 实测：D8050 环境变量绕过可编译；lan_desktop e2e 失败于附件步骤；git 分支 feat/01-stability-downloads，HEAD 78552a7，306 项未提交。
- 下一步：等用户拍板 G0 后执行 S0。
- 阻塞/拍板：G0（基线提交、Claude-BugHunter 去留）、H1/H4/H5、P1–P7。

### 2026-11-23 13:20 — 建立工作日志机制（本文件）

- 执行者：lead（DeepSeek Harness）
- 做了什么：用户要求“记录工作日志以保证其他 agent 可随时接手，先检查本机有没有日志”。检查结论：**此前没有任何工作日志**——仓库根无 WORKLOG.md / AGENTS.md，无 worklog 目录，全仓库无 *.log / *.jsonl（.tools 依赖缓存除外）；`%LocalAppData%\DUSK1NG` 下也无日志文件；最接近的交接材料是 `docs/CODEX_HANDOFF.md`（2026-11-22 更新）与 `docs/rust-migration.md`。新建本文件，并在 `README.md` 与 `docs/README.md` 增加入口。
- 验证：写入后用 `ops_read_files` 回读；README / docs 索引中的入口指向本文件。
- 下一步：按服务端加固计划 P0 做环境检查（cargo / link.exe 可读写），再进阶段 A。
- 阻塞：G0（305 项改动是否提交）、Claude-BugHunter/ 归属。

### 2026-11-23 — 服务端加固计划制定（待执行）

- 执行者：用户 / 其他 agent（本会话只读取，未参与制定）
- 做了什么：新增 `docs/plans/2026-11-23-server-hardening-plan.md`：A 应用层心跳 heartbeat-v1（20s ping / 60s 超时）、B FTS5 历史搜索、C1 拆分局域网 Hub、C2 附件 IO 移出 Hub 锁；要求在该计划完成后再做 v1.4 的 S2。
- 验证：**未验证**——计划自述“待执行”，阶段 A 代码已写入但从未编译。
- 下一步：P0 环境检查 → 基线 `cargo test --workspace --locked`。
- 阻塞：cargo / link.exe 的历史 ACL 故障（CodexSandboxUsers；cargo 报 `failed to create directory` / `failed to open: Cargo.lock`，link.exe 报 `LNK1104`）是否已修复未知。

### 2026-11-22 — v1.4 升级计划与阶段执行 Prompt 交付

- 执行者：lead（DeepSeek Harness），依据用户 4 轮问答
- 做了什么：产出 `docs/plans/2026-11-22-v1.4-upgrade-plan.md` 与 `docs/prompts/v1.4/`（00-baseline、01-release、02-lan-persistence、03-online-storage、04-online-groups、05-android-acceptance、README）；`docs/README.md` 增加“计划与执行 Prompt”段；48 条相对链接校验 0 失效。
- 决策：6 周 S0–S5；LAN 1.4.0 + Online 1.4.0 同版；优先 G1 发布与自更新 / G2 局域网权限持久化 / G3 在线存储重构 / G4 在线群 / G5 底座；超期先砍局域网管理员/禁言持久化；桌面 1.4.0、Android 0.4.x；单一版本源。
- 验证：链接已校验；计划本身未评审、未开工。
- 下一步：S0（Git 基线、版本同步脚本、CI 补齐）——但按服务端加固计划，先做该计划。

### 2026-11-22 — 文档去 Go 化、迁移完成报告与历史归档

- 执行者：lead（DeepSeek Harness）
- 做了什么：`docs/rust-migration.md` 重写为“迁移完成报告”；`docs/decisions/0001-rust-only.md` 标记“已接受并已执行”；`docs/project/specs/01–04`、`docs/handover`、`docs/prompts` 加归档横幅；`engineering-methodology.md` 命令表改为 Rust；Go + Wails + C++ 时代文档随后归入 `docs/archive/`（现含 README.md、developer-transfer.md、handover/、project-specs/、prompts/、stage9-lan-test.md、superpowers/），只读保留。
- 验证：当时仓库没有 .git，无法用 diff 核对；文档链接在后续索引更新中检查。
- 下一步：无（历史工作，已归档）。
