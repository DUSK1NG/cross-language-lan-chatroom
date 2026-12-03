# 跨语言通信协议

## 1. 传输层

- 传输协议：TCP
- 服务端监听：`0.0.0.0:8888`
- 安全层：TLS 1.2 或更高版本
- 字符编码：UTF-8
- 消息内容只作为文本数据处理，不执行命令或脚本

TLS 只负责加密 TCP 字节流，不改变应用层消息格式。

## 2. 消息帧

```text
+----------------------+---------------------------+
| 4-byte length        | UTF-8 JSON payload      |
| unsigned, big-endian |                           |
+----------------------+---------------------------+
```

长度字段表示 JSON Payload 的字节数：

```text
1 <= length <= 65536
```

它不是 Unicode 字符数量。长度按 4 字节大端序读写：Go 参考实现使用 `binary.BigEndian`，C++ 历史实现使用 `htonl()` 和 `ntohl()`，Rust 实现使用 `u32::to_be_bytes()`。

TCP 不保证一次 `send()` 对应一次 `recv()`，因此双方必须循环读取完整的 4 字节长度头和完整 Payload。

## 3. 登录

客户端发送：

```json
{
  "type": "login",
  "username": "Bob",
  "user_code": "B001"
}
```

成功：

```json
{
  "type": "login_ok",
  "username": "Bob",
  "user_code": "B001",
  "content": "Login successful"
}
```

失败：

```json
{
  "type": "login_error",
  "content": "User code already exists"
}
```

用户名可以重复，用户代码由服务端按不区分大小写的规则保证唯一。

LAN 客户端和服务端在登录时协商 `heartbeat-v1`。服务端回显该能力后，客户端每 20 秒发送 `{"type":"ping"}`，服务端回复 `{"type":"pong"}`。连续 60 秒无入站帧的连接会关闭。心跳沿用帧格式，业务命令配额保持独立。旧连接沿用原空闲时限，访客重连仍需房主审批。

## 4. 群聊

客户端发送：

```json
{
  "type": "chat",
  "content": "你好，这是中文消息。",
  "room": "lobby"
}
```

服务端广播：

```json
{
  "type": "chat",
  "username": "Alice",
  "user_code": "A001",
  "room": "lobby",
  "content": "你好，这是中文消息。"
}
```

发送者身份由服务端根据当前 TCP 连接绑定，客户端不能伪造。

## 5. 私聊

```json
{
  "type": "private_chat",
  "target_user_code": "B001",
  "content": "你好"
}
```

私聊只发送给发送者和目标用户，不受频道限制。目标代码不存在、目标是自己或消息内容非法时，服务端只向发送者返回 `error`。

## 6. 频道、权限和在线成员

```json
{"type":"room_join","room":"study_group"}
{"type":"room_create","room":"private_group","private":true}
{"type":"room_leave"}
{"type":"rooms_request"}
{"type":"users_request"}
```

频道只能由 `room_create` 创建；`room_join` 只会加入已存在的频道。私有频道仅管理员、频道创建者和被邀请的成员可见、可加入。

协商 `lan-room-roles-v1` 后，`room_action` 支持 `grant_admin`、`revoke_admin` 和 `set_password`。角色命令使用 `target_user_code`，密码命令使用 `room_password`，空密码清除私密频道的密码。服务端提交修改后用原 `command_id` 确认。移除成员和删除频道时，受影响客户端收到切回大厅的 `room_join` 通知。房主的连接审批与全局禁言权限独立于频道管理员。

协商 `lan-history-pages-v1` 后，桌面搜索用 `history_request` 的 `before_message_id` 请求更早一页，用 `history_response.has_more` 与回显的 `command_id` 更新当前查询。LAN 搜索按原会话权限过滤，短关键词使用 `instr`，长关键词使用 FTS5 字面匹配，已撤回内容从搜索结果中排除。普通历史仍保留撤回占位。

