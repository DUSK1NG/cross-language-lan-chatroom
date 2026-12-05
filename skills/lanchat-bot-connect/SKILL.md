---
name: lanchat-bot-connect
description: Connects AI agents and bots (DSH 大肥鱼, AstrBot, or custom Open Bots) to a LetsChat / LAN Chat online server via account-scoped Bot credentials and the Open Bot API (/bot/v1/ws + /bot/v1/*).
---

# LetsChat / LAN Chat Bot 接入指南

本技能用于将外部 Agent、DSH（大肥鱼）、AstrBot 或通用开放 Bot 安全接入 LetsChat / LAN Chat 在线服务端。

## 1. 在客户端创建独立账号 Bot

每个账号最多可创建 20 个相互独立的机器人，彼此拥有独立 `bot_id`、`bot_token`、可见范围与分层权限：

1. 在桌面端打开 **设置 › 机器人 › 我的账号机器人**，点击 **新建机器人**。
2. 选择机器人类型：`dsh`（DSH 大肥鱼）、`astrbot`（AstrBot）或 `open`（通用开放 Bot）。
3. 填写昵称、头像标记与可见范围：
   - `self_dm`：仅自己私聊可见（默认推荐）。
   - `selected_groups`：绑定到自己已加入的指定群聊，默认采用 `mention` 模式（仅 `@机器人` 或斜杠指令触发）。
4. 按最小权限原则勾选分层开关：
   - **基础对话（`basic_chat`）**：私聊 / `@Bot` 回复、多气泡、流式更新、确认卡片。
   - **富媒体（`rich_media`）**：通过 `/bot/v1/media/upload` 上传图片和文件。
   - **房间动作（`room_actions`）**：群成员查询与群公告更新。
5. 创建成功后立即复制并安全保存一次性明文 `bot_token`（`lcb_...`）。服务端只保存其 SHA-256 哈希；如需更换可随时点击 **轮换令牌** 使旧令牌立即失效。

> 服务端启动开放 Bot 网关需附加参数 `--bot-api-listen <ADDR>`（例如 `127.0.0.1:8444` 或 `0.0.0.0:8444`；非 loopback 地址强制启用与主服务一致的 TLS 证书）。

## 2. 开放 Bot 接口速查

所有请求必须携带请求头 `Authorization: Bearer <bot_token>`。

### 2.1 实时事件推送：`GET /bot/v1/ws`

标准 RFC 6455 WebSocket 握手成功后，服务端推送如下 JSON 事件：

| `event` | 触发场景 | 关键字段 |
| :--- | :--- | :--- |
| `session.ready` | 握手成功 | `bot_id`, `owner_code` |
| `message.dm` | 所属账号向该 Bot 发私聊 | `message_id`, `sender_code`, `content`, `media?`, `reply_to_message_id?` |
| `message.group_mention` | 授权群聊内 `@Bot` 消息 | `group_id`, `message_id`, `sender_code`, `content`, `media?` |
| `command.slash` | `/new` `/reset` `/status` `/cancel` `/bot-ping` | `slash_command`, `sender_code`, `group_id?` |
| `confirm.responded` | 用户点击确认卡片「允许一次 / 拒绝」 | `card_id`, `message_id`, `decision` (`approved`/`rejected`) |
| `stream.cancel` | 用户点击「停止生成」 | `message_id`, `cancelled_by` |
| `persona.updated` | 账号人格保存或删除 | `owner_code`, `action`, `revision` |

> **断线/超时自动收尾**：若 Bot 在流式回复期间断线，或超过空闲超时（默认 30 秒）未发送 `PATCH`，服务端会自动将该消息收尾为 `stream_state: "interrupted"` 并标注「回复中断，点击重试」。

### 2.2 HTTP 端点：`/bot/v1/*`

- `GET /bot/v1/me`：查询当前机器人身份、绑定群聊与权限。
- `POST /bot/v1/messages`：发送回复（支持 `X-Request-Id` 或 `request_id` 防重发）：
  - **多气泡**：传 `"bubbles": ["第一段", "第二段"]`（单次最多 10 条，每条不超过 48 KiB）。
  - **流式回复**：传 `"streaming": true`（可附带 `"reasoning_content"`），随后调用 `PATCH /bot/v1/messages/{message_id}` 增量推送 `{ "content": "...", "append": true, "reasoning_content": "...", "append_reasoning": true, "done": false|true }`。
  - **群内「仅触发者可见」私密回复**：群消息传 `"ephemeral": true, "visible_to_user_code": "<触发者代码>"`，仅推给触发者，不落公开群历史。
  - **交互确认卡片**：传 `"confirm_card": { "title": "...", "description": "...", "allow_label": "允许一次", "deny_label": "拒绝" }`。
- `POST /bot/v1/messages/{message_id}/stop`：主动停止流式生成。
- `POST /bot/v1/thinking`：推送思考状态 `{ "target_user_code" | "group_id", "active": true|false, "label": "正在思考…" }`。
- `POST /bot/v1/media/upload`：需开启 `rich_media` 权限，通过 `content_base64` 直接上传图片或文件（禁止要求服务端代拉外部 URL）。
- `GET /bot/v1/media/{token}`：使用事件里签发的短期（默认 5 分钟）绑定会话令牌下载用户发来的图片或文件。
- `POST /bot/v1/rooms/actions`：需开启 `room_actions` 权限，支持 `list_members` 与 `announce`。
- **限流处理**：收到 `HTTP 429` 时必须读取响应头 `Retry-After`（秒）后退避重试。

## 3. 参考接入包

- **DSH（大肥鱼）**：见 `integrations/dsh-lanchat/`（未填凭据静默休眠、凭据走 DSH 凭证管理、按会话严格隔离上下文）。
- **AstrBot**：见 `integrations/astrbot_plugin_lan_chat/`（完整支持 `Plain`/`Image`/`File`/`At`/`Reply` 五类组件、多模态与非多模态降级、局域网自动重连、48 KiB 提示词与防撞车命名空间人格同步）。

## 4. 安全底线

1. **绝不**将 `bot_token` 写入仓库、提交到 Git 或打印到日志。
2. **绝不**关闭 TLS 证书校验或要求在公网使用明文 HTTP/WS。
3. AI 机器人会话由协议字段 `is_bot: true` 显式标注为「AI 对话 · 非加密」，服务端会拒绝向 Bot 发送 E2EE 密文载荷。
4. 仅通过服务端签发的 `/bot/v1/media/{token}` 下载用户媒体，禁止向任意内网/本机 URL 发起 SSRF 抓取。
