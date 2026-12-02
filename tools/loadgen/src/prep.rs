//! 场景前置：为群扇出场景建立好友关系并建群。
//!
//! 这些步骤只做一次，属于准备阶段，不计入压测延迟。所有请求都带
//! `command_id`，只认回包里的同一个编号，事件帧（`friends_changed`、
//! `groups_changed`）直接跳过。

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use lan_chat_protocol::{Message, read_message, write_message};
use tokio::{net::TcpStream, time::timeout};
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::session::{Credentials, login_account, open_raw};

/// 一条已登录的准备连接。
pub struct Prep {
    stream: TlsStream<TcpStream>,
    read_timeout: Duration,
}

impl Prep {
    /// 建连并登录。`connect_timeout` 同时用于 TCP 与 TLS。
    pub async fn connect(
        address: std::net::SocketAddr,
        server_name: &str,
        connect_timeout: Duration,
        read_timeout: Duration,
        connector: &TlsConnector,
        credentials: &Credentials,
    ) -> Result<Self> {
        let mut stream = open_raw(address, server_name, connect_timeout, connector).await?;
        login_account(&mut stream, read_timeout, credentials).await?;
        Ok(Self {
            stream,
            read_timeout,
        })
    }

    async fn send(&mut self, message: Message) -> Result<()> {
        write_message(&mut self.stream, &message).await?;
        Ok(())
    }

    /// 发一条命令并等 `command_id` 对得上的回包。`error` 直接当失败。
    async fn request(&mut self, message: Message, command: &str) -> Result<Message> {
        self.send(message).await?;
        let until = tokio::time::Instant::now() + self.read_timeout;
        loop {
            let now = tokio::time::Instant::now();
            ensure!(now < until, "准备请求等待回复超时");
            let reply = timeout(until - now, read_message(&mut self.stream))
                .await
                .map_err(|_| anyhow!("准备请求等待回复超时"))??;
            if reply.command_id != command {
                continue;
            }
            if reply.kind == "error" {
                bail!("服务器拒绝：{}", reply.content);
            }
            return Ok(reply);
        }
    }
}

/// 为 `owner` 与每个 `member` 建立好友关系，然后建群，返回群 ID。
///
/// 好友关系是服务端建群的前置条件：`group_create` 只接受已是好友的成员。
// 前 5 个参数与 `Prep::connect` 一一对应，再拆一层结构体只会把同一组值在调用点展开两次；
// 仓库里 server-rust/src/main.rs 的同类函数也用同一处理方式。
#[allow(clippy::too_many_arguments)]
pub async fn prepare_group(
    address: std::net::SocketAddr,
    server_name: &str,
    connect_timeout: Duration,
    read_timeout: Duration,
    connector: &TlsConnector,
    owner: &Credentials,
    members: &[Credentials],
    name: &str,
) -> Result<String> {
    ensure!(!members.is_empty(), "群扇出至少需要 1 位其他成员");
    ensure!(
        members.len() <= 19,
        "在线群最多 20 人（含群主），当前给了 {} 位成员",
        members.len()
    );

    let mut owner_connection = Prep::connect(
        address,
        server_name,
        connect_timeout,
        read_timeout,
        connector,
        owner,
    )
    .await?;

    for (index, member) in members.iter().enumerate() {
        let command = format!("loadtest-friend-request-{index}");
        owner_connection
            .request(
                Message {
                    kind: "friend_request".into(),
                    command_id: command.clone(),
                    target_user_code: member.user_code.clone(),
                    ..Message::default()
                },
                &command,
            )
            .await
            .with_context(|| format!("向 {} 发起好友申请失败", member.user_code))?;
    }

    for (index, member) in members.iter().enumerate() {
        let mut member_connection = Prep::connect(
            address,
            server_name,
            connect_timeout,
            read_timeout,
            connector,
            member,
        )
        .await
        .with_context(|| format!("以 {} 登录接受好友申请失败", member.user_code))?;
        let command = format!("loadtest-friend-accept-{index}");
        member_connection
            .request(
                Message {
                    kind: "friend_respond".into(),
                    command_id: command.clone(),
                    action: "accept".into(),
                    target_user_code: owner.user_code.clone(),
                    ..Message::default()
                },
                &command,
            )
            .await
            .with_context(|| format!("{} 接受好友申请失败", member.user_code))?;
    }

    let command = "loadtest-group-create".to_owned();
    let reply = owner_connection
        .request(
            Message {
                kind: "group_create".into(),
                command_id: command.clone(),
                room: name.into(),
                users: members
                    .iter()
                    .map(|member| member.user_code.clone())
                    .collect(),
                ..Message::default()
            },
            &command,
        )
        .await
        .context("建群失败")?;
    let group = reply
        .groups
        .first()
        .context("建群回包缺少群信息")?
        .id
        .clone();
    ensure!(!group.is_empty(), "服务端返回了空群 ID");
    Ok(group)
}
