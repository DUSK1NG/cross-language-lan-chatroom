# Windows 安装器说明

`LetsChat-Setup-x64.exe` 是 LetsChat 的标准 Windows 安装包，**一份安装包同时包含「在线账号」与「局域网聊天」双模式**。无论是连接自建在线服务器，还是作为局域网房主或成员，安装后均使用同一个 LetsChat 客户端。

## 安装内容

- 默认安装到当前用户的 `%LOCALAPPDATA%\Programs\LetsChat`，无需管理员权限。
- 创建开始菜单快捷方式；安装时可选择创建桌面快捷方式。
- 在 Windows“已安装的应用”中登记 `LetsChat` 卸载项。
- 包含基于 Rust + Tauri 2 构建的 Windows 桌面客户端、内置 `mls-rs` 端到端加密核心与本地房主服务端 `lan-chat-server.exe`。系统需安装 Microsoft Edge WebView2 Runtime（Windows 11 已自带）。
- 不包含任何初始证书、私钥、数据库、聊天记录、源码或编译器。

客户端的在线账号缓存、本地钥匙与局域网房主数据统一保存在当前用户的：

```text
%LOCALAPPDATA%\DUSK1NG\LetsChat\
```

其中局域网房主首次开房生成的证书、私钥与数据库保存在 `%LOCALAPPDATA%\DUSK1NG\LetsChat\host\`。从老版本（`1.4.3` / `2.0.0` 的 `LAN Chat Online` / `LAN Chat`）覆盖或原地升级时，旧目录数据会自动平滑迁移到统一目录。安装目录本身可安全升级或删除，不会存放用户数据。

## 卸载行为

在 Windows“已安装的应用”中卸载 `LetsChat`，或运行安装目录里的 `unins000.exe`。卸载器只删除程序文件、快捷方式和卸载注册项；**不会静默删除** `%LOCALAPPDATA%\DUSK1NG\LetsChat\` 中的 TLS 私钥、本地钥匙、数据库或聊天记录。

如需完全清除本机数据，请在卸载后确认不再需要它们，再手动删除上述目录。

## 维护者构建

先生成并验证统一运行包，再编译安装器：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-unified-release.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1 -Version 2.0.1
```

安装器使用 Inno Setup 6。若尚未安装，可先执行静态校验：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1 -ValidateOnly
```
