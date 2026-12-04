# 设计计划：更新器防回滚 · MLS 身份绑定 · 线上压测与备份演练

> **归档（2026-12-04）**：这份计划的落地情况分三种。第 1 章（更新器防回滚）已实现，现行做法见 [发布运行手册](../release-runbook.md)。第 3 章只落地了一部分：压测工具 `tools/loadgen` 和备份恢复演练脚本已经在仓库里，定时备份与每月演练的流程还没有写进运维手册。第 2 章（MLS 身份绑定）没有按本文实施，后续由新的群聊加密方案另行设计。本文不再更新，只作当时的决策记录。

- 日期：2026-11-30
- 目标基线：LAN Chat `v1.4.1`（代码证据取自同级工作区 `happy-squid`）
- 三个目标：**安全**（不回退、不冒充）、**可持续运营**（有 SLO、有演练、可交接）、**人性化**（提示说人话、维护不打扰）
- 本文档只做设计，不含实施改动。

---

## 0. 结论先行

| 主题 | 现状 | 主要缺口 | 优先级 |
| --- | --- | --- | --- |
| 更新器 | HTTPS + minisign 验包 + 大小/文件名核对 | **版本号不受签名保护**，可被降级或伪造成 9.9.9；安装器不拦降级；公钥只有一把 | P0 |
| MLS 身份 | `BasicCredential(user_code)` + 不校验身份的 `BasicIdentityProvider` | 成员可冒充他人身份发布密钥；签名密钥每次启动重建；客户端不校验叶子身份 | P0/P1 |
| 压测/备份 | `lan-chat-backup` backup/verify/restore 可用；健康端点齐全 | 无压测工具、无 SLO、无演练流程与记录；备份无异地加密副本；RTO/RPO 未测 | P1 |

---

## 1. 更新器防回滚

### 1.1 现状证据

- `apps/desktop/src-tauri/src/updates.rs`
  - 只允许 `https`，校验收件人/凭据为空（`https()`，L74-83）。
  - `PUBLIC_KEY` 取自编译期环境变量，**只有一把**（L41-45）。
  - 更新清单端点为 GitHub `releases/latest/download/latest-lan.json` / `latest-online.json`（L36-40）。
  - `update.verify(&bytes)` 只验证安装包字节的 minisign 签名（L181、L198）。
  - 下载时比对 `size`、文件名必须是 `LANChat[-Online]-Setup-x64.exe`（L123-133、L168-180）。
  - 版本高低由 Tauri 插件默认比较语义决定，**签名不覆盖 version 字段**。
- `scripts/make-updater-manifest.mjs`
  - 生成的 `latest-<edition>.json` 含 `version / pub_date / notes / platforms[target].{url,signature,size}`。
  - **清单本身不签名**；签名只覆盖安装包字节。
- `installer/LANChat.iss`
  - `AppVersion` 来自构建变量（L10-12），`InitializeSetup` 只识别 `/LANCHATUPDATE=1`（L77-79），**没有降级拦截**。

### 1.2 威胁模型

攻击者若能控制发布渠道（CI 密钥泄露、仓库维护者账号、GitHub Release 权限、DNS/CDN 劫持后再配合法签名）：

1. 把清单写成 `version: "99.0.0"`，`url` 指向一个**签名合法的旧版安装包**（1.3.x）。
2. 客户端认为这是“更新”，通过签名校验，安装回旧版。
3. 结果：旧版已知漏洞被重新引入，且用户没有任何提示。

`SECURITY.md` 目前把这种情况归为“发布渠道失陷，不是客户端漏洞”。本计划的目标是**即使渠道被半失陷，也不能静默降级**，并把影响限制在可控范围。

### 1.3 设计

#### 1.3.1 签名发布声明（Release Statement）

新增每个版别一份：

```
release-lan.json        release-lan.json.sig
release-online.json     release-online.json.sig
```

结构（字段固定，便于客户端严格校验）：

```json
{
  "schema": 1,
  "edition": "lan",
  "target": "windows-x86_64-lan",
  "version": "1.5.0",
  "installer": "LANChat-Setup-x64.exe",
  "sha256": "…",
  "size": 12345678,
  "min_supported": "1.4.1",
  "floor": "1.4.1",
  "key_id": "2026-a",
  "issued_at": "2026-11-30T00:00:00Z",
  "expires_at": "2026-12-30T00:00:00Z"
}
```

