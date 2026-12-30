use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, mpsc as async_mpsc, watch};

use crate::ssh::{HashAlg, HostKeyPolicy, PublicKey, SftpConnection, SftpEntry, SshConnectOptions};

pub(super) enum Job {
    List(String),
    Upload {
        /// Local file, remote path, and whether the user approved replacing it.
        files: Vec<(PathBuf, String, bool)>,
    },
    Download {
        targets: Vec<(String, bool)>,
        directory: PathBuf,
    },
    Remove(Vec<(String, bool)>),
    CreateDirectory(String),
}

impl Job {
    pub(super) fn activity(&self) -> &'static str {
        match self {
            Self::List(_) => "Reading remote folder",
            Self::Upload { .. } => "Uploading",
            Self::Download { .. } => "Downloading",
            Self::Remove(_) => "Deleting",
            Self::CreateDirectory(_) => "Creating folder",
        }
    }
}

pub(super) enum Event {
    Connected,
    ConnectionFailed(String),
    UnverifiedKey(String),
    KeyChanged { expected: String, presented: String },
    Progress { done: usize, total: usize },
    Complete(Result<Output, String>),
}

pub(super) enum Output {
    Listing {
        path: String,
        entries: Vec<SftpEntry>,
    },
    Change(String),
}

struct VerifyHost {
    expected: Option<String>,
    presented: Mutex<Option<String>>,
}

impl HostKeyPolicy for VerifyHost {
    fn check(&self, _host: &str, _port: u16, key: &PublicKey) -> bool {
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let matches = self.expected.as_ref() == Some(&fingerprint);
        if !matches {
            if let Ok(mut presented) = self.presented.lock() {
                *presented = Some(fingerprint);
            }
        }
        matches
    }
}

pub(super) struct Worker {
    commands: async_mpsc::UnboundedSender<Job>,
    pub(super) events: mpsc::Receiver<Event>,
    // Dropping the sender tells the worker to stop.
    _cancel: watch::Sender<()>,
}

/// Remote files that are being written, by server and path. An upload goes on
/// after Disconnect; a second one into the same file would mix the two.
static WRITING: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

struct Writing((String, String));

impl Writing {
    /// None while another upload writes that file.
    fn begin(server: &str, remote: &str) -> Option<Self> {
        let file = (server.to_string(), remote.to_string());
        let mut writing = WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // Not `then_some`: dropping an unused `Writing` would end the other one.
        if writing.insert(file.clone()) { Some(Self(file)) } else { None }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let mut writing = WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        writing.remove(&self.0);
    }
}

/// What an upload needs to know besides its files.
pub(super) struct Uploads {
    /// "host:port"
    pub(super) server: String,
    /// Held while a file is sent. A cancellation waits for it, so that the
    /// server is not left with part of a file.
    pub(super) sending: AsyncMutex<()>,
    pub(super) canceled: watch::Receiver<()>,
}

