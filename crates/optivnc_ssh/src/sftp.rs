use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use cap_std::{ambient_authority, fs::Dir};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};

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
}

/// An SFTP client that owns both the subsystem and the SSH connection beneath it.
/// Use and drop it on the Tokio runtime it was connected on.
pub struct SftpConnection {
    // Drop the SFTP channel before its underlying SSH session.
    files: Sftp,
    ssh: SshSession,
}

/// Counts from a successful batch download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownloadSummary {
    /// Includes files inside the downloaded directory trees.
    pub files: usize,
    /// Number of directories in the original selection.
    pub directories: usize,
}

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

    /// Download files and directory trees into a local directory, creating it
    /// if it is missing.
    /// Each target is a pair of its remote path and whether it is a directory.
    /// Stops at the first failure. Downloads already written remain on disk.
    pub async fn download_many(
        &self,
        targets: &[(String, bool)],
        local_dir: &Path,
    ) -> Result<DownloadSummary, String> {
        std::fs::create_dir_all(local_dir)
            .map_err(|e| format!("Cannot create {}: {e}", local_dir.display()))?;
        let destination = Dir::open_ambient_dir(local_dir, ambient_authority())
            .map_err(|e| format!("Cannot open {}: {e}", local_dir.display()))?;
        let mut summary = DownloadSummary::default();
        for (remote, is_dir) in targets {
            // SFTP paths use "/" even if the local platform uses another separator.
            let name = remote
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("");
            if unsafe_remote_name(name) {
                return Err(format!("Invalid name for local download: {remote}"));
            }
            if *is_dir {
                let (files, _) = self
                    .files
                    .fetch_tree_in(remote, &destination, Path::new(name), &[], |_| false)
                    .await?;
                summary.files += files;
                summary.directories += 1;
            } else {
                self.files
                    .download_file_in(remote, &destination, OsStr::new(name), None)
                    .await?;
                summary.files += 1;
            }
        }
        Ok(summary)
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
        let inner = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| format!("SFTP session init failed: {}", e))?;
        Ok(Sftp { inner })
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

/// Give the still-empty replacement the existing file's group, owner (when
/// allowed), mode (no setuid/setgid) and POSIX ACL. Whatever can't be carried
/// over narrows the group's access rather than widening it.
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

    let mut mode = existing.mode() & 0o777;
    if fchown(replacement, Some(existing.uid()), Some(existing.gid())).is_err()
        && fchown(replacement, None, Some(existing.gid())).is_err()
    {
        mode &= !0o070;
    }
    // Drop anything inherited from the directory's default ACL.
    let _ = replacement.remove_xattr(ACL);
    let acl = match destination.open(name) {
        Ok(file) => match file.into_std().get_xattr(ACL) {
            Ok(acl) => acl,
            Err(error) if error.kind() == std::io::ErrorKind::Unsupported => None,
            Err(_) => {
                mode &= !0o070;
                None
            }
        },
        // Unreadable, so an ACL can't be ruled out: its mask shows up as
        // the group bits.
        Err(_) => {
            mode &= !0o070;
            None
        }
    };
    replacement.set_permissions(std::fs::Permissions::from_mode(mode))?;
    if let Some(acl) = acl
        && replacement.set_xattr(ACL, &acl).is_err()
    {
        replacement.set_permissions(std::fs::Permissions::from_mode(mode & !0o070))?;
    }
    Ok(())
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
/// comment.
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
        let end = line.find(|c: char| {
            let ends = c.is_whitespace() && !quoted;
            quoted ^= c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            ends
        })?;
        line = line[end..].trim_start();
    }
    let mut words = line.split_whitespace();
    words.next().filter(|word| is_type(word))?;
    words.next()
}