- 用**同一把更新私钥**做 minisign 签名，产出 `.sig`。
- 客户端顺序（严格）：
  1. 拉取声明与 `.sig`。
  2. 验签（内置公钥，按 `key_id` 选择）。
  3. 校验 `edition/target/installer` 与当前构建一致。
  4. 校验 `version` 与更新清单中的 `version` **完全一致**；不一致即拒绝。
  5. 校验 `size`、`sha256` 与清单、下载字节一致。
  6. 下载后先校验 `sha256`，再让 Tauri 验安装包签名。
- **版本号、URL 主机、文件名只认声明**：清单退化为“传输载体”，不再是权威来源。

#### 1.3.2 本地版本下限（Floor）

- 客户端在用户数据目录记 `update-floor` 文件：`max(当前运行版本, 见过的最大有效 floor)`，只升不降。
- 声明中 `version < floor` → 拒绝，提示“检测到更旧的版本，已忽略”。
- 支持服务端/发布方通过声明**抬高** floor（例如强制淘汰有严重漏洞的 1.4.x）。

#### 1.3.3 新鲜度

- `expires_at` 过期不当作致命错误：
  - 自动更新：静默跳过本次检查；
  - 设置页：温和提示“暂时无法确认最新版本，你的程序可以正常使用”。
- 目的：防止有人长期给客户端喂一份旧声明，同时不影响正常用户。

#### 1.3.4 安装包二次核对

- 下载完成后读取 PE 的 `ProductVersion`，必须等于声明里的 `version`。
- `LANChat.iss` 增加 `InitializeSetup` 逻辑：
  - 读取注册表已安装版本；
  - 静默更新（`/LANCHATUPDATE=1`）遇到降级 → 直接返回失败；
  - 手动安装旧版 → 弹窗确认，确认后**先备份数据目录**再安装。

#### 1.3.5 双公钥与轮换

- 构建期内置 **当前 + 下一把** 更新公钥（`LANCHAT_UPDATER_PUBLIC_KEY` / `LANCHAT_UPDATER_PUBLIC_KEY_NEXT`）。
- 声明带 `key_id`，客户端据此选择公钥。
- 支持一份**签名的吊销列表**（`revoked-keys.json`），被吊销的 `key_id` 一律拒绝。
- 流程写进 `docs/release-runbook.md`：新增下一把 → 观察一个版本周期 → 切换 `key_id` → 旧钥降级为仅验旧声明 → 超期移除。

#### 1.3.6 发布流水线

- `make-updater-manifest.mjs` 增加生成 `release-<edition>.json`。
- `sign-sums-*` 作业负责给它签名（沿用现有环境拆分：`release` 只持 LAN 密钥、`release-online` 独立）。
- `verify-release-assets.mjs` 增加交叉校验：声明的 `version/url/size/sha256` 必须与清单、真实资产三者一致，否则发布失败。
- 持有私钥的作业与 `release-publish` 继续保持隔离（现有约束不动）。

### 1.4 人性化

- **修复坏版本不降级，而是往前发**：1.4.3 出问题就发 1.4.4（代码等同 1.4.1），客户端照常升级，用户无感。这条写进发布手册。
- 用户手动装旧版时提示：“你要安装的版本比当前旧，旧版可能缺少安全修复。继续之前我们会先备份你的聊天数据。”
- 错误文案分级说明，不用术语：
  - “更新包没有通过官方校验，已停止安装，你的聊天不受影响。”
  - “暂时无法确认最新版本，你的程序可以正常使用。”
- 便携版（ZIP）不参与自动更新，但设置页给出明确的“下载新版 ZIP”入口与校验码，和现在一致。

### 1.5 验收

- **单元测试**（`scripts/tests/*.test.mjs` + Rust 单测）：
  - 合法声明通过；
  - `version` 与清单不一致 → 拒绝；
  - `version < floor` → 拒绝；
  - 签名错误 / `key_id` 未知 / 已吊销 → 拒绝；
  - `sha256`/`size` 与字节不一致 → 拒绝；
  - PE 版本与声明不一致 → 拒绝；
  - `expires_at` 过期 → 跳过自动更新、不崩溃。
- **夹具测试**：“清单写 9.9.9 + 旧版合法安装包”整链必须被拒。
- **兼容性**：1.4.1 客户端仍能升级到新版（清单结构只增不改）；过渡版本必须实测。
- **发布演练**：一次 rc 走通声明验签，`verify-release-assets` 通过。

### 1.6 风险与回退

- 风险：声明校验过严导致“无法更新”。缓解：分两步上线（见 §5 待拍板 1），先发“写声明、不强制”的过渡版。
- 风险：公钥轮换把老客户端锁死。缓解：双公钥 + 一个版本周期观察。

---

## 2. MLS 身份绑定

### 2.1 现状证据