impl Worker {
    pub(super) fn start(
        ctx: egui::Context,
        host: String,
        port: u16,
        username: String,
        password: String,
        client_id: &str,
        expected_key: Option<String>,
    ) -> Result<Self, String> {
        let (commands, mut jobs) = async_mpsc::unbounded_channel();
        let (out, events) = mpsc::channel();
        let (cancel, mut canceled) = watch::channel(());
        let uploads = Uploads {
            server: format!("{}:{port}", host.to_lowercase()),
            sending: AsyncMutex::new(()),
            canceled: canceled.clone(),
        };
        let host_key = Arc::new(VerifyHost {
            expected: expected_key,
            presented: Mutex::new(None),
        });
        let options = SshConnectOptions::new(
            host,
            port,
            username,
            vec![password],
            client_id,
            host_key.clone(),
        );
        std::thread::Builder::new()
            .name("optivnc-sftp".into())
            .spawn(move || {
                let emit = |event| {
                    let _ = out.send(event);
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                };
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        emit(Event::ConnectionFailed(format!("Could not start SFTP: {error}")));
                        return;
                    }
                };
                runtime.block_on(async {
                    tokio::select! {
                        biased;
                        _ = async {
                            let _ = canceled.changed().await;
                            let _file_done = uploads.sending.lock().await;
                        } => {}
                        _ = async {
                            let client = match tokio::time::timeout(
                                Duration::from_secs(30),
                                SftpConnection::connect(options),
                            ).await {
                                Ok(Ok(client)) => client,
                                result => {
                                    let presented = host_key.presented.lock().ok()
                                        .and_then(|mut key| key.take());
                                    let event = match (presented, &host_key.expected) {
                                        (Some(presented), None) => Event::UnverifiedKey(presented),
                                        (Some(presented), Some(expected)) => Event::KeyChanged {
                                            expected: expected.clone(),
                                            presented,
                                        },
                                        _ => Event::ConnectionFailed(match result {
                                            Ok(Err(err)) => err,
                                            Err(_) => "Timed out connecting to the server.".into(),
                                            Ok(Ok(_)) => unreachable!(),
                                        }),
                                    };
                                    emit(event);
                                    return;
                                }
                            };
                            emit(Event::Connected);
                            while let Some(job) = jobs.recv().await {
                                let result = run(&client, job, &uploads, |done, total| {
                                    emit(Event::Progress { done, total });
                                }).await;
                                emit(Event::Complete(result));
                            }
                        } => {}
                    }
                });
            })
            .map_err(|error| format!("Could not start SFTP: {error}"))?;
        Ok(Self {
            commands,
            events,
            _cancel: cancel,
        })
    }

    /// Stop, but let the file being uploaded finish. The events end when that
    /// is done; an error among them is the upload's.
    pub(super) fn finish(self) -> mpsc::Receiver<Event> {
        self.events
    }

    pub(super) fn send(&self, job: Job) -> bool {
        self.commands.send(job).is_ok()
    }

    /// A worker without a connection: the test feeds its events and reads
    /// the jobs it is sent.
    #[cfg(test)]
    pub(super) fn fake() -> (Self, mpsc::Sender<Event>, async_mpsc::UnboundedReceiver<Job>) {
        let (commands, jobs) = async_mpsc::unbounded_channel();
        let (events_tx, events) = mpsc::channel();
        let (cancel, _) = watch::channel(());
        let worker = Self {
            commands,
            events,
            _cancel: cancel,
        };
        (worker, events_tx, jobs)
    }
}

pub(super) async fn run(
    client: &SftpConnection,
    job: Job,
    uploads: &Uploads,
    progress: impl Fn(usize, usize),
) -> Result<Output, String> {
    let output = match job {
        Job::List(path) => {
            let entries =
                tokio::time::timeout(Duration::from_secs(30), client.files().list_dir(&path))
                    .await
                    .map_err(|_| format!("Timed out reading {path}"))??;
            Output::Listing { path, entries }
        }
        Job::Upload { files } => {
            let total = files.len();
            progress(0, total);
            for (index, (local, remote, replace)) in files.into_iter().enumerate() {
                let _sending = uploads.sending.lock().await;
                if uploads.canceled.has_changed().is_err() {
                    return Ok(Output::Change("Disconnected.".into()));
                }
                let _writing = Writing::begin(&uploads.server, &remote).ok_or_else(|| {
                    format!("{remote} is still being uploaded by another connection. Try again when that is done.")
                })?;
                if replace {
                    client.files().upload_file_streamed(&local, &remote).await?;
                } else {
                    client.files().upload_new_file(&local, &remote).await?;
                }
                progress(index + 1, total);
            }
            Output::Change(format!("Uploaded {total} file(s)."))
        }
        Job::Download { targets, directory } => {
            progress(0, targets.len());
            let summary = client
                .download_many(&targets, &directory, |done| progress(done, targets.len()))
                .await?;
            let mut message = format!("Downloaded {} file(s).", summary.files);
            if let Some(skipped) = summary.skipped_text() {
                message = format!("{message} {skipped}");
            }
            Output::Change(message)
        }
        Job::Remove(targets) => {
            progress(0, targets.len());
            for (index, target) in targets.iter().enumerate() {
                client.remove_many(std::slice::from_ref(target)).await?;
                progress(index + 1, targets.len());
            }
            Output::Change(format!("Deleted {} item(s).", targets.len()))
        }
        Job::CreateDirectory(path) => {
            client.files().create_dir(&path).await?;
            Output::Change(format!("Created {path}."))
        }
    };
    Ok(output)
}
