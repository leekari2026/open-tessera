//! SSH 隧道。
//!
//! 建立 SSH 连接后在本机监听一个临时端口，把每条本地 TCP 连接通过
//! `direct-tcpip` 转发到数据库地址；驱动只看到 `127.0.0.1:<port>`。

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use russh::client::{self, Config, Handle};
use russh::keys::known_hosts::{check_known_hosts_path, learn_known_hosts_path};
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg, PublicKey};
use russh::ChannelMsg;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use tessera_core::{ConnectionProfile, TesseraError, Result};

struct Client {
    host: String,
    port: u16,
}

/// 用户的 known_hosts 路径（`~/.ssh/known_hosts`）。
///
/// Windows 也优先用 OpenSSH 的习惯路径；russh 自带的 Windows 默认路径
/// 是 `~/ssh/known_hosts`（没有点），读不到用户已有的记录。
fn known_hosts_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(std::path::PathBuf::from(home).join(".ssh").join("known_hosts"))
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        use russh::keys::Error as KeyError;
        let Some(path) = known_hosts_path() else {
            // 取不到用户目录时只能沿用旧行为，不能因此让连接不可用。
            return Ok(true);
        };
        match check_known_hosts_path(&self.host, self.port, key, &path) {
            Ok(true) => Ok(true),
            // 首次连接：按 TOFU 记录主机密钥，之后指纹变化会被拒绝。
            Ok(false) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = learn_known_hosts_path(&self.host, self.port, key, &path);
                Ok(true)
            }
            Err(KeyError::KeyChanged { line }) => {
                // 已知主机的密钥变了：可能是中间人，拒绝连接。
                eprintln!(
                    "SSH 主机密钥与 known_hosts 第 {line} 行不一致，拒绝连接 {}:{}",
                    self.host, self.port
                );
                Ok(false)
            }
            Err(_) => Ok(true),
        }
    }
}

#[derive(Clone)]
struct SshConfig {
    host: String,
    port: u16,
    user: String,
    auth: String,
    password: String,
    key_path: String,
    passphrase: String,
}

impl SshConfig {
    fn from_profile(profile: &ConnectionProfile) -> Self {
        Self {
            host: if profile.ssh_host.trim().is_empty() {
                profile.host.clone()
            } else {
                profile.ssh_host.clone()
            },
            port: if profile.ssh_port == 0 {
                22
            } else {
                profile.ssh_port
            },
            user: profile.ssh_user.clone(),
            auth: if profile.ssh_auth.is_empty() {
                String::from("password")
            } else {
                profile.ssh_auth.clone()
            },
            password: profile.ssh_password(),
            key_path: profile.ssh_key_path.clone(),
            passphrase: profile.ssh_passphrase(),
        }
    }
}

pub struct SshTunnel {
    local_port: u16,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    join: Option<thread::JoinHandle<()>>,
}

impl SshTunnel {
    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 如果 profile 启用了 SSH，启动隧道并返回重写后的数据库地址。
pub fn prepare(profile: &ConnectionProfile) -> Result<(String, u16, Option<SshTunnel>)> {
    if !profile.use_ssh {
        return Ok((profile.host.clone(), profile.port, None));
    }
    let config = SshConfig::from_profile(profile);
    let target_host = profile.host.clone();
    let target_port = profile.port;
    let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<u16, String>>();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let join = thread::Builder::new()
        .name(String::from("tessera-ssh"))
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("创建 SSH 运行时失败: {err}")));
                    return;
                }
            };
            runtime.block_on(async move {
                let session = match connect_session(&config).await {
                    Ok(session) => session,
                    Err(message) => {
                        let _ = ready_tx.send(Err(message));
                        return;
                    }
                };
                let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
                    Ok(listener) => listener,
                    Err(err) => {
                        let _ =
                            ready_tx.send(Err(format!("SSH 本地端口监听失败: {err}")));
                        return;
                    }
                };
                let port = listener.local_addr().map(|addr| addr.port()).unwrap_or(0);
                let _ = ready_tx.send(Ok(port));
                tokio::select! {
                    _ = shutdown_rx => {}
                    _ = accept_loop(listener, session, target_host, target_port) => {}
                }
            });
        })
        .map_err(|err| TesseraError::Connection(err.to_string()))?;

    match ready_rx.recv_timeout(Duration::from_secs(25)) {
        Ok(Ok(port)) => Ok((
            String::from("127.0.0.1"),
            port,
            Some(SshTunnel {
                local_port: port,
                shutdown: Some(shutdown_tx),
                join: Some(join),
            }),
        )),
        Ok(Err(message)) => {
            let _ = join.join();
            Err(TesseraError::Connection(message))
        }
        Err(RecvTimeoutError::Timeout) => {
            let _ = shutdown_tx.send(());
            let _ = join.join();
            Err(TesseraError::Connection(String::from("SSH 连接超时")))
        }
        Err(RecvTimeoutError::Disconnected) => {
            let _ = join.join();
            Err(TesseraError::Connection(String::from("SSH 连接中断")))
        }
    }
}