- `crates/client-core/src/mls.rs`
  - `BasicCredential::new(identity.as_bytes())`（L38），`BasicIdentityProvider`（L41），**不校验凭据与发送方一致**。
  - `Mls::new()` 每次构造都 `signature_key_generate()`（L34-37），**签名密钥不持久**。
  - `join()` 后只校验 `group_id`（L99-103），不校验 Welcome 内的成员身份。
  - `handle_commit` / `handle_proposal` 只做“是不是 Proposal/Commit”，不校验新增叶子身份（L108-122）。
- `crates/client-core/src/transfers.rs`
  - Welcome 只校验 `target_user_code == 自己` + digest（L134-142），之后直接 `join`（L151）。
  - Proposal/Commit 只校验 `epoch` 连续（L194-197）。
- `server-rust/src/lan/mls.rs`
  - `key_package.publish` 只校验“不透明、长度上限”，把包按连接身份存进 `mls_key_packages`（L29-40），**不解包、不校验 credential**。
  - `fetch` 有 `mls_access` 访问控制（L41-66、L205-231）。
- 在线版：`server-rust/src/online` 下无 MLS 引用（已确认），MLS 目前只服务 LAN 附件链路。

### 2.2 威胁模型

1. **KeyPackage 冒充**：成员 A 用 `BasicCredential("B")` 生成 KeyPackage 并发布，服务端按连接身份存成 A 的包；但包内 credential 写的是 B。其他成员按“给 B 加群”流程拿到 A 的包，最终加进来的是 A 的密钥，B 本人从未参与 → A 可读 B 应当收到的加密附件。
2. **叶子身份替换**：Commit/Welcome 中新增叶子身份与 `target_user_code` 不一致，客户端不检查 → 成员变更可被伪造。
3. **密钥静默变化**：签名密钥每次启动重建，任何人对“我的密钥变了”都没有可见信号。
4. **换设备与重装**：目前 `device-secret` 有绑定模型（`server-rust/src/lan/store.rs` L321-344：`bind_lan_device_if_empty` / `reset_lan_device`），但 MLS 密钥与之无关。

### 2.3 设计

#### 2.3.1 签名密钥持久化

- 每台设备生成一把**长期 MLS 签名密钥**（P-256，与 `P256_AES128` 套件一致）。
- 存储：
  - Windows：DPAPI 加密后落盘，位置与 `device-secret` 同级；
  - Android：Keystore 保护；
  - 私钥永不进日志、不进备份明文（备份已加密，见 §3）。
- `Mls::new(identity, persisted_key)`：有持久密钥则复用，没有则生成并保存。

#### 2.3.2 服务端发布校验

- 服务端引入 `mls-rs`（与客户端同版本），处理 `key_package.publish` 时：
  1. 解析 KeyPackage；
  2. 校验 credential 身份 == 连接的 `normalized_code`；
  3. 校验签名公钥 == 该账号已绑定的公钥；
  4. 校验套件为 `P256_AES128`；
  5. 拒绝不一致的包（`Rejected` 常量复用现有风格，如 `MLS_KEY_PACKAGE_IDENTITY_MISMATCH`）。
- 新增列 `mls_signature_key`（`accounts` 表，默认 `''`）：
  - 首次发布时绑定（`UPDATE … WHERE mls_signature_key=''`，与 `bind_lan_device_if_empty` 同模式）；
  - 房主踢人 / 重置设备时与 `device_secret_hash` 一起清空（扩展 `reset_lan_device`）。
- 统一心智模型：**换设备 = 找房主重置**。不引入第二套恢复流程。

#### 2.3.3 客户端校验

- 自定义 `IdentityProvider`：credential 必须是规范化 `user_code`（小写、合法字符集）。
- 处理 Add/Welcome/Commit：
  - 新增叶子身份必须等于消息 `target_user_code`；
  - Welcome 内所有成员叶子必须与名册一致（或至少：自己 + 新成员）；
  - 不一致 → 拒绝并上报用户可见提示。
- 本地按 `user_code` 首次信任并缓存签名公钥（TOFU），存进用户数据目录的 `mls-pins.json`。

#### 2.3.4 身份变更体验

- 固定公钥变化时不静默接受：
  - 提示：“小王的加密身份变了，通常是换了电脑或重装。如果不确定，请当面或电话核对下面 6 组数字。”
  - 数字由公钥指纹派生（SHA-256 → 6 组 4 位），与现有证书指纹核对体验一致。
  - 可“稍后核对”，不阻塞聊天；**发送附件前再提示一次**。
- 房主成员面板增加“已绑定设备 / 待重置”，重置按钮旁写明后果（该成员下次登录需重新绑定）。

#### 2.3.5 兼容与迁移

