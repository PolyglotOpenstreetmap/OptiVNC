use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use cap_std::{ambient_authority, fs::Dir};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf, SeekFrom};
use tokio::sync::watch;

use super::{SshConnectOptions, SshKey, SshSession};

/// One directory entry as reported by the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Unix epoch seconds, when the server reports them.
    pub mtime: Option<u32>,
    pub atime: Option<u32>,
}

/// An open SFTP subsystem on an [`SshSession`].
pub struct Sftp {
    inner: SftpSession,
    /// Ends with the stream beneath the session.
    open: watch::Receiver<()>,
}

/// Tells when the server's side of the SFTP stream has ended. The library
/// then leaves whoever waits for the answer to a write waiting for ever.
struct WatchedReader<R> {
    reader: R,
    open: Option<watch::Sender<()>>,
}

impl<R: AsyncRead + Unpin> AsyncRead for WatchedReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.reader).poll_read(cx, buf);
        if read.is_ready() && buf.filled().len() == before {
            self.open = None;
        }
        read
    }
}

/// An SFTP client that owns both the subsystem and the SSH connection beneath it.
/// Use and drop it on the Tokio runtime it was connected on.
pub struct SftpConnection {
    // Drop the SFTP channel before its underlying SSH session.
    files: Sftp,
    ssh: SshSession,
}

/// The outcome of a successful batch download.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadSummary {
    /// Includes files inside the downloaded directory trees.
    pub files: usize,
    /// Number of directories in the original selection.
    pub directories: usize,
    /// What could not be saved, while the rest was.
    pub skipped: Vec<SkippedDownload>,
}

/// A remote item left out of a download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedDownload {
    pub path: String,
    pub reason: &'static str,
}

/// The outcome of [`Sftp::fetch_tree`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeDownload {
    /// Number of files written.
    pub files: usize,
    /// The newest modification time (epoch seconds) among the files asked for.
    pub newest_mtime: Option<u32>,
    pub skipped: Vec<SkippedDownload>,
}

impl DownloadSummary {
    /// A short text for the user about what was skipped, if anything was.
    pub fn skipped_text(&self) -> Option<String> {
        const SHOWN: usize = 3;
        if self.skipped.is_empty() {
            return None;
        }
        let shown: Vec<String> = self
            .skipped
            .iter()
            .take(SHOWN)
            .map(|item| {
                let path = item.path.replace(char::is_control, "\u{fffd}");
                format!("{path} ({})", item.reason)
            })
            .collect();
        let more = match self.skipped.len().saturating_sub(SHOWN) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        Some(format!("Skipped {}: {}{more}.", self.skipped.len(), shown.join(", ")))
    }
}

/// How much of a file to ask for at once; every piece is a round trip.
const DOWNLOAD_PIECE: usize = 128 * 1024;

const BAD_NAME: &str = "name not allowed";
const NAME_CLASH: &str = "same local name as another item";
const FOLDER_LINK: &str = "link to a folder";
const BROKEN_LINK: &str = "broken link";
const NOT_REGULAR: &str = "not a regular file";

impl SftpConnection {
    /// Authenticate and start SFTP on a single SSH connection.
    /// The caller sets the host key policy through the supplied options.
    pub async fn connect(options: SshConnectOptions) -> Result<Self, String> {
        let ssh = SshSession::connect(options).await?;
        let files = ssh.open_sftp().await?;
        Ok(Self { files, ssh })
    }

    /// The password accepted by the server, for the caller's credential store.
    pub fn working_password(&self) -> &str {
        self.ssh.working_password()
    }

    pub fn files(&self) -> &Sftp {
        &self.files
    }

    /// Ask the server to close the SFTP channel and SSH connection.
    pub async fn disconnect(self) -> Result<(), String> {
        let channel_result = self.files.inner.close().await;
        let session_result = self
            .ssh
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "")
            .await;
        channel_result.map_err(|error| format!("SFTP close failed: {error}"))?;
        session_result.map_err(|error| format!("SSH disconnect failed: {error}"))
    }

    /// See [`Sftp::download_many`].
    pub async fn download_many(
        &self,
        targets: &[(String, bool)],
        local_dir: &Path,
        progress: impl Fn(usize),
    ) -> Result<DownloadSummary, String> {
        self.files.download_many(targets, local_dir, progress).await
    }

    /// Remove a selection of remote files and empty directories.
    /// Stops at the first failure. Items removed before the failure stay removed.
    pub async fn remove_many(&self, targets: &[(String, bool)]) -> Result<usize, String> {
        for (path, is_dir) in targets {
            if *is_dir {
                self.files.remove_dir(path).await?;
            } else {
                self.files.remove_file(path).await?;
            }
        }
        Ok(targets.len())
    }
}

impl SshSession {
    /// Open the `sftp` subsystem on a fresh channel of this session.
    pub async fn open_sftp(&self) -> Result<Sftp, String> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| format!("Channel open failed: {}", e))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| format!("SFTP subsystem request failed: {}", e))?;
        Sftp::start(channel.into_stream()).await
    }
}

/// Local (mtime, atime) of a file as epoch seconds; atime falls back to mtime.
pub fn local_file_times(path: &Path) -> (Option<u32>, Option<u32>) {
    let epoch = |t: std::io::Result<std::time::SystemTime>| -> Option<u32> {
        t.ok()
            .and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as u32)
    };
    let meta = std::fs::metadata(path).ok();
    let mtime = meta.as_ref().and_then(|m| epoch(m.modified()));
    let atime = meta.as_ref().and_then(|m| epoch(m.accessed())).or(mtime);
    (mtime, atime)
}

