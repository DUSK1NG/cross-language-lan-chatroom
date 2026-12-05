# LetsChat / LAN Chat Windows 运行包

安装 Microsoft Edge WebView2 Runtime 后，将对应版本的 ZIP 完整解压并运行 `LANChat.exe`。局域网版使用 `LANChat-Desktop-Windows-x64.zip`，在线版（LetsChat）使用 `LANChat-Online-Windows-x64.zip`。

## 在线版（LetsChat）

填写服务端提供的域名和端口，注册用户名、用户代码和密码。登录后点会话列表上的加号，输入对方的用户代码打开私信会话。离线期间收到的私信会在下次登录后送达。在线版数据保存在 `%LocalAppData%\DUSK1NG\LetsChat\`（从旧版 `LAN Chat Online` 升级时会自动平滑迁移）。

## 局域网版

### 作为房主

1. 双击 `LANChat.exe`，选择“创建本地聊天室”。
2. 填写用户名、用户代码和房主密码，点击“启动并连接”。首次启动设置密码，以后启动时使用同一密码。
3. 程序启动随包分发的 `lan-chat-server.exe`，并在首次需要时创建本机 TLS 证书、私钥和数据库。
4. 保持程序运行，房间会出现在成员的“附近聊天室”中。

新的房主数据保存在当前用户的 `%LocalAppData%\DUSK1NG\LAN Chat\host\`，其中 `server-lan.key` 绝不能发送给成员或上传 GitHub。

### 作为成员

1. 双击同一个 `LANChat.exe`，选择“加入局域网聊天室”。
2. 从“附近聊天室”选择房主，填写自己的用户名和用户代码。
3. 首次连接未知房主前，通过可信渠道核对指纹并勾选确认，再点击“确认并加入”。

自动发现不可用时，使用手动连接，填写房主真实 IPv4 和端口 `8888`，再通过“选择公开证书”导入 `server-lan.crt`。跨电脑连接不能使用 `127.0.0.1`。

```powershell
Test-NetConnection <房主IPv4> -Port 8888
```

### 安全

局域网运行包不含任何初始证书、私钥、数据库或聊天记录。局域网版用于可信的本地网络。首次连接必须人工核对证书指纹。