- 用协议能力位（`capabilities`）协商：老客户端走现有宽松路径，新客户端在能力协商后强制校验。
- 过渡期：服务端对老 KeyPackage 记录 `legacy` 标记，监控使用量；一个版本周期后改为强制。
- 更新 `docs/protocol.md`，写清字段与拒绝码。

### 2.4 人性化

- 提示只用“身份变了 / 请核对数字”，不出现 `credential`、`leaf node` 等术语（详情放“查看原因”折叠区）。
- 默认不阻塞日常聊天，只在**安全相关动作**（发附件、加群）前提示。
- 房主操作只增加一个按钮，不增加必填流程。

### 2.5 验收

- **服务端测试**（`server-rust/tests/`）：
  - credential 冒用被拒；
  - 签名公钥与绑定不一致被拒；
  - 重置后同账号可重新绑定；
  - 老客户端在兼容期仍可发布/接入（legacy 路径）。
- **客户端测试**：
  - Add 目标不符 → 拒绝；
  - Welcome 名册不符 → 拒绝；
  - 重启后签名公钥不变；
  - pin 变化触发提示且不阻塞普通消息。
- **端到端**：`lan_desktop` 附件链路连续 12 次通过（与现有门槛一致）。

### 2.6 风险与回退

- 风险：服务端解析 KeyPackage 引入解析面。缓解：严格长度上限、拒绝未知套件、用同版本 `mls-rs`、对解析失败只拒绝不 panic。
- 风险：老客户端兼容断链。缓解：能力位 + 一个版本周期观察，先在 LAN 版落地。
- 边界不变：**房主/服务器可见明文**仍是设计取舍，本次不改变；目标是防成员互相冒充，并让房主替换密钥这件事可被看见。

---

## 3. 线上压测与备份演练

### 3.1 现状证据

- `docs/operations.md`：已有部署、健康检查（`/healthz`、`/readyz`、`/metrics`）、备份、恢复、升级、回滚章节。
- `lan-chat-backup`：SQLite 在线备份，含 `chat.db`、`chat.db.files/`、`attachments/`、`archive/`、`certs/`、`device-secret`、`bot-key.json`、`manifest.json`（SHA-256 清单），支持 `verify` 与原子 `restore`。
- `deploy/systemd/lan-chat-online.service`：`DynamicUser` + `LoadCredential` + 最小权限。
- `WORKLOG.md` 待办：“线上仍需在维护窗口完成多 `/64` 真实网络测试、**压测**、生产库升级前**备份/回滚演练**”。

### 3.2 压测设计

#### 3.2.1 工具

- 新增 `tools/loadgen`（Rust，复用 `lan-chat-protocol` 编解码），避免额外运行时依赖。
- 场景：
  1. 登录风暴（注意 bcrypt 槽位限流，单独测）；
  2. 私信收发；
  3. 离线消息堆积后集中上线拉取；
  4. 群消息扇出；
  5. 图片上传/下载；
  6. 心跳长连接保持。
- 每个场景可独立开关，输出 JSON 汇总（延迟分位、错误率、吞吐、RSS、磁盘增长）。

#### 3.2.2 目标（先在旧库副本上量基线再定）

| 指标 | 初始目标 |
| --- | --- |
| 在线长连接 | ≥ 1000 |
| 消息延迟 P99 | < 300 ms |
| 错误率 | < 0.1% |
| `/readyz` | 全程 200 |
| 内存 / 磁盘 | 有明确上限，不随时长线性增长 |

#### 3.2.3 阶段

1. **本地**：旧库副本，定基线。
2. **新服务器预热**：上线前，零风险。
3. **生产维护窗口**：10% → 50% → 100% 梯度，随时可停。

#### 3.2.4 安全阀

- 压测账号统一 `loadtest-` 前缀，单独配额，结束后自动清理。
- 停止开关：`/metrics` 的错误率、延迟、磁盘余量任一越线 → 自动停止。
- 正式压测前一天发维护公告（见 §3.4）。

### 3.3 备份与演练设计

#### 3.3.1 定时备份

- systemd timer：`lan-chat-backup backup --keep 30`。
- 备份目录用 `age`（或 `gpg`）加密，异地存一份（3-2-1：三份、两种介质、一份异地）。
- 备份含私钥与 `device-secret` → **必须加密**，ACL 限制到服务账户与运维账户。

#### 3.3.2 每月恢复演练

流程（脚本化，输出到 `docs/drills/YYYY-MM.md`）：

1. 取最近一份备份 → `restore` 到临时目录；
2. `lan-chat-backup verify`；
3. 用另一端口起服务；
4. 冒烟：合成账号登录、读历史、取附件；
5. 记录 RTO（恢复耗时）与 RPO（最后一条可恢复消息的时间差）；
6. 失败自动报警。