/// Stamp a freshly downloaded local file with the remote's Unix-epoch mtime/atime
/// (seconds) so transfers preserve the device's timestamps. Best-effort: a clock
/// or permission failure here must never fail the transfer itself. When only
/// `mtime` is known it is used for both times; when `mtime` is absent, nothing is
/// changed (leaving the OS's write time).
pub fn set_local_file_times(local: &Path, mtime: Option<u32>, atime: Option<u32>) {
    if mtime.is_some() {
        // Times require a writable handle; opening without truncate keeps the content.
        if let Ok(file) = std::fs::File::options().write(true).open(local) {
            set_file_times(&file, mtime, atime);
        }
    }
}

fn set_file_times(file: &std::fs::File, mtime: Option<u32>, atime: Option<u32>) {
    use std::time::{Duration, UNIX_EPOCH};
    let Some(m) = mtime else {
        return;
    };
    let modified = UNIX_EPOCH + Duration::from_secs(u64::from(m));
    let accessed = UNIX_EPOCH + Duration::from_secs(u64::from(atime.unwrap_or(m)));
    let times = std::fs::FileTimes::new()
        .set_modified(modified)
        .set_accessed(accessed);
    let _ = file.set_times(times);
}

/// A name from the server must never steer the local path (separators, `..`,
/// drive letters or absolute paths).
fn unsafe_remote_name(name: &str) -> bool {
    name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':'])
}

/// Tells which local names in one directory an earlier item of the same
/// download took. The disk decides whether two names are the same file, as
/// it may ignore case.
struct LocalNames {
    /// The names that existed before the download, with the name the disk
    /// lists for them if that is known.
    existed: HashMap<String, Option<String>>,
    /// Listed names replaced or filled by this download.
    claimed: HashSet<String>,
}

impl LocalNames {
    fn read(directory: &Dir, names: impl Iterator<Item = String>) -> std::io::Result<Self> {
        let mut listed = HashSet::new();
        for entry in directory.entries()? {
            listed.insert(entry?.file_name().to_string_lossy().into_owned());
        }
        Ok(Self::new(&listed, names, |name| {
            directory.symlink_metadata(name).is_ok()
        }))
    }

    fn new(
        listed: &HashSet<String>,
        names: impl Iterator<Item = String>,
        exists: impl Fn(&str) -> bool,
    ) -> Self {
        let fold = |name: &str| name.to_uppercase().to_lowercase();
        let mut existed = HashMap::new();
        if !listed.is_empty() {
            let folded: HashMap<String, &String> = listed.iter().map(|n| (fold(n), n)).collect();
            for name in names.filter(|name| !unsafe_remote_name(name)) {
                if listed.contains(&name) {
                    existed.insert(name.clone(), Some(name));
                } else if exists(&name) {
                    let entry = folded.get(&fold(&name)).map(|entry| entry.to_string());
                    existed.insert(name, entry);
                }
            }
        }
        Self {
            existed,
            claimed: HashSet::new(),
        }
    }

    fn taken(&self, directory: &Dir, name: &str) -> bool {
        self.taken_if(name, |name| directory.symlink_metadata(name).is_ok())
    }

    fn taken_if(&self, name: &str, exists: impl Fn(&str) -> bool) -> bool {
        match self.existed.get(name) {
            // It appeared since.
            None => exists(name),
            Some(Some(entry)) => self.claimed.contains(entry),
            // Exists under an unknown name, perhaps one just written.
            Some(None) => true,
        }
    }

    fn claim(&mut self, name: &str) {
        if let Some(Some(entry)) = self.existed.get(name) {
            self.claimed.insert(entry.clone());
        }
    }
}

fn create_local_dir(destination: &Dir, path: &Path) -> Result<(), String> {
    if destination.symlink_metadata(path).is_ok_and(|metadata| !metadata.is_dir()) {
        return Err(format!("Download destination is not a directory: {}", path.display()));
    }
    destination.create_dir_all(path)
        .map_err(|e| format!("Cannot create {}: {e}", path.display()))
}

const TYPE_BITS: u32 = 0o170000;
const DIRECTORY: u32 = 0o040000;
const REGULAR: u32 = 0o100000;

/// The file type bits, or 0 if the server does not report them.
fn type_bits(attributes: &FileAttributes) -> u32 {
    attributes.permissions.unwrap_or(0) & TYPE_BITS
}

/// Refuse devices, pipes and directories: reading them may never end.
fn check_regular(remote: &str, attributes: Option<&FileAttributes>) -> Result<(), String> {
    match attributes.map_or(0, type_bits) {
        0 | REGULAR => Ok(()),
        _ => Err(format!("Cannot download {remote}: {NOT_REGULAR}")),
    }
}

/// Open a local file for uploading. Anything but a file is refused before
/// something is created on the server.
async fn open_upload(local: &Path) -> Result<tokio::fs::File, String> {
    let error = |e| format!("Cannot read local file: {e}");
    if !tokio::fs::metadata(local).await.map_err(error)?.is_file() {
        return Err(format!("Not a local file: {}", local.display()));
    }
    tokio::fs::File::open(local).await.map_err(error)
}

/// Give the still-empty replacement the existing file's group, owner (when
/// allowed), mode (no setuid/setgid) and POSIX ACL. Whatever can't be carried
/// over narrows the access of others rather than widening it.
#[cfg(unix)]
fn keep_access(
    existing: &cap_std::fs::Metadata,
    destination: &Dir,
    name: &OsStr,
    replacement: &std::fs::File,
) -> std::io::Result<()> {
    use cap_std::fs::MetadataExt;
    use std::os::unix::fs::{PermissionsExt, fchown};
    use xattr::FileExt;
    const ACL: &str = "system.posix_acl_access";

    let group_kept = fchown(replacement, Some(existing.uid()), Some(existing.gid())).is_ok()
        || fchown(replacement, None, Some(existing.gid())).is_ok();
    // Drop anything inherited from the directory's default ACL.
    let _ = replacement.remove_xattr(ACL);
    let acl = match destination.open(name).map(|file| file.into_std().get_xattr(ACL)) {
        Ok(Ok(acl)) => Some(acl),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::Unsupported => Some(None),
        // Unreadable, so an ACL can't be ruled out.
        _ => None,
    };
    let (mode, acl) = access_to_keep(existing.mode() & 0o777, group_kept, acl);
    replacement.set_permissions(std::fs::Permissions::from_mode(mode))?;
    if let Some(acl) = acl {
        // This also sets the mode. If it fails, only the owner has access.
        let _ = replacement.set_xattr(ACL, &acl);
    }
    Ok(())
}

