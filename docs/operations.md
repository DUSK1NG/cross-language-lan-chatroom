# LAN Chat 运维手册

本文件只使用 `<host>`、`<user>`、`<credential-path>` 等占位示例。**不要**把真实地址、
用户名、私钥路径或在线用户 IP 写进仓库任何文件。

## 1. 部署拓扑

| 组件 | 说明 |
| --- | --- |
| 服务端 | `lan-chat-server --mode online`，监听 `0.0.0.0:8888` |
| 健康端点 | `--health-listen 127.0.0.1:8889`，仅 loopback |
| 数据库 | `/var/lib/lan-chat-online/chat.db`（SQLite，WAL 模式） |
| 附件 | `chat.db.files/`（在线）或 `attachments/`（LAN） |
| 归档 | `archive/`，超出每会话 10000 条的历史 |
| TLS | 通过 systemd `LoadCredential` 挂载，不写进 unit |

## 2. 首次部署

```bash
# 1. 获取并验证发布资产
gh release download v1.4.1 --dir deploy-artifacts \
  --pattern lan-chat-server-linux-x86_64 \
  --pattern lan-chat-server-linux-x86_64.sig \
  --pattern SHA256SUMS \
  --pattern SHA256SUMS.lan.sig
node scripts/verify-release-assets.mjs --release-dir deploy-artifacts --edition lan

# 2. 安装二进制
sudo install -o root -g root -m 0755 \
  deploy-artifacts/lan-chat-server-linux-x86_64 /usr/local/bin/lan-chat-online

# 3. 准备证书（权限必须 600 root:root）
sudo install -d -m 700 /etc/lan-chat
sudo install -m 600 <credential-path>/tls.crt /etc/lan-chat/tls.crt
sudo install -m 600 <credential-path>/tls.key /etc/lan-chat/tls.key

# 4. 渲染并安装 systemd unit
bash scripts/render-systemd-unit.sh \
  --service lan-chat-online \
  --binary /usr/local/bin/lan-chat-online \
  --db /var/lib/lan-chat-online/chat.db \
  --tls-cert-source /etc/lan-chat/tls.crt \
  --tls-key-source /etc/lan-chat/tls.key \
  --health-listen 127.0.0.1:8889 \
  | sudo tee /etc/systemd/system/lan-chat-online.service > /dev/null
sudo systemctl daemon-reload
sudo systemctl enable --now lan-chat-online.service
```

渲染器拒绝换行、控制字符和凭据形状的内容，只接受路径。

## 3. 健康检查

```bash
curl -fsS http://127.0.0.1:8889/healthz   # 进程存活
curl -fsS http://127.0.0.1:8889/readyz    # 能接客
curl -fsS http://127.0.0.1:8889/metrics   # Prometheus 文本
```

`/readyz` 返回 503 的常见原因：

| 现象 | 检查 |
| --- | --- |
| 数据库不可读 | `sqlite3 /var/lib/lan-chat-online/chat.db 'PRAGMA integrity_check'` |
| 附件目录不可写 | `/var/lib/lan-chat-online/chat.db.files` 的属主与权限 |
| 维护任务停滞 | `journalctl -u lan-chat-online -n 200` 里的 `maintenance` 行 |
| 磁盘余量不足 | `df -h /var/lib/lan-chat-online` |

指标不含账号、消息内容或完整 IP。不要在没有访问控制的情况下把 `/metrics` 转发到公网。

## 4. 备份

`lan-chat-backup` 随 Release 发布，用 SQLite 在线备份 API 取一致快照，**服务运行时也可安全备份**。

```bash
/tmp/lan-chat-backup backup \
  --db /var/lib/lan-chat-online \
  --out /var/backups/lan-chat \
  --bot-key-file /etc/lan-chat/bot-key \
  --keep 30

/tmp/lan-chat-backup verify --backup /var/backups/lan-chat/<timestamp>
```