Online 历史用 `online-history-pages-v1` 协商搜索分页。`group_history` 使用 `group_id`，支持同样的搜索、游标和 `has_more`。新入群成员只收到加入之后的群历史，退出或移除即撤销后续访问。

Online 群管理协商 `online-group-management-v1`。`group_invite`、`group_kick`、`group_role` 和 `group_transfer` 使用 `group_id` 与 `target_user_code`。`group_role` 的 `content` 为 `admin` 或 `member`。`group_update` 和 `group_announce` 的 `content` 分别为群名和公告。`group_list` 返回当前角色、邀请人和 `joined_after`，`group_detail` 还返回公告和成员角色。

Online 群附件协商 `online-group-attachments-v1`。`dm_file_init`、`dm_image_chunk` 和 `dm_image_get` 附带 `group_id`。文件按 `attachment_id` 下载，服务端对每个分块核对成员权限与历史边界。`dm_file_cancel` 取消发送者尚未发布的上传。附件上限为图片 4 MiB、文件 32 MiB。旧客户端的群附件消息显示为文本。群 FCM 路由包含 `recipient`、`groupId`、`senderUserCode` 与 `messageId`。

客户端可以在 `login.capabilities` 中声明 `room-password-v1`。服务端在 `login_ok.capabilities` 中确认后，私有频道的创建和加入请求可携带 `room_password`，密码留空表示创建普通私有频道。密码最多 72 个 UTF-8 字节。服务端通过 `room_details[].password_required` 提示当前用户需要密码，创建者可直接进入。携带 `command_id` 的创建或加入请求会收到同类型确认，失败时返回对应的 `error`。

频道创建者或全局管理员可发送：

```json
{"type":"room_action","content":"invite","room":"private_group","target_user_code":"B001"}
{"type":"room_action","content":"remove_member","room":"private_group","target_user_code":"B001"}
{"type":"room_action","content":"delete","room":"private_group"}
```

服务端返回：

```json
{
  "type": "rooms_response",
  "rooms": ["lobby", "study_group"],
  "room": "study_group",
  "room_details": [
    {"name":"lobby","private":false,"can_manage":false},
    {"name":"study_group","owner_code":"A001","private":true,"can_manage":true}
  ]
}
```

```json
{
  "type": "users_response",
  "users": ["Alice#A001@lobby", "Bob#B001@study_group"],
  "user_details": [
    {"username":"Alice","user_code":"A001","room":"lobby","is_admin":true}
  ]
}
```

客户端连接时请求成员和频道列表，收到在线状态变化事件时刷新成员列表。收到非当前会话消息时，在对应频道或私聊列表显示未读数量。

## 7. 系统提示

```json
{
  "type": "system",
  "room": "lobby",
  "content": "Bob#B001 joined the chat"
}
```

系统提示带有所属房间，客户端只将其显示在对应频道，不显示在私聊窗口。

## 8. 错误和断线

以下情况会拒绝当前消息或关闭当前连接：

- 长度头不足 4 字节
- 长度为 0 或超过 64 KiB
- Payload 不是合法 UTF-8
- JSON 格式错误
- 缺少必要字段
- 用户代码重复
- 客户端异常断开

单个客户端的异常不能使服务端崩溃，也不能影响其他客户端。

## 9. 1.4.1 服务端加固与协议兼容

1.4.1 的服务端加固（预认证准入、文件 IO 分阶段、字节账本与存储预算、设备绑定事务）**没有新增或修改任何线协议字段**，帧格式、命令名和能力标识与 1.4.0 相同，旧客户端无需升级。

可观察的行为差异只有错误文案：存储预算、磁盘空间不足、同一附件正在处理上一个分块时，服务端返回中性的拒绝文案，不泄露账号是否存在、收件箱状态、文件路径或密钥。客户端遇到这类拒绝应像处理其他命令错误一样提示并允许稍后重试。

### 9.1 频道目录分页（`lan-directory-page-v1`）

