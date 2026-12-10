use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use account_control_core::data_dir::DataDirLock;
use account_control_core::error::CoreError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

const ENDPOINT_FILE: &str = ".desktop-activation";
const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(15);
const IO_TIMEOUT: Duration = Duration::from_millis(250);
const RETRY_INTERVAL: Duration = Duration::from_millis(50);
const ACK: &[u8] = b"account-control-activated";

pub enum DesktopLaunch {
    Primary(DataDirLock, ActivationListener),
    Activated,
}

impl DesktopLaunch {
    pub fn claim(data_dir: &Path) -> Result<Self, CoreError> {
        let deadline = Instant::now() + ACTIVATION_TIMEOUT;
        loop {
            if let Some(lock) = DataDirLock::try_acquire(data_dir)? {
                let listener = ActivationListener::bind(&lock)?;
                return Ok(Self::Primary(lock, listener));
            }
            if matches!(request_activation(data_dir), Ok(true)) {
                return Ok(Self::Activated);
            }
            if Instant::now() >= deadline {
                return Err(CoreError::Conflict(format!(
                    "数据目录正在由另一实例使用，未能唤起桌面窗口：{}",
                    data_dir.display()
                )));
            }
            std::thread::sleep(RETRY_INTERVAL);
        }
    }
}

pub struct ActivationListener {
    listener: TcpListener,
    key: [u8; 16],
}

impl ActivationListener {
    fn bind(lock: &DataDirLock) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let key = *Uuid::new_v4().as_bytes();
        let mut endpoint = [0; 18];
        endpoint[..2].copy_from_slice(&port.to_be_bytes());
        endpoint[2..].copy_from_slice(&key);
        fs::write(lock.path().join(ENDPOINT_FILE), endpoint)?;
        Ok(Self { listener, key })
    }

    pub async fn serve(self, mut activate: impl FnMut() -> bool) -> io::Result<()> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        loop {
            let (mut connection, _) = listener.accept().await?;
            let _ = tokio::time::timeout(IO_TIMEOUT, async {
                let mut key = [0; 16];
                connection.read_exact(&mut key).await?;
                if key == self.key && activate() {
                    connection.write_all(ACK).await?;
                }
                Ok::<_, io::Error>(())
            })
            .await;
        }
    }
}

fn request_activation(data_dir: &Path) -> io::Result<bool> {
    let mut endpoint = [0; 18];
    File::open(data_dir.join(ENDPOINT_FILE))?.read_exact(&mut endpoint)?;
    let port = u16::from_be_bytes([endpoint[0], endpoint[1]]);
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut connection = TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
    connection.set_write_timeout(Some(IO_TIMEOUT))?;
    connection.set_read_timeout(Some(IO_TIMEOUT))?;
    connection.write_all(&endpoint[2..])?;
    let mut response = [0; ACK.len()];
    connection.read_exact(&mut response)?;
    Ok(response.as_slice() == ACK)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tempfile::TempDir;

    use super::DesktopLaunch;

    #[tokio::test]
    async fn same_directory_relaunch_signals_original_instance() {
        let dir = TempDir::new().unwrap();
        let DesktopLaunch::Primary(_lock, listener) = DesktopLaunch::claim(dir.path()).unwrap()
        else {
            panic!("a fresh directory should start the primary instance");
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let activation_calls = calls.clone();
        let listener_task = tokio::spawn(listener.serve(move || {
            activation_calls.fetch_add(1, Ordering::Relaxed);
            true
        }));
        let same_dir = dir.path().join(".");
        let duplicate = tokio::task::spawn_blocking(move || DesktopLaunch::claim(&same_dir))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(duplicate, DesktopLaunch::Activated));
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        let other_dir = dir.path().join("other");
        assert!(matches!(
            DesktopLaunch::claim(&other_dir).unwrap(),
            DesktopLaunch::Primary(..)
        ));
        listener_task.abort();
        let _ = listener_task.await;
    }
}