impl Sftp {
    /// Allow `key` to log in to this account by adding it to
    /// `authorized_keys`. Keys already there are kept. Returns whether the
    /// key had to be added.
    ///
    /// The server may read its keys from elsewhere, so log in with the key to
    /// find out whether it works.
    pub async fn install_key(&self, key: &SshKey) -> Result<bool, String> {
        let line = key.public_line()?;
        let blob = line.split(' ').nth(1).unwrap_or(&line);
        let error = |e| format!("Cannot install the key in {AUTHORIZED_KEYS}: {e}");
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
            written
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
            .map_err(|e| format!("Cannot list {}: {}", path, e))?;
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
    /// refuses the open otherwise, so nothing is overwritten.
    pub async fn upload_new_file(&self, local: &Path, remote: &str) -> Result<u64, String> {
        let source = tokio::fs::File::open(local)
            .await
            .map_err(|e| format!("Cannot read local file: {e}"))?;
        let (mtime, atime) = local_file_times(local);
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let file = self
            .inner
            .open_with_flags(remote, flags)
            .await
            .map_err(|e| format!("Cannot create {remote} (does it already exist?): {e}"))?;
        Self::write_remote(file, source, mtime, atime).await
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
            .map_err(|e| format!("Cannot create remote file: {}", e))?;
        Self::write_remote(file, source, mtime, atime).await
    }

    async fn write_remote(
        mut file: russh_sftp::client::fs::File,
        mut source: impl AsyncRead + Unpin,
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<u64, String> {
        let bytes = tokio::io::copy(&mut source, &mut file)
            .await
            .map_err(|e| format!("Write error: {}", e))?;
        file.flush()
            .await
            .map_err(|e| format!("Flush error: {}", e))?;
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
            .map_err(|e| format!("Close error: {}", e))?;
        Ok(bytes)
    }

    /// Upload a local file to `remote`, preserving its timestamps. Returns the
    /// number of bytes sent.
    pub async fn upload_file(&self, local: &Path, remote: &str) -> Result<u64, String> {
        let data = std::fs::read(local).map_err(|e| format!("Cannot read local file: {e}"))?;
        let (mtime, atime) = local_file_times(local);
        self.upload_bytes(remote, &data, mtime, atime).await?;
        Ok(data.len() as u64)
    }

    /// Upload with bounded memory. A failed transfer can leave a partial
    /// file at the remote path.
    pub async fn upload_file_streamed(&self, local: &Path, remote: &str) -> Result<u64, String> {
        let metadata = tokio::fs::metadata(local)
            .await
            .map_err(|e| format!("Cannot read local file: {e}"))?;
        if !metadata.is_file() {
            return Err(format!("Not a local file: {}", local.display()));
        }
        let source = tokio::fs::File::open(local)
            .await
            .map_err(|e| format!("Cannot read local file: {}", e))?;
        let (mtime, atime) = local_file_times(local);
        self.upload_from(remote, source, mtime, atime).await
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

        let mut source = self
            .inner
            .open(remote)
            .await
            .map_err(|e| format!("Cannot open {remote}: {e}"))?;
        let (mtime, atime) = match times {
            Some(times) => times,
            None => source.metadata().await.ok().map_or((None, None), |a| (a.mtime, a.atime)),
        };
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
        tokio::io::copy(&mut source, &mut file)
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
        let mut source = self
            .inner
            .open(remote)
            .await
            .map_err(|e| format!("Cannot open {remote}: {e}"))?;
        let attrs = source.metadata().await.ok();
        let temp = tempfile::NamedTempFile::new_in(parent)
            .map_err(|e| format!("Cannot create download in {}: {e}", parent.display()))?;
        let (file, path) = temp.into_parts();
        let mut destination = tokio::fs::File::from_std(file);
        let bytes = tokio::io::copy(&mut source, &mut destination)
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
    /// (absent, or not readable under this login). Invalid UTF-8 is replaced
    /// rather than erroring.
    pub async fn read_text(&self, path: &str) -> Result<Option<String>, String> {
        match self.inner.open(path).await {
            Ok(mut f) => {
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)
                    .await
                    .map_err(|e| format!("Read error on {path}: {e}"))?;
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
            .map_err(|e| format!("Cannot delete {}: {}", path, e))
    }

    /// Create a directory at a remote path whose parent already exists.
    pub async fn create_dir(&self, path: &str) -> Result<(), String> {
        self.inner
            .create_dir(path)
            .await
            .map_err(|e| format!("Cannot create {path}: {e}"))
    }

    /// Remove a directory (succeeds only when it is empty).
    pub async fn remove_dir(&self, path: &str) -> Result<(), String> {
        self.inner
            .remove_dir(path.to_string())
            .await
            .map_err(|e| format!("Cannot delete {}: {}", path, e))
    }

    /// Whether `path` can be listed as a directory.
    pub async fn dir_readable(&self, path: &str) -> bool {
        self.inner.read_dir(path).await.is_ok()
    }

    /// Recursively copy a remote directory tree into `local_root`, skipping
    /// files whose (lowercased) extension is in `skip_exts`. Returns the number
    /// of files written and the newest modification time (epoch seconds) among
    /// files whose lowercased name satisfies `recency_match` — the specific
    /// file(s) used to judge how stale the export is. Iterative walk — async
    /// recursion needs boxing.
    pub async fn fetch_tree(
        &self,
        remote_root: &str,
        local_root: &Path,
        skip_exts: &[&str],
        recency_match: impl Fn(&str) -> bool,
    ) -> Result<(usize, Option<u32>), String> {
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
    ) -> Result<(usize, Option<u32>), String> {
        let mut stack: Vec<(String, PathBuf)> =
            vec![(remote_root.to_string(), local_root.to_path_buf())];
        let mut n_files = 0usize;
        let mut newest_mtime: Option<u32> = None;
        while let Some((rdir, ldir)) = stack.pop() {
            let entries = self
                .inner
                .read_dir(&rdir)
                .await
                .map_err(|e| format!("Cannot list {}: {}", rdir, e))?;
            // Only create the local dir once we know the remote one is readable.
            if destination.symlink_metadata(&ldir).is_ok_and(|metadata| !metadata.is_dir()) {
                return Err(format!("Download destination is not a directory: {}", ldir.display()));
            }
            destination.create_dir_all(&ldir)
                .map_err(|e| format!("Cannot create {}: {e}", ldir.display()))?;
            let local_dir = destination.open_dir(&ldir)
                .map_err(|e| format!("Cannot open {}: {e}", ldir.display()))?;
            for e in entries {
                let name = e.file_name();
                if unsafe_remote_name(&name) {
                    continue;
                }
                let child_remote = format!("{}/{}", rdir.trim_end_matches('/'), name);
                if e.file_type().is_dir() {
                    stack.push((child_remote, ldir.join(&name)));
                } else {
                    // Recency is keyed off the specific file(s) the caller cares
                    // about, not the whole tree.
                    if recency_match(&name.to_lowercase()) {
                        if let Some(m) = e.metadata().mtime {
                            newest_mtime = Some(newest_mtime.map_or(m, |cur| cur.max(m)));
                        }
                    }
                    let ext_skipped = Path::new(&name)
                        .extension()
                        .and_then(|x| x.to_str())
                        .map(|x| skip_exts.contains(&x.to_lowercase().as_str()))
                        .unwrap_or(false);
                    if ext_skipped {
                        continue;
                    }
                    let md = e.metadata();
                    self.download_file_in(
                        &child_remote,
                        &local_dir,
                        OsStr::new(&name),
                        Some((md.mtime, md.atime)),
                    )
                    .await?;
                    n_files += 1;
                }
            }
        }
        Ok((n_files, newest_mtime))
    }
}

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
        assert_eq!(key(""), None);
    }
}