频道数量超过一页时，`rooms_response` 会分页返回。客户端在 `login.capabilities` 中声明 `lan-directory-page-v1` 后，`rooms_request` 可携带两个可选字段：

```json
{"type":"rooms_request","limit":100,"rooms_offset":0}
```

- `limit`：本页最多返回多少条，缺省 100，服务端上限 100。
- `rooms_offset`：从第几条开始，缺省 0。

响应回显同一 `rooms_offset`，并用 `has_more` 表示还有下一页：

```json
{
  "type": "rooms_response",
  "rooms_offset": 0,
  "has_more": true,
  "rooms": ["lobby", "study_group"],
  "room_details": [{"name":"lobby","private":false,"can_manage":false}]
}
```

客户端必须用**响应回显的** `rooms_offset` 判断合并方式：`0` 表示第一页，整体替换本地目录；大于 `0` 表示追加，并按房间名去重。服务端在成员角色变更、频道密码变更等场景会主动推送 `rooms_offset` 为 `0` 的首页，客户端收到后必须整体替换，否则 `can_manage`、`password_required` 的变更和被删除的频道不会反映到界面。

**旧客户端降级**：未声明该能力的客户端拿到的仍是一次性全量响应，`rooms_offset` 与 `has_more` 缺省。当全量响应超过单帧上限（`MAX_FRAME_BYTES`）时，服务端用二分搜索截断到能装下的最大前缀，并返回 `has_more: true`，而不是发送超大帧导致断连。旧客户端因此只会看到前若干个频道，但连接保持可用。

**旧服务端兼容**：未声明该能力的服务端不会回显 `rooms_offset`，其缺省值 `0` 使新客户端走「整体替换」，与分页前的行为一致。

### 9.2 入房码与设备放行（`lan-join-code-v1`）

登录有三条互相独立的进入途径，按下表顺序判断：

| 条件 | 结果 |
| --- | --- |
| 本机房主（回环地址、管理员代码） | 直接进入 |
| 服务端库里已有该账号的 `device_secret_hash`，且本次 `device_secret` 通过 bcrypt 校验 | 直接进入，不需要入房码和审批 |
| 登录消息带 `join_code` | 校验入房码，通过后进入 |
| 没带 `join_code`，且房主开启手动审批（默认） | 发 `login_pending`，等房主批准；`seconds_left` 为审批剩余秒数 |
| 没带 `join_code`，且房主关闭手动审批 | `login_error`（需要入房码） |

首次登录的新账号提交客户端自己生成的 `device_secret` 不会被当作放行依据：账号没有已绑定的设备时，设备校验结果是「未绑定」。房主踢人或重置设备会清掉绑定，该设备下次登录重新走上表。

**入房码**：4 位，字符取自 `2-9` 和去掉 `I L O` 的大写字母；比较不区分大小写、忽略首尾空白，用常量时间比对。默认 5 分钟过期，房主可以刷新、自定义（4 位字母或数字）或关闭入口。入房码保存在内存里，服务端重启后重新生成。

**失败限流**：同一来源（IPv4 按单个地址，IPv6 按前 64 位）连续输错 5 次，锁定 60 秒。该计数与设备校验的限流（8 次锁 120 秒）互不影响。输错时 `login_error` 带 `attempts_left`；锁定时带 `seconds_left`，锁定期间正确的入房码也会被拒绝。入房码过期或入口关闭不计入失败次数。

房主命令（`admin_action`，仅管理员），`content` 取值：

| `content` | 附加字段 | 作用 |
| --- | --- | --- |
| `join_code_get` | | 只回复请求者当前状态 |
| `join_code_refresh` | | 换一个随机码并重新计时 |
| `join_code_set` | `join_code` | 改成自定义码，入口开关不变 |
| `join_code_open` | `enabled` | 开关入房码入口 |
| `join_manual_approval` | `enabled` | 开关没带码连接的手动审批 |