/// The mode to set, and then the ACL if there is one. `acl` is `None` if it
/// could not be read. Where the ACL is lost or still to be set, the mode is for
/// the owner alone: the ACL may deny people whom the other bits let in.
#[cfg(unix)]
fn access_to_keep(
    mode: u32,
    group_kept: bool,
    acl: Option<Option<Vec<u8>>>,
) -> (u32, Option<Vec<u8>>) {
    let owner_only = mode & 0o700;
    match acl {
        None => (owner_only, None),
        Some(None) if group_kept => (mode, None),
        // Members of the lost group now count as others.
        Some(None) => (owner_only | (mode & (mode >> 3) & 0o007), None),
        Some(Some(acl)) if group_kept => (owner_only, Some(acl)),
        Some(Some(acl)) => (owner_only, acl_without_group(acl)),
    }
}

/// The ACL for a file whose group could not be kept: nothing for its new
/// group, and no more for others than the old group had. `None` if the ACL is
/// not understood.
#[cfg(unix)]
fn acl_without_group(mut acl: Vec<u8>) -> Option<Vec<u8>> {
    // A version, then per entry a tag, permissions (both 16 bits) and an id.
    const VERSION: [u8; 4] = [2, 0, 0, 0];
    const GROUP: u16 = 0x04;
    const MASK: u16 = 0x10;
    const OTHERS: u16 = 0x20;
    let entries = acl.strip_prefix(&VERSION)?;
    if entries.len() % 8 != 0 {
        return None;
    }
    let permissions = |tag: u16| {
        let entry = entries.as_chunks::<8>().0.iter().find(|e| e[..2] == tag.to_le_bytes())?;
        Some(u16::from_le_bytes([entry[2], entry[3]]))
    };
    let group = permissions(GROUP)? & permissions(MASK).unwrap_or(0o7);
    let others = permissions(OTHERS)? & group;
    for entry in acl[VERSION.len()..].as_chunks_mut::<8>().0 {
        match u16::from_le_bytes([entry[0], entry[1]]) {
            GROUP => entry[2..4].fill(0),
            OTHERS => entry[2..4].copy_from_slice(&others.to_le_bytes()),
            _ => {}
        }
    }
    Some(acl)
}

fn download_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Where OpenSSH looks for a user's keys, relative to the home folder SFTP
/// starts in.
const SSH_FOLDER: &str = ".ssh";
const AUTHORIZED_KEYS: &str = ".ssh/authorized_keys";

/// The key in a line of `authorized_keys`, without its type, options and
/// comment. A certificate authority's key does not log in itself, so it is
/// not one.
fn authorized_key(line: &str) -> Option<&str> {
    let is_type = |word: &str| {
        ["ssh-", "ecdsa-", "sk-"]
            .iter()
            .any(|start| word.starts_with(start))
    };
    let mut line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    if !is_type(line) {
        // Options end at the first space outside quotes.
        let (mut quoted, mut escaped) = (false, false);
        let mut unquoted = String::new();
        let end = line.find(|c: char| {
            let ends = c.is_whitespace() && !quoted;
            quoted ^= c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            if !quoted && !ends {
                unquoted.push(c);
            }
            ends
        })?;
        if unquoted.split(',').any(|o| o.eq_ignore_ascii_case("cert-authority")) {
            return None;
        }
        line = line[end..].trim_start();
    }
    let mut words = line.split_whitespace();
    words.next().filter(|word| is_type(word))?;
    words.next()
}

/// What went wrong, in words that make sense to a user: the library only says
/// "Timeout" when no answer came.
fn reason(error: impl Display) -> String {
    match error.to_string() {
        error if error == "Timeout" => "the server did not answer in time".into(),
        error => error,
    }
}

impl Sftp {
    async fn start(
        stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    ) -> Result<Self, String> {
        let config = russh_sftp::client::Config {
            // Enough for `DOWNLOAD_PIECE` bytes on a slow link.
            request_timeout_secs: 30,
            ..Default::default()
        };
        let (sender, open) = watch::channel(());
        let (reader, writer) = tokio::io::split(stream);
        let reader = WatchedReader {
            reader,
            open: Some(sender),
        };
        let inner = SftpSession::new_with_config(tokio::io::join(reader, writer), config)
            .await
            .map_err(|e| format!("SFTP session init failed: {}", e))?;
        Ok(Self { inner, open })
    }