#### 3.3.3 升级门禁

- 没有“当天通过 verify 的备份”就不允许升级。
- `docs/operations.md` §6 增加检查单条目。

#### 3.3.4 首次演练 = 生产服务器迁移

- 旧机备份 → 新机恢复 → 压测 → 切流 → 旧机保留 7 天作为回退。
- 迁移前明确“回滚适用条件”：若新机已接收新消息，回滚前要先保留这些消息。

### 3.4 人性化与可持续运营

- **运维手册**写成“检查单 + 每步预期输出”，任何接手的人照着做即可（延续 `docs/operations.md` 现有风格）。
- **维护公告模板**三档：
  - 提前 24 小时（计划内维护）；
  - 开始（服务暂停）；
  - 结束（恢复 + 影响说明）。
- **报警分级**：只有影响用户可用性的问题才在夜间叫人；演练失败进工单，不打电话。
- **演练全程不需要手抄密码或密钥**：凭据只走环境变量或 credential 文件，和现有 systemd 设计一致。

### 3.5 验收

- 压测报告：每个场景的基线、目标、实测值、瓶颈结论。
- 演练记录：至少一次“备份 → 恢复 → 冒烟”完整闭环，含 RTO/RPO。
- 升级门禁：检查单可执行、可审计。

---

## 4. 排期与分工（遵循 AGENTS.md）

| 阶段 | 内容 | 执行 | 审查 |
| --- | --- | --- | --- |
| S1（约 1 周） | 更新器：签名声明 + 本地下限 + PE 核对 + Inno 降级拦截 + 双公钥 | `hand-worker` × 2（写域互斥：客户端 Rust / 发布脚本） | `review`（安全 + 兼容） |
| S2（约 1.5 周） | MLS：持久密钥 + 服务端校验 + IdentityProvider + TOFU/UI + 能力协商 | `hand-worker` × 2（服务端 / client-core + 前端） | `review`（安全 + 协议） |
| S3（与 S1/S2 并行，约 1 周） | loadgen + 备份 timer + 演练脚本 + 手册 + 公告模板 | `hand-worker` × 1 | 不需要 |
| S4 | 新服务器迁移即首次演练 + 压测，然后发 1.5.0 | 人工 + 检查单 | — |

约束（沿用仓库规则）：
- 每个文件同一时间只有一个写者；
- 派单只给最小充分上下文；
- 没有真实命令输出不声称通过；
- 安全/协议改动必须过 `review`。

---

## 5. 待拍板事项

1. **更新声明的过渡方式**
   - A（推荐）：先发只写入声明、不强制校验的过渡版，下一版强制；
   - B：这一版直接强制校验。
2. **MLS 公钥变更**
   - A（推荐）：只提示、不阻塞；
   - B：发送附件前必须完成人工核对。
3. **压测生产窗口**：可以接受维护窗口压测，还是只在新服务器上线前压一次？
4. **异地备份位置**：另一台 VPS、对象存储、本机 NAS？
5. **S1 范围**：在线版是否一起纳入防回滚？（在线版与 LAN 共用同一套更新器代码，推荐一起做。）

---

## 6. 附：关键代码位置索引

| 主题 | 文件 | 关键位置 |
| --- | --- | --- |
| 更新器校验 | `apps/desktop/src-tauri/src/updates.rs` | L36-45 端点/公钥；L74-83 HTTPS；L123-133 大小/文件名；L181、L198 验签 |
| 清单生成 | `scripts/make-updater-manifest.mjs` | L33-46 |
| 安装器 | `installer/LANChat.iss` | L10-12 版本；L77-79 更新模式 |
| 发布校验 | `scripts/verify-release-assets.mjs` | L6-7、L147-148 |
| MLS 客户端 | `crates/client-core/src/mls.rs` | L31-57 凭据/密钥；L97-106 join；L108-122 提案/提交 |
| MLS 传输 | `crates/client-core/src/transfers.rs` | L127-209 |
| MLS 服务端 | `server-rust/src/lan/mls.rs` | L29-40 发布；L41-66 拉取；L205-231 访问控制 |
| 设备绑定模型 | `server-rust/src/lan/store.rs` | L321-344 |
| 运维手册 | `docs/operations.md` | 全文（§4 备份、§5 恢复、§6 升级、§7 回滚） |
| systemd | `deploy/systemd/lan-chat-online.service` | 全文 |
| 备份工具 | `tools/backup/src/layout.rs`、`tools/backup/src/main.rs` | 备份目录布局 |