状态以 `join_code_state` 推送给声明了该能力的管理员（登录后一次，之后每次变更）：`join_code`、`seconds_left`、`join_open`、`manual_approval`。`connection_approval_request` 也带 `seconds_left`，客户端可以做不阻塞界面的横幅倒计时。

未声明该能力的旧客户端行为不变：不带入房码，仍走手动审批；只有已绑定设备会因为第二行而免审批。

**入房模式**：服务端用 `--lan-join-mode manual|code` 决定没带入房码的连接怎么处理，缺省 `manual`（等房主审批）。桌面端「创建本地聊天室」以 `code` 启动房间：没带入房码的新设备直接收到「需要入房码」，已绑定的设备照常免码。房主随时可以用 `join_manual_approval` 切回手动审批，或用 `join_code_open` 关闭入口。

### 9.3 局域网扫码进房 URI（`lanchat://join`）

房主把当前邀请显示成二维码，二维码内容是一条版本化 URI。桌面端生成它，Android 端和其他客户端解析它；桌面端的序列化和解析在 `protocol-rust/src/join_uri.rs`。

```
lanchat://join?v=1&host=<host>&port=<port>&code=<CODE>&fp=<FP>[&name=<urlencoded_name>]
```

| 字段 | 必填 | 含义 |
| --- | --- | --- |
| `v` | 是 | 固定为 `1`；不认识的版本一律拒绝 |
| `host` | 是 | IPv4 地址、带方括号的 IPv6 地址或主机名 |
| `port` | 是 | 服务端 TLS 端口，1–65535 |
| `code` | 是 | 4 位字母或数字的入房码；解析端不区分大小写，提交前统一转大写 |
| `fp` | 是 | 4 位十进制证书核对码，与客户端首次连接时展示的核对码同源 |
| `name` | 否 | 房主或聊天室的展示名，最多 64 字节，不含控制字符；只用于界面预览，不参与任何安全判断 |

**编码**：值按 UTF-8 做百分号编码，只有 `A-Z a-z 0-9 - . _ ~` 原样保留。序列化时括号和冒号会被编码（`[fe80::1]` 写成 `%5Bfe80%3A%3A1%5D`），解析时两种写法都接受。参数顺序不限，序列化时固定为上表顺序。不认识的参数被忽略；同一个参数出现两次、`%` 后面不是两位十六进制、解码后不是合法 UTF-8，都按无效处理。

**host 校验**：主机名按标签校验（每段 1–63 个字母、数字或连字符，不以连字符开头或结尾，总长不超过 253 字节）。含 `/`、`@`、`:`（方括号内的 IPv6 除外）、空格的值一律拒绝，避免链接把连接带到别处。

**不携带的内容**：链接里没有房间密码、设备密钥或会话密钥。扫码之后的所有传输都走 TLS。

**扫码后的校验**（客户端必须按这个顺序）：

1. 解析失败（缺字段、版本不对、格式错误）：不发起连接，提示「二维码无效或版本不支持」。
2. 连接 `host:port`，取服务端证书，按本节末尾的「证书核对码」算法算出 4 位数字，与 `fp` 比较。
3. 与 `fp` 一致：首次连接就记住这张证书（以房主名为键），把 `code` 填入登录消息的 `join_code`。之后同一房主的重连不再提示。
4. 与 `fp` 不一致，或该房主已记住的证书与现在这张不同：直接拦截并报错，不发送入房码，也不发送设备密钥。
5. 入房码被拒绝时按 9.2 的 `attempts_left` / `seconds_left` 提示。

4 位核对码只有一万种取值，攻击者可以刻意凑出同码证书，所以它只是当面核对的辅助。能抵抗伪造的是 TLS 对证书的校验，以及首次记住之后「证书突变即拦截」。

**证书核对码**：取证书 DER 的 SHA-256，前 4 个字节按大端读成无符号整数，对 10000 取余，左补零到 4 位。
