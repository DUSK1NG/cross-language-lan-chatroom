//! 调试用：连续跑多次 TLS 握手并打印每轮结果。
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let cert = args.next().expect("cert");
    let addr: SocketAddr = args.next().expect("addr").parse()?;
    let rounds: usize = args.next().unwrap_or_else(|| "10".into()).parse()?;
    let config = lan_chat_loadgen::client_config(lan_chat_loadgen::load_client_config(
        std::path::Path::new(&cert),
    )?);
    println!("target {addr}, {rounds} rounds");
    let mut ok = 0;
    for round in 0..rounds {
        let socket = tokio::net::TcpStream::connect(addr).await?;
        let name = lan_chat_loadgen::server_name("localhost")?;
        match config.clone().connect(name, socket).await {
            Ok(_stream) => {
                ok += 1;
                println!("{round}: ok");
            }
            Err(error) => {
                println!("{round}: err: {error}");
                let mut source = std::error::Error::source(&error);
                while let Some(cause) = source {
                    println!("    cause: {cause}");
                    source = cause.source();
                }
            }
        }
    }
    println!("ok {ok}/{rounds}");
    Ok(())
}