备份目录包含：

| 路径 | 说明 |
| --- | --- |
| `chat.db` | 一致快照 |
| `chat.db.files/` | 在线附件与图片 |
| `attachments/` | LAN 模式附件 |
| `archive/` | 历史归档 |
| `certs/` | TLS 证书与私钥 |
| `device-secret` | 设备绑定密钥 |
| `bot-key.json` | 可选 |
| `manifest.json` | 每个文件的 SHA-256 |

**必须备份 `chat.db.files/` 和 `archive/`**：漏掉它们时备份、验证、恢复全部成功，恢复后
文件却不存在。

备份含私钥与设备绑定密钥，必须加密存放并限制 ACL。

## 5. 恢复

```bash
sudo systemctl stop lan-chat-online.service

/tmp/lan-chat-backup restore \
  --backup /var/backups/lan-chat/<timestamp> \
  --target-root /var/lib/lan-chat-online \
  --replace-stopped

/tmp/lan-chat-backup verify --backup /var/lib/lan-chat-online
sudo systemctl start lan-chat-online.service
```

`restore` 先写 `.restore-partial-*` 暂存目录、校验通过后才原子替换，并把现有数据改名为
`<目录名>.previous-<时间戳>` 保留。目标非空时必须显式 `--replace-stopped`。

## 6. 升级

```bash
# 1. 备份（见上）
# 2. 部署新二进制
sudo install -m 0755 deploy-artifacts/lan-chat-server-linux-x86_64 \
  /usr/local/bin/lan-chat-online.bak-$(date +%Y%m%d-%H%M%S)
sudo install -m 0755 /tmp/lan-chat-server-<version> /usr/local/bin/lan-chat-online
# 3. 重启并验证
sudo systemctl restart lan-chat-online.service
curl -fsS http://127.0.0.1:8889/readyz
```

数据库迁移只增不删，回滚到上一版本二进制是安全的。

## 7. 回滚

```bash
sudo systemctl stop lan-chat-online.service
sudo install -m 0755 /usr/local/bin/lan-chat-online.bak-<timestamp> /usr/local/bin/lan-chat-online
sudo systemctl start lan-chat-online.service
```

## 8. 归档与保留

```bash
lan-chat-online --mode online \
  --archive-retention-days 365 \
  --archive-budget-bytes 8589934592 \
  --archive-min-disk-free-bytes 536870912
```

- 归档预算或磁盘余量不足时，本次跳过裁剪，**活跃消息一条不动**，日志记 `skipped_bytes`。
- 任何无法完整归档的消息（源文件缺失、摘要不符、分块不连续）整条留在活跃表，不删除。
- TTL 清理每次最多处理 100 条，先删登记行再删磁盘文件。

## 9. 安全基线

- 健康端点只监听 loopback；`render-systemd-unit.sh` 拒绝非 loopback 地址。
- TLS 私钥通过 `LoadCredential` 挂载，权限 600 root:root，不写进 unit。
- systemd unit 启用 `NoNewPrivileges`、`ProtectSystem=strict`、`PrivateTmp` 等最小权限项。
- 生产凭据（SSH 私钥、bot-key、FCM 凭据）不进入仓库；轮换后更新凭据库。
- 仓库启用 secret scanning 与 push protection；`master` 要求 PR 与全部 CI。

## 10. 故障排查

| 症状 | 排查 |
| --- | --- |
| 服务起不来 | `journalctl -u lan-chat-online -n 100`；检查 `--db` 路径与证书 |
| `/readyz` 一直 503 | 见第 3 节；常见是附件目录权限 |
| 归档目录持续增长 | 检查 `--archive-retention-days` 与维护任务日志 |
| 恢复后附件 404 | 备份时漏了 `chat.db.files/` 或 `archive/` |
| 磁盘满 | 清理旧备份、压缩数据库：`lan-chat-online --mode online --db <path> --vacuum` |
