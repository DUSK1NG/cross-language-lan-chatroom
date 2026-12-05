# LetsChat 文档索引

本文件是 `docs/` 的唯一入口。仓库根 `README.md` 面向使用者，这里面向开发、部署、发布与接手维护。

## 先读这几篇

- [架构说明](architecture.md)：运行时链路、协议与桥接边界、安全与资源限制。
- [协议规范](protocol.md)：帧格式、消息类型与兼容规则。
- [运维手册](operations.md)：在线服务端部署拓扑、证书挂载、备份与恢复。

## 开发与测试

- [测试指南](testing.md)
- [工程方法论](project/steering/engineering-methodology.md)
- [设计语言](project/steering/design-language.md)
- [界面规格](ui-design-spec.md)

## Bot 集成与开放平台

- [AI Agent / Bot 接入技能](../skills/lanchat-bot-connect/SKILL.md)：独立账号 Bot 创建、`/bot/v1/ws` 事件推送与 `/bot/v1/*` 接口速查。
- [DSH（大肥鱼）轻量接入模板](../integrations/dsh-lanchat/README.md)：零外部依赖参考模板，支持凭据托管、会话隔离与流式回复。
- [AstrBot 适配器插件](../integrations/astrbot_plugin_lan_chat/)：支持五类组件、多模态降级与人格同步的官方适配器。

## 功能说明

- [离线消息](offline-messages.md)
- [管理员与权限](administrator.md)
- [跨网络：Radmin VPN](cross-network-radmin.md)
- [跨网络：Sakura Frp（已搁置）](cross-network-sakura-frp.md)

## 发布

- [版本说明 v2.0.1](release-notes/v2.0.1.md)
- [版本说明 v2.0.0](release-notes/v2.0.0.md)
- [版本说明 v1.3.0](release-notes/v1.3.0.md)
- [发布检查清单](release-checklist.md)
- [发布验收](release-acceptance.md)
- [发布运行手册](release-runbook.md)
- [发布包与局域网使用说明](release-setup.md)
- [Windows 便携运行包](unified-package.md)
- [Windows 安装器说明](installer.md)
- [GitHub 发布](github-publishing.md)

## 决策与迁移

- [ADR-0001：只用 Rust 实现](decisions/0001-rust-only.md)
- [Rust 迁移完成报告](rust-migration.md)

## 计划与执行 Prompt

- [v1.4.1 安全整改设计](archive/superpowers/specs/2026-11-28-lan-chat-security-remediation-design.md)
- [v1.4.1 集成分支与发布方案](archive/superpowers/plans/2026-11-28-v1.4.1-integration-release.md)
- [服务端 P0 安全整改](archive/superpowers/plans/2026-11-28-server-p0-security.md)
- [配额与客户端兼容](archive/superpowers/plans/2026-11-28-quota-client-compatibility.md)
- [发布链供应链加固](archive/superpowers/plans/2026-11-28-release-supply-chain.md)
- [运维与数据恢复](archive/superpowers/plans/2026-11-28-operations-data-recovery.md)

## 已知问题

- [已知问题](known-issues.md)

## 历史文档

Go + Wails + C++ 时代的计划、规格、交接记录与迁移执行 Prompt 已归档到 [docs/archive/](archive/README.md)，只读保留，供回溯。之后归档的文档也放在那里，目前有两份：2026-11-22 的 [交接说明](archive/CODEX_HANDOFF.md) 和 2026-11-30 的 [更新器防回滚 · MLS 身份 · 压测演练设计计划](archive/2026-11-30-updater-rollback-mls-identity-drills.md)。

## 维护约定

- 新增文档放在 `docs/` 顶层，文件名用小写连字符；主题成组时建子目录（如 `decisions/`、`release-notes/`）。
- 新增、移动或删除文档后同步更新本索引。
- 描述“当时怎么做”的文档一旦过期，移动到 `docs/archive/` 并在文首加归档横幅，不要直接删除。
- 架构决策写成 `decisions/NNNN-<topic>.md`，编号递增；被取代的决策保留原文，只追加状态与替代链接。
- 每次会话结束前在仓库根 `WORKLOG.md` 顶部追加一条工作日志（格式见该文件）；只记路径、结论与验证命令，不写聊天内容或密钥。该文件只保留在本机，不进仓库，也不出现在远端。