    /// Do `work`, but give up as soon as the connection is lost.
    async fn while_open<T, E: Display>(
        &self,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T, String> {
        let mut open = self.open.clone();
        let done = tokio::select! {
            biased;
            done = work => done.map_err(reason),
            _ = open.changed() => Err(String::new()),
        };
        // Also when `work` noticed it first and says so in other words.
        done.map_err(|e| match self.open.has_changed() {
            Ok(_) => e,
            Err(_) => "Connection lost".into(),
        })
    }

    /// Allow `key` to log in to this account by adding it to
    /// `authorized_keys`. Keys already there are kept. Returns whether the
    /// key had to be added.
    ///
    /// The server may read its keys from elsewhere, so log in with the key to
    /// find out whether it works.
    pub async fn install_key(&self, key: &SshKey) -> Result<bool, String> {
        let line = key.public_line()?;
        let blob = line.split(' ').nth(1).unwrap_or(&line);
        let error = |e| format!("Cannot install the key in {AUTHORIZED_KEYS}: {}", reason(e));
        let exists = |path| async move { self.inner.try_exists(path).await.map_err(error) };

        if !exists(SSH_FOLDER).await? {
            self.inner.create_dir(SSH_FOLDER).await.map_err(error)?;
            self.set_mode(SSH_FOLDER, 0o700).await.map_err(error)?;
        }
        let created = !exists(AUTHORIZED_KEYS).await?;
        let before = if created {
            Vec::new()
        } else {
            self.inner.read(AUTHORIZED_KEYS).await.map_err(error)?
        };
        let holds_key = |file: &[u8]| {
            String::from_utf8_lossy(file)
                .lines()
                .any(|l| authorized_key(l) == Some(blob))
        };
        let present = holds_key(&before);
        if !present {
            // Only append: whatever goes wrong, the keys already there stay as
            // they are, also those another connection adds meanwhile. The
            // position is for servers that ignore the flag.
            let mut file = self
                .inner
                .open_with_flags(AUTHORIZED_KEYS, OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::APPEND)
                .await
                .map_err(error)?;
            if created {
                self.set_mode(AUTHORIZED_KEYS, 0o600).await.map_err(error)?;
            }
            let gap = if before.is_empty() || before.ends_with(b"\n") {
                ""
            } else {
                "\n"
            };
            let added = format!("{gap}{line}\n");
            let written = async {
                file.seek(SeekFrom::Start(before.len() as u64)).await?;
                file.write_all(added.as_bytes()).await?;
                file.flush().await?;
                file.shutdown().await
            };
            self.while_open(written)
                .await
                .map_err(|e| format!("Cannot write {AUTHORIZED_KEYS}: {e}"))?;
            let after = self.inner.read(AUTHORIZED_KEYS).await.map_err(error)?;
            if !after.starts_with(&before) || !holds_key(&after) {
                return Err(format!(
                    "{AUTHORIZED_KEYS} is not as expected after adding the key. Check the file"
                ));
            }
        }
        // OpenSSH ignores the file if others may change it.
        for path in [SSH_FOLDER, AUTHORIZED_KEYS] {
            let mode = self.inner.metadata(path).await.map_err(error)?.permissions;
            if let Some(mode) = mode.filter(|mode| mode & 0o022 != 0) {
                self.set_mode(path, mode & 0o7755).await.map_err(error)?;
            }
        }
        Ok(!present)
    }

    async fn set_mode(
        &self,
        path: &str,
        mode: u32,
    ) -> Result<(), russh_sftp::client::error::Error> {
        let mut attributes = russh_sftp::protocol::FileAttributes::empty();
        attributes.permissions = Some(mode);
        self.inner.set_metadata(path, attributes).await
    }

    /// List a directory: directories first, then names case-insensitively.
    /// Everything the server reports is returned (no filtering).
    pub async fn list_dir(&self, path: &str) -> Result<Vec<SftpEntry>, String> {
        let entries = self
            .inner
            .read_dir(path)
            .await
            .map_err(|e| format!("Cannot list {}: {}", path, reason(e)))?;
        let mut files: Vec<SftpEntry> = entries
            .into_iter()
            .map(|e| SftpEntry {
                name: e.file_name(),
                size: e.metadata().size.unwrap_or(0),
                is_dir: e.file_type().is_dir(),
                mtime: e.metadata().mtime,
                atime: e.metadata().atime,
            })
            .collect();
        files.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(files)
    }

    /// Create/overwrite `remote` with `data`, then best-effort stamp
    /// `mtime`/`atime` (the server may deny that).
    pub async fn upload_bytes(
        &self,
        remote: &str,
        data: &[u8],
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<(), String> {
        self.upload_from(remote, data, mtime, atime).await?;
        Ok(())
    }

    /// Upload a local file only if `remote` does not exist yet: the server
    /// refuses the open otherwise, so nothing is overwritten. A failed upload
    /// is removed again.
    pub async fn upload_new_file(&self, local: &Path, remote: &str) -> Result<u64, String> {
        let source = open_upload(local).await?;
        let (mtime, atime) = local_file_times(local);
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let file = self
            .inner
            .open_with_flags(remote, flags)
            .await
            .map_err(|e| format!("Cannot create {remote} (does it already exist?): {}", reason(e)))?;
        match self.write_remote(file, source, mtime, atime).await {
            Ok(bytes) => Ok(bytes),
            // The open above created the file, so it is ours to remove.
            Err(error) => Err(match self.inner.remove_file(remote).await {
                Ok(()) => error,
                Err(e) => format!("{error}. The incomplete {remote} could not be removed: {}", reason(e)),
            }),
        }
    }

    async fn upload_from(
        &self,
        remote: &str,
        source: impl AsyncRead + Unpin,
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<u64, String> {
        let file = self
            .inner
            .create(remote)
            .await
            .map_err(|e| format!("Cannot create remote file: {}", reason(e)))?;
        self.write_remote(file, source, mtime, atime).await
    }

    async fn write_remote(
        &self,
        file: russh_sftp::client::fs::File,
        source: impl AsyncRead + Unpin,
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<u64, String> {
        self.while_open(Self::write_and_close(file, source, mtime, atime))
            .await
    }

    async fn write_and_close(
        mut file: russh_sftp::client::fs::File,
        mut source: impl AsyncRead + Unpin,
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<u64, String> {
        let bytes = tokio::io::copy(&mut source, &mut file)
            .await
            .map_err(|e| format!("Write error: {}", reason(e)))?;
        file.flush()
            .await
            .map_err(|e| format!("Flush error: {}", reason(e)))?;
        if mtime.is_some() {
            let attrs = russh_sftp::protocol::FileAttributes {
                mtime,
                atime,
                // Not `default()`: that one also sets the size to 0.
                ..russh_sftp::protocol::FileAttributes::empty()
            };
            let _ = file.set_metadata(attrs).await;
        }
        // Close the handle explicitly: the drop-time close is asynchronous and
        // the runtime may be gone as soon as the caller's future returns.
        file.shutdown()
            .await
            .map_err(|e| format!("Close error: {}", reason(e)))?;
        Ok(bytes)
    }

    /// The same as [`Self::upload_file_streamed`].
    pub async fn upload_file(&self, local: &Path, remote: &str) -> Result<u64, String> {
        self.upload_file_streamed(local, remote).await
    }

    /// Upload a local file to `remote`, replacing what is there and preserving
    /// the timestamps, with bounded memory. Returns the number of bytes sent.
    /// A failed transfer can leave a partial file at the remote path.
    pub async fn upload_file_streamed(&self, local: &Path, remote: &str) -> Result<u64, String> {
        let source = open_upload(local).await?;
        let (mtime, atime) = local_file_times(local);
        self.upload_from(remote, source, mtime, atime).await
    }

    /// Download files and directory trees into a local directory, creating it
    /// if it is missing.
    /// Each target is a pair of its remote path and whether it is a directory.
    /// `progress` is given the number of targets finished so far.
    ///
    /// Items inside a directory that cannot be saved locally are skipped and
    /// reported, as is a target whose local name an earlier one took. Stops at
    /// the first other failure. Downloads already written remain on disk.
    pub async fn download_many(
        &self,
        targets: &[(String, bool)],
        local_dir: &Path,
        progress: impl Fn(usize),
    ) -> Result<DownloadSummary, String> {
        std::fs::create_dir_all(local_dir)
            .map_err(|e| format!("Cannot create {}: {e}", local_dir.display()))?;
        let destination = Dir::open_ambient_dir(local_dir, ambient_authority())
            .map_err(|e| format!("Cannot open {}: {e}", local_dir.display()))?;
        // SFTP paths use "/" even if the local platform uses another separator.
        let name_of = |remote: &str| {
            let name = remote.trim_end_matches('/').rsplit('/').next();
            name.unwrap_or("").to_string()
        };
        let mut names = LocalNames::read(&destination, targets.iter().map(|(t, _)| name_of(t)))
            .map_err(|e| format!("Cannot read {}: {e}", local_dir.display()))?;
        let mut summary = DownloadSummary::default();
        for (index, (remote, is_dir)) in targets.iter().enumerate() {
            let name = name_of(remote);
            if unsafe_remote_name(&name) {
                return Err(format!("Invalid name for local download: {remote}"));
            }
            if names.taken(&destination, &name) {
                summary.skipped.push(SkippedDownload {
                    path: remote.clone(),
                    reason: NAME_CLASH,
                });
            } else if *is_dir {
                let tree = self
                    .fetch_tree_in(remote, &destination, Path::new(&name), &[], |_| false)
                    .await?;
                summary.files += tree.files;
                summary.skipped.extend(tree.skipped);
                summary.directories += 1;
                names.claim(&name);
            } else {
                self.download_file_in(remote, &destination, OsStr::new(&name), None)
                    .await?;
                summary.files += 1;
                names.claim(&name);
            }
            progress(index + 1);
        }
        Ok(summary)
    }

    /// Download one remote file to the exact local path `local`, keeping the
    /// remote timestamps.
    pub async fn download_file(&self, remote: &str, local: &Path) -> Result<(), String> {
        let name = local
            .file_name()
            .ok_or("Choose a local file destination")?;
        let parent = download_parent(local);
        let destination = Dir::open_ambient_dir(parent, ambient_authority())
            .map_err(|e| format!("Cannot open {}: {e}", parent.display()))?;
        self.download_file_in(remote, &destination, name, None).await
    }

    /// Open a remote file for downloading, with its attributes if the server
    /// gives them. `known_file` tells that the server listed it as a file.
    async fn open_download(
        &self,
        remote: &str,
        known_file: bool,
    ) -> Result<(BufReader<russh_sftp::client::fs::File>, Option<FileAttributes>), String> {
        // Only opening a pipe can already block the server.
        if !known_file {
            check_regular(remote, self.inner.metadata(remote).await.ok().as_ref())?;
        }
        let source = self
            .inner
            .open(remote)
            .await
            .map_err(|e| format!("Cannot open {remote}: {}", reason(e)))?;
        let attributes = source.metadata().await.ok();
        check_regular(remote, attributes.as_ref())?;
        Ok((BufReader::with_capacity(DOWNLOAD_PIECE, source), attributes))
    }

    /// Why an entry that is not listed as a file or directory cannot be
    /// downloaded, or `None` if it can be.
    async fn skip_reason(
        &self,
        remote: &str,
        listed: &FileAttributes,
    ) -> Result<Option<&'static str>, String> {
        use russh_sftp::client::error::Error;
        Ok(match self.inner.metadata(remote).await {
            Ok(target) => match type_bits(&target) {
                0 | REGULAR => None,
                DIRECTORY => Some(FOLDER_LINK),
                _ => Some(NOT_REGULAR),
            },
            Err(Error::Status(_)) if listed.file_type().is_symlink() => Some(BROKEN_LINK),
            Err(Error::Status(_)) if type_bits(listed) != 0 => Some(NOT_REGULAR),
            Err(Error::Status(_)) => None,
            Err(e) => return Err(format!("Cannot inspect {remote}: {}", reason(e))),
        })
    }

    /// `times` are those the server listed for a regular file, if it did.
    async fn download_file_in(
        &self,
        remote: &str,
        destination: &Dir,
        name: &OsStr,
        times: Option<(Option<u32>, Option<u32>)>,
    ) -> Result<(), String> {
        // An overwritten file keeps its permissions; a read-only one is refused.
        let existing = match destination.symlink_metadata(name) {
            Ok(metadata) if !metadata.is_file() => {
                return Err(format!("Download destination is not a regular file: {}", name.to_string_lossy()));
            }
            Ok(metadata) if metadata.permissions().readonly() => {
                return Err(format!("Download destination is read-only: {}", name.to_string_lossy()));
            }
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!("Cannot inspect {}: {error}", name.to_string_lossy()));
            }
        };

        let (mut source, attrs) = self.open_download(remote, times.is_some()).await?;
        let (mtime, atime) = times
            .unwrap_or_else(|| attrs.map_or((None, None), |a| (a.mtime, a.atime)));
        // Open a fresh file within the destination directory. Publish it by
        // directory-relative rename so existing symlinks and hard links are
        // never followed, including if the destination changes during transfer.
        let temp = cap_tempfile::TempFile::new(destination)
            .map_err(|e| format!("Cannot create temporary download: {e}"))?;
        // Before any data is written, so a private file is never exposed.
        let file = temp.as_file().try_clone()
            .map_err(|e| format!("Cannot open temporary download: {e}"))?
            .into_std();
        #[cfg(unix)]
        if let Some(existing) = &existing {
            keep_access(existing, destination, name, &file)
                .map_err(|e| format!("Cannot keep file permissions: {e}"))?;
        }
        #[cfg(not(unix))]
        drop(existing);
        let mut file = tokio::fs::File::from_std(file);
        self.while_open(tokio::io::copy_buf(&mut source, &mut file))
            .await
            .map_err(|e| format!("Cannot download {remote}: {e}"))?;
        file.flush()
            .await
            .map_err(|e| format!("Cannot save download: {e}"))?;
        set_file_times(&file.into_std().await, mtime, atime);
        temp.replace(name)
            .map_err(|e| format!("Cannot save {}: {e}", name.to_string_lossy()))
    }

    /// Stream a download to a new local file. Publish the destination only
    /// after a successful transfer and leave any existing file intact.
    pub async fn download_new_file(&self, remote: &str, local: &Path) -> Result<u64, String> {
        if local.file_name().is_none() {
            return Err("Choose a local file destination".into());
        }
        let parent = download_parent(local);
        let (mut source, attrs) = self.open_download(remote, false).await?;
        let temp = tempfile::NamedTempFile::new_in(parent)
            .map_err(|e| format!("Cannot create download in {}: {e}", parent.display()))?;
        let (file, path) = temp.into_parts();
        let mut destination = tokio::fs::File::from_std(file);
        let bytes = self
            .while_open(tokio::io::copy_buf(&mut source, &mut destination))
            .await
            .map_err(|e| format!("Cannot download {remote}: {e}"))?;
        destination
            .flush()
            .await
            .map_err(|e| format!("Cannot save download: {e}"))?;
        let file = destination.into_std().await;
        if let Some(attrs) = attrs {
            set_file_times(&file, attrs.mtime, attrs.atime);
        }
        drop(file);
        path.persist_noclobber(local)
            .map_err(|e| format!("Cannot save {}: {e}", local.display()))?;
        Ok(bytes)
    }

    /// Read a whole remote text file, or `None` when it can't be opened
    /// (absent, or not readable under this login). A file of more than `limit`
    /// bytes is an error. Invalid UTF-8 is replaced rather than erroring.
    pub async fn read_text(&self, path: &str, limit: u64) -> Result<Option<String>, String> {
        match self.inner.open(path).await {
            Ok(f) => {
                // One byte past the limit shows a larger file.
                let mut buf = Vec::new();
                f.take(limit.saturating_add(1))
                    .read_to_end(&mut buf)
                    .await
                    .map_err(|e| format!("Read error on {path}: {}", reason(e)))?;
                if buf.len() as u64 > limit {
                    return Err(format!("{path} is larger than {limit} bytes"));
                }
                Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
            }
            Err(_) => Ok(None),
        }
    }

    /// Remove a file.
    pub async fn remove_file(&self, path: &str) -> Result<(), String> {
        self.inner
            .remove_file(path.to_string())
            .await
            .map_err(|e| format!("Cannot delete {}: {}", path, reason(e)))
    }

    /// Create a directory at a remote path whose parent already exists.
    pub async fn create_dir(&self, path: &str) -> Result<(), String> {
        self.inner
            .create_dir(path)
            .await
            .map_err(|e| format!("Cannot create {path}: {}", reason(e)))
    }

    /// Remove a directory (succeeds only when it is empty).
    pub async fn remove_dir(&self, path: &str) -> Result<(), String> {
        self.inner
            .remove_dir(path.to_string())
            .await
            .map_err(|e| format!("Cannot delete {}: {}", path, reason(e)))
    }

    /// Whether `path` can be listed as a directory.
    pub async fn dir_readable(&self, path: &str) -> bool {
        self.inner.read_dir(path).await.is_ok()
    }

    /// Recursively copy a remote directory tree into `local_root`, skipping
    /// files whose (lowercased) extension is in `skip_exts`. Reports the newest
    /// modification time among files whose lowercased name satisfies
    /// `recency_match` — the specific file(s) used to judge how stale the export
    /// is — and the items that could not be saved locally. Iterative walk —
    /// async recursion needs boxing.
    pub async fn fetch_tree(
        &self,
        remote_root: &str,
        local_root: &Path,
        skip_exts: &[&str],
        recency_match: impl Fn(&str) -> bool,
    ) -> Result<TreeDownload, String> {
        let (parent, name) = match local_root.file_name() {
            Some(name) => (download_parent(local_root), Path::new(name)),
            None => (local_root, Path::new(".")),
        };
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
        let destination = Dir::open_ambient_dir(parent, ambient_authority())
            .map_err(|e| format!("Cannot open {}: {e}", parent.display()))?;
        self.fetch_tree_in(remote_root, &destination, name, skip_exts, recency_match)
            .await
    }

    async fn fetch_tree_in(
        &self,
        remote_root: &str,
        destination: &Dir,
        local_root: &Path,
        skip_exts: &[&str],
        recency_match: impl Fn(&str) -> bool,
    ) -> Result<TreeDownload, String> {
        let mut stack: Vec<(String, PathBuf)> =
            vec![(remote_root.to_string(), local_root.to_path_buf())];
        let mut tree = TreeDownload::default();
        while let Some((rdir, ldir)) = stack.pop() {
            let entries: Vec<_> = self
                .inner
                .read_dir(&rdir)
                .await
                .map_err(|e| format!("Cannot list {}: {}", rdir, reason(e)))?
                .collect();
            // Only create the local root once we know the remote one is readable.
            create_local_dir(destination, &ldir)?;
            let local_dir = destination.open_dir(&ldir)
                .map_err(|e| format!("Cannot open {}: {e}", ldir.display()))?;
            let mut names = LocalNames::read(&local_dir, entries.iter().map(|e| e.file_name()))
                .map_err(|e| format!("Cannot read {}: {e}", ldir.display()))?;
            for e in entries {
                let name = e.file_name();
                let md = e.metadata();
                let is_dir = e.file_type().is_dir();
                let child_remote = format!("{}/{}", rdir.trim_end_matches('/'), name);
                let ext_skipped = !is_dir
                    && Path::new(&name)
                        .extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| skip_exts.contains(&x.to_lowercase().as_str()));
                let safe = !unsafe_remote_name(&name);
                // Recency is keyed off the specific file(s) the caller cares
                // about, not the whole tree.
                if safe && !is_dir && recency_match(&name.to_lowercase()) {
                    tree.newest_mtime = tree.newest_mtime.max(md.mtime);
                }
                if ext_skipped {
                    continue;
                }
                let reason = if !safe {
                    Some(BAD_NAME)
                } else if names.taken(&local_dir, &name) {
                    Some(NAME_CLASH)
                } else if is_dir || e.file_type().is_file() {
                    None
                } else {
                    self.skip_reason(&child_remote, &md).await?
                };
                if let Some(reason) = reason {
                    tree.skipped.push(SkippedDownload {
                        path: child_remote,
                        reason,
                    });
                    continue;
                }
                if is_dir {
                    // Created now, so that a later name for it is noticed.
                    let child = ldir.join(&name);
                    create_local_dir(destination, &child)?;
                    stack.push((child_remote, child));
                } else {
                    self.download_file_in(
                        &child_remote,
                        &local_dir,
                        OsStr::new(&name),
                        Some((md.mtime, md.atime)),
                    )
                    .await?;
                    tree.files += 1;
                }
                names.claim(&name);
            }
        }
        Ok(tree)
    }
}

#[cfg(test)]
mod server_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_steering_names() {
        for bad in ["", ".", "..", "a/b", "a\\b", "C:x", "/etc"] {
            assert!(unsafe_remote_name(bad), "{bad}");
        }
        assert!(!unsafe_remote_name("printout.txt"));
    }