async fn connect_session(
    config: &SshConfig,
) -> std::result::Result<Arc<Handle<Client>>, String> {
    let ssh_config = Arc::new(Config {
        nodelay: true,
        ..Default::default()
    });
    let mut session = tokio::time::timeout(
        Duration::from_secs(15),
        client::connect(
            ssh_config,
            (config.host.as_str(), config.port),
            Client {
                host: config.host.clone(),
                port: config.port,
            },
        ),
    )
    .await
    .map_err(|_| String::from("SSH 连接超时"))?
    .map_err(|err| format!("SSH 连接失败: {err}"))?;

    let result = match config.auth.as_str() {
        "publickey" => authenticate_key(&mut session, config).await,
        "password_publickey" => match authenticate_key(&mut session, config).await {
            Ok(()) => Ok(()),
            Err(_) => authenticate_password(&mut session, config).await,
        },
        _ => authenticate_password(&mut session, config).await,
    };
    result?;
    Ok(Arc::new(session))
}

async fn authenticate_password(
    session: &mut Handle<Client>,
    config: &SshConfig,
) -> std::result::Result<(), String> {
    if config.password.is_empty() {
        return Err(String::from("SSH 密码为空"));
    }
    let result = session
        .authenticate_password(config.user.clone(), config.password.clone())
        .await
        .map_err(|err| format!("SSH 密码认证失败: {err}"))?;
    if result.success() {
        Ok(())
    } else {
        Err(String::from("SSH 密码认证失败"))
    }
}

async fn authenticate_key(
    session: &mut Handle<Client>,
    config: &SshConfig,
) -> std::result::Result<(), String> {
    if config.key_path.is_empty() {
        return Err(String::from("SSH 私钥路径为空"));
    }
    let key = load_secret_key(
        Path::new(&config.key_path),
        if config.passphrase.is_empty() {
            None
        } else {
            Some(config.passphrase.as_str())
        },
    )
    .map_err(|err| format!("读取 SSH 私钥失败: {err}"))?;
    let hash = session
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();
    let result = session
        .authenticate_publickey(
            config.user.clone(),
            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
        )
        .await
        .map_err(|err| format!("SSH 公钥认证失败: {err}"))?;
    if result.success() {
        Ok(())
    } else {
        Err(String::from("SSH 公钥认证失败"))
    }
}

async fn accept_loop(
    listener: TcpListener,
    session: Arc<Handle<Client>>,
    target_host: String,
    target_port: u16,
) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let session = Arc::clone(&session);
                let host = target_host.clone();
                tokio::spawn(async move {
                    if let Err(err) = forward(session, stream, host, target_port).await {
                        eprintln!("[ssh] 转发失败: {err}");
                    }
                });
            }
            Err(_) => return,
        }
    }
}

async fn forward(
    session: Arc<Handle<Client>>,
    mut stream: TcpStream,
    target_host: String,
    target_port: u16,
) -> std::result::Result<(), String> {
    let mut channel = session
        .channel_open_direct_tcpip(
            target_host,
            u32::from(target_port),
            String::from("127.0.0.1"),
            0,
        )
        .await
        .map_err(|err| format!("SSH 转发通道打开失败: {err}"))?;

    let mut buffer = vec![0u8; 65536];
    let mut stream_closed = false;
    loop {
        tokio::select! {
            read = stream.read(&mut buffer), if !stream_closed => {
                match read {
                    Ok(0) => {
                        stream_closed = true;
                        let _ = channel.eof().await;
                    }
                    Ok(size) => {
                        if channel.data(&buffer[..size]).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            message = channel.wait() => {
                match message {
                    Some(ChannelMsg::Data { data }) => {
                        if stream.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                        if !stream_closed {
                            let _ = channel.eof().await;
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}
