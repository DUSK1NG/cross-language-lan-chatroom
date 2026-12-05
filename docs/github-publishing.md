# GitHub 发布清单

Windows 用户从安装器或便携运行包启动 LetsChat（单一客户端同时支持在线账号与局域网模式）。

## 发布前验证

```powershell
git status --short
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-desktop.ps1

cargo test --workspace --locked

powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-source-launcher.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-unified-release.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1
```

要求：工作区只包含预期改动，Rust 测试和源码启动器 dry-run 检查通过。

## 发布资产

### 1. Windows 安装器

文件名：`LetsChat-Setup-x64.exe`

使用 `scripts\package-installer.ps1` 从已经验证的统一运行目录生成。安装器按当前用户安装，不请求管理员权限；默认创建桌面与开始菜单快捷方式，并在 Windows“已安装的应用”中注册 `LetsChat` 卸载项。卸载程序与快捷方式时保留 `%LOCALAPPDATA%\DUSK1NG\LetsChat\` 中的私钥、本地钥匙和数据库，避免静默删除数据。

### 2. Windows 便携运行包

文件名：`LetsChat-Windows-x64.zip`

使用 `scripts\package-unified-release.ps1` 生成。便携包包含双模式桌面客户端、本地房主服务端 `lan-chat-server.exe`、应用图标与使用说明。

每台电脑都运行同一套 LetsChat 客户端：既可登录自建在线服务器，也可切换局域网模式一键开房或加入聊天室。

### 3. Android 手机版

文件名：`LetsChat-Android-arm64.apk`

同时支持在线账号与局域网模式，与桌面端共用 Rust `client-core` 端到端加密核心。

### 4. 校验与源码启动器包（开发者可选）

- `SHA256SUMS`：全部发布产物的完整性校验清单。
- `LANChat-Source-Launcher-windows-x64.zip`（开发者可选）：使用 `scripts\package-source-launcher.ps1` 生成，只复制 Git 跟踪的源码，并在压缩前后验证不含证书、私钥、数据库、构建输出和本机依赖缓存。

## 严禁进入 GitHub 或 Release 资产的内容

- `server-lan.key`、任何 `.key` / `.pem`
- `chat.db`、历史消息、日志与访问令牌
- `out/`、`.tools/`、`node_modules/` 和本机构建缓存
- 房主生成的证书目录

可以公开：源码、构建脚本、文档、测试、CI 配置，以及说明如何让房主单独生成/分发公开证书的文字。

## 推送

完成本地验证且 CI 通过后，由仓库维护者执行：

```powershell
git push origin master
```

发布前确认 GitHub Actions 的 Rust 服务端、前端、Windows 桌面、Android 与源码启动器检查均通过。在 Windows 发布机验证 WebView2 启动和便携运行包。