    #[test]
    fn names_the_disk_treats_as_one_are_taken_once() {
        let set = |names: &[&str]| -> HashSet<String> { names.iter().map(|n| n.to_string()).collect() };
        let remote = ["Readme", "README", "other"];
        let read = |listed: &HashSet<String>, exists: &dyn Fn(&str) -> bool| {
            LocalNames::new(listed, remote.iter().map(|n| n.to_string()), exists)
        };

        // A disk that ignores case, which already has the file.
        let listed = set(&["readme"]);
        let ignoring = |name: &str| name.eq_ignore_ascii_case("readme");
        let mut names = read(&listed, &ignoring);
        assert!(!names.taken_if("Readme", ignoring));
        names.claim("Readme");
        assert!(names.taken_if("README", ignoring));
        assert!(!names.taken_if("other", ignoring));

        // The same disk, without the file before.
        let names = read(&set(&[]), &|_| false);
        assert!(!names.taken_if("Readme", |_| false));
        assert!(names.taken_if("README", ignoring));

        // A disk that tells them apart, with both from an earlier download.
        let listed = set(&["Readme", "README"]);
        let exact = |name: &str| listed.contains(name);
        let mut names = read(&listed, &exact);
        names.claim("Readme");
        assert!(!names.taken_if("README", exact));
    }

