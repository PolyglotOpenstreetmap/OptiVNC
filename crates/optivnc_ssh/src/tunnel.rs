use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::SshSession;

/// A local TCP listener whose every connection is carried over the SSH
/// session to `remote_host:remote_port` (a `direct-tcpip` channel — the
/// equivalent of `ssh -L`).
///
/// The forward runs as tasks on the Tokio runtime that was current when
/// [`PortForward::start`] was called, so that runtime must stay alive for as
/// long as the forward should. Stopping (or dropping) the handle closes the
/// listener and all in-flight connections. The forward keeps the session
/// alive through an `Arc`.
pub struct PortForward {
    local_addr: SocketAddr,
    accept_task: JoinHandle<()>,
}

/// Retry until a connection is accepted: running out of file descriptors, for
/// example, passes. The growing pause keeps a lasting error cheap.
async fn accept_patiently<T, F>(mut accept: impl FnMut() -> F) -> T
where
    F: Future<Output = std::io::Result<T>>,
{
    let mut pause = Duration::from_millis(50);
    loop {
        match accept().await {
            Ok(accepted) => return accepted,
            Err(_) => tokio::time::sleep(pause).await,
        }
        pause = (pause * 2).min(Duration::from_secs(1));
    }
}

impl PortForward {
    /// Bind `bind_host:bind_port` (port 0 picks a free one; see
    /// [`Self::local_addr`]) and start forwarding to the remote target.
    pub async fn start(
        session: Arc<SshSession>,
        bind_host: &str,
        bind_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind((bind_host, bind_port))
            .await
            .map_err(|e| format!("Cannot listen on {}:{}: {}", bind_host, bind_port, e))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("Cannot read listen address: {}", e))?;
        let remote_host = remote_host.to_string();
        let accept_task = tokio::spawn(async move {
            // Per-connection tasks are tracked so stop() can end them too.
            let mut conns: tokio::task::JoinSet<()> = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    (mut sock, peer) = accept_patiently(|| listener.accept()) => {
                        let session = session.clone();
                        let remote_host = remote_host.clone();
                        conns.spawn(async move {
                            let chan = session
                                .handle
                                .channel_open_direct_tcpip(
                                    remote_host,
                                    u32::from(remote_port),
                                    peer.ip().to_string(),
                                    u32::from(peer.port()),
                                )
                                .await;
                            let Ok(chan) = chan else { return };
                            let mut stream = chan.into_stream();
                            let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
                        });
                    }
                    // Reap finished connections so the set doesn't grow.
                    Some(_) = conns.join_next(), if !conns.is_empty() => {}
                }
            }
            // JoinSet drop aborts remaining connections.
        });
        Ok(Self {
            local_addr,
            accept_task,
        })
    }

    /// The address actually bound (useful with port 0).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn is_running(&self) -> bool {
        !self.accept_task.is_finished()
    }

    /// Stop listening and drop all forwarded connections.
    pub fn stop(self) {
        // Drop does the work.
        drop(self);
    }
}

impl Drop for PortForward {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_lasting_accept_error_is_not_retried_in_a_rush() {
        let mut tries = 0;
        let failing = accept_patiently(|| {
            tries += 1;
            std::future::ready(Err::<(), _>(std::io::Error::other("broken")))
        });
        let waited = tokio::time::timeout(Duration::from_secs(60), failing).await;
        assert!(waited.is_err());
        assert!((10..80).contains(&tries), "{tries}");
    }
}
