# LetsChat

<p>
  <img src="assets/brand/lchat-wordmark.svg" alt="LChat Wordmark" height="44" />
</p>

[![CI](https://github.com/DUSK1NG/LetsChat/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/DUSK1NG/LetsChat/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/DUSK1NG/LetsChat?label=release)](https://github.com/DUSK1NG/LetsChat/releases/latest)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Android-4a4a4a)

**LetsChat** 是一款自托管、默认端到端加密的 Windows & Android 聊天工具——**一个客户端同时支持「在线账号」与「局域网聊天」两种模式**，不依赖任何第三方云服务。

![LetsChat 浅色界面](docs/assets/chat-light.png)

## 核心亮点

1. **双模式合一**：同一套 Windows / Android 客户端，既能连自建在线服务器跨网长期聊，也能随时切到局域网模式（附近发现 / 扫码 / 邀请链接 / 4 位入房码）零注册开聊。
2. **默认端到端加密**：群聊、局域网房间、私聊与文件传输助手默认基于 `mls-rs` 端到端加密，服务器管理员和房主都看不到聊天原文；AI 对话明确标注「AI 对话 · 非加密」。
3. **聊天记录恢复码**：记录先在本机加密再上传自建服务器备份，换机或重装后输入一次恢复码即可完整找回。
4. **我的设备 · 文件传输助手**：置顶自聊入口，电脑与手机登录同一账号即可原画/文件加密互传，支持常用设备免确认直收。
5. **账号独立多类型 Bot 开放平台**：可为自己账号挂载多个独立机器人（内置 AstrBot 适配器、`dsh-lanchat` 模板与 `/bot/v1` 开放接口），支持逐字流式回复、折叠思考过程、停止生成、确认卡片与群内「仅你可见」。
6. **顺手体验与双源自动更新**：支持中文房间名、右键免打扰（仅 @我）、多行引用、断网暂存自动重发、可选动效偏好与光标追随；内置 GitHub 官方源 + 国内加速镜像源（`https://dl.dusk1ng.dev/`），所有更新包均经公钥签名校验。

## 下载与安装

前往 [GitHub Releases](https://github.com/DUSK1NG/LetsChat/releases/latest) 下载最新版本（通俗更新日志见 [v2.0.1 更新说明](docs/release-notes/v2.0.1.md)）：

| 文件 | 说明 |
| --- | --- |
| [LetsChat-Setup-x64.exe](https://github.com/DUSK1NG/LetsChat/releases/latest/download/LetsChat-Setup-x64.exe) | Windows 安装版（含在线 + 局域网双模式） |
| [LetsChat-Windows-x64.zip](https://github.com/DUSK1NG/LetsChat/releases/latest/download/LetsChat-Windows-x64.zip) | Windows 免安装便携版（使用见 [便携运行包说明](docs/unified-package.md)） |
| [LetsChat-Android-arm64.apk](https://github.com/DUSK1NG/LetsChat/releases/latest/download/LetsChat-Android-arm64.apk) | Android 手机版（含在线 + 局域网双模式） |
| [SHA256SUMS](https://github.com/DUSK1NG/LetsChat/releases/latest/download/SHA256SUMS) | 全部产物的完整性校验码 |

- **系统要求**：Windows 10 / 11（64 位，需 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)，Windows 11 已自带）或 Android 9 及以上。Windows 安装包未购买商业代码签名证书，如遇“未知发布者”提示，请先核对 `SHA256SUMS` 再安装。
- **老版本升级（`1.4.3` / `2.0.0`）**：直接原地安装或通过软件内「检查更新」升级即可，旧数据目录（`LAN Chat Online` / `LAN Chat`）会自动平滑迁移到 `%LOCALAPPDATA%\DUSK1NG\LetsChat\`，不会丢失聊天记录与本地钥匙。

## 快速上手

1. **在线账号登录**：打开 LetsChat，填入自建服务器域名和端口，注册或登录账号；点击会话列表加号输入对方用户代码即可私聊或建群，对方离线时消息会在下次登录自动送达。
2. **局域网建房与加入**：在同一客户端切换到「局域网」模式——房主点“创建本地聊天室”即可一键开房；成员可通过“附近聊天室”、粘贴邀请链接或输入 4 位入房码加入。**首次连接陌生房主前，请先通过当面、电话等可信渠道核对屏幕上的证书指纹或 4 位校验码**，经房主同意即可入房（详细步骤见 [局域网使用说明](docs/release-setup.md)）。
3. **手机端使用**：安装 `LetsChat-Android-arm64.apk` 后，可在登录页按需切换「在线」与「局域网」——在线模式用同一账号同步互通；局域网模式支持扫码、粘贴 `lanchat://join` 邀请链接或填写 4 位入房码，同样需核对 4 位校验码。需要消息推送时，可在「设置 → 私信系统通知」中开启。

## 安全边界速览

- **服务端看不到什么**：群聊、局域网房间、好友私聊、「我的设备 · 文件传输助手」消息及加密附件默认采用 `mls-rs` 端到端加密，服务端和房主只能看到密文；开启「聊天记录恢复码」后，备份数据先在本机加密再上传，服务端无法解密。
- **服务端看得到什么**：连接与路由元数据（账号代码、在线状态、群/房间成员列表、消息时间戳与密文大小）、明确标注「AI 对话 · 非加密」的机器人会话，以及兼容未升级旧客户端时的明文回退。
- **传输、更新与国内镜像**：客户端与服务端全程使用 TLS 1.2+，局域网首次连接需人工核对指纹或校验码；自动更新仅走 HTTPS，国内加速镜像（`https://dl.dusk1ng.dev/`）严格白名单且只做加密传输转发，落地前客户端强制使用内置公钥校验签名。
- **数据存放**：私钥、本地数据库、聊天记录与文件只保存在本机 `%LOCALAPPDATA%\DUSK1NG\LetsChat\` 与你的自建服务器中，不上传任何第三方云；请勿把私钥或数据库放进 Git 或同步网盘。

完整安全策略与漏洞私密报告方式请阅读 [SECURITY.md](SECURITY.md)。

## Bot 接入与开发者入口

- **Bot 接入生态**：内置 AstrBot 插件 [integrations/astrbot_plugin_lan_chat](integrations/astrbot_plugin_lan_chat/)、轻量 DSH 模板 [integrations/dsh-lanchat](integrations/dsh-lanchat/README.md)，以及面向 AI Agent 的接入指南 [skills/lanchat-bot-connect/SKILL.md](skills/lanchat-bot-connect/SKILL.md)。
- **源码构建、服务端部署与架构文档**：完整文档索引见 [docs/README.md](docs/README.md)（涵盖架构、通信协议、测试指南、在线服务端部署与发布手册）。

## 许可

本仓库采用 [MIT 许可证](LICENSE)。客户端不内置任何公共服务器地址，所有在线服务地址均由使用者自行填写与托管。