    #[test]
    fn the_skipped_text_stays_short() {
        let mut summary = DownloadSummary::default();
        assert_eq!(summary.skipped_text(), None);
        let item = |path: &str| SkippedDownload {
            path: path.into(),
            reason: BAD_NAME,
        };
        summary.skipped = vec![item("/a:b\n")];
        assert_eq!(
            summary.skipped_text().unwrap(),
            "Skipped 1: /a:b\u{fffd} (name not allowed)."
        );
        summary.skipped = (0..9).map(|n| item(&format!("/{n}:"))).collect();
        assert_eq!(
            summary.skipped_text().unwrap(),
            "Skipped 9: /0: (name not allowed), /1: (name not allowed), \
             /2: (name not allowed) and 6 more."
        );
    }

    #[cfg(unix)]
    #[test]
    fn replacement_keeps_mode_and_group() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4640)).unwrap();
        let destination = Dir::open_ambient_dir(dir.path(), ambient_authority()).unwrap();
        let existing = destination.symlink_metadata("kept").unwrap();
        let replacement = tempfile::tempfile_in(dir.path()).unwrap();
        keep_access(&existing, &destination, OsStr::new("kept"), &replacement).unwrap();
        let kept = replacement.metadata().unwrap();
        assert_eq!(kept.permissions().mode() & 0o7777, 0o640);
        assert_eq!(kept.gid(), std::fs::metadata(&path).unwrap().gid());
    }

    #[cfg(unix)]
    fn acl(entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let mut acl = vec![2, 0, 0, 0];
        for (tag, permissions, id) in entries {
            acl.extend(tag.to_le_bytes());
            acl.extend(permissions.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        acl
    }

    #[cfg(unix)]
    #[test]
    fn access_that_cannot_be_kept_gets_stricter() {
        assert_eq!(access_to_keep(0o604, true, Some(None)), (0o604, None));
        // The group was denied, and now counts as others.
        assert_eq!(access_to_keep(0o604, false, Some(None)), (0o600, None));
        assert_eq!(access_to_keep(0o664, false, Some(None)), (0o604, None));
        assert_eq!(access_to_keep(0o647, false, Some(None)), (0o604, None));
        // An ACL that was not read may deny anybody.
        assert_eq!(access_to_keep(0o644, true, None), (0o600, None));
        // One that is not understood is not set.
        for bad in [vec![], vec![3, 0, 0, 0], vec![2, 0, 0, 0, 4]] {
            assert_eq!(access_to_keep(0o644, false, Some(Some(bad))), (0o600, None));
        }

        const NONE: u32 = u32::MAX;
        let list = |group, others| {
            acl(&[(1, 6, NONE), (2, 0, 1234), (4, group, NONE), (8, 6, 99), (16, 4, NONE), (32, others, NONE)])
        };
        let kept = access_to_keep(0o644, true, Some(Some(list(6, 4))));
        assert_eq!(kept, (0o600, Some(list(6, 4))));
        // The mask limits what the old group had.
        let lost = access_to_keep(0o646, false, Some(Some(list(6, 6))));
        assert_eq!(lost, (0o600, Some(list(0, 4))));
        let lost = access_to_keep(0o644, false, Some(Some(list(0, 4))));
        assert_eq!(lost, (0o600, Some(list(0, 0))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_replacement_lets_nobody_new_in() {
        use std::os::unix::fs::PermissionsExt;
        use xattr::FileExt;
        const ACL: &str = "system.posix_acl_access";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept");
        std::fs::write(&path, b"old").unwrap();
        let destination = Dir::open_ambient_dir(dir.path(), ambient_authority()).unwrap();
        let root = Dir::open_ambient_dir("/etc", ambient_authority()).unwrap();
        let mode = |file: &std::fs::File| file.metadata().unwrap().permissions().mode() & 0o777;
        let probe = tempfile::tempfile_in(dir.path()).unwrap();
        if std::os::unix::fs::fchown(&probe, None, Some(0)).is_ok() {
            return; // Root keeps every group and reads every file.
        }

        // Unreadable, so an ACL is not ruled out.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o204)).unwrap();
        let existing = destination.symlink_metadata("kept").unwrap();
        let replacement = tempfile::tempfile_in(dir.path()).unwrap();
        keep_access(&existing, &destination, OsStr::new("kept"), &replacement).unwrap();
        assert_eq!(mode(&replacement), 0o200);

        // A group that cannot be kept: root's, taken from another file.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        const NONE: u32 = u32::MAX;
        let list = |group| acl(&[(1, 6, NONE), (2, 4, 1234), (4, group, NONE), (16, 4, NONE), (32, 0, NONE)]);
        let file = std::fs::File::open(&path).unwrap();
        if file.set_xattr(ACL, &list(4)).is_err() {
            return; // No ACLs on this disk.
        }
        let existing = root.symlink_metadata("passwd").unwrap();
        let replacement = tempfile::tempfile_in(dir.path()).unwrap();
        keep_access(&existing, &destination, OsStr::new("kept"), &replacement).unwrap();
        assert_eq!(replacement.get_xattr(ACL).unwrap(), Some(list(0)));
    }

    #[test]
    fn local_times_roundtrip() {
        let dir = std::env::temp_dir().join(format!("optivnc_ssh_t_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.txt");
        std::fs::write(&f, b"hi").unwrap();
        set_local_file_times(&f, Some(1_600_000_000), None);
        let (m, a) = local_file_times(&f);
        assert_eq!(m, Some(1_600_000_000));
        assert_eq!(a, Some(1_600_000_000));
        set_local_file_times(&f, None, None); // no-op
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn finds_the_key_in_authorized_keys() {
        let key = authorized_key;
        assert_eq!(key("ssh-ed25519 AAAA me@home"), Some("AAAA"));
        assert_eq!(key("  ecdsa-sha2-nistp256 BBBB"), Some("BBBB"));
        assert_eq!(key("no-pty ssh-rsa CCCC"), Some("CCCC"));
        assert_eq!(
            key(r#"command="echo \"ssh-rsa XXXX\" y",no-pty ssh-rsa CCCC c"#),
            Some("CCCC")
        );
        // Not a key, or another key that only mentions ours.
        assert_eq!(key("ssh-ed25519 AAAA replaced-by DDDD"), Some("AAAA"));
        assert_eq!(key("# ssh-ed25519 AAAA"), None);
        assert_eq!(key("nonsense AAAA"), None);
        // A certificate authority, unlike an option that only mentions one.
        assert_eq!(key("cert-authority ssh-ed25519 AAAA"), None);
        assert_eq!(key(r#"from="a,b",Cert-Authority ssh-ed25519 AAAA"#), None);
        assert_eq!(
            key(r#"command="x,cert-authority,y" ssh-ed25519 AAAA"#),
            Some("AAAA")
        );
        assert_eq!(key(""), None);
    }
}
