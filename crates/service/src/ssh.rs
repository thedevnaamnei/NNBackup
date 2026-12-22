use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use nnbackup_core::{Job, SnapshotReceipt, SshSettings};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpString};
use tokio::io::{self, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::time::timeout;

use crate::{backup, integrity, recovery};

const SSH_STAGE_PREFIX: &str = "nnbackup-ssh-";

pub fn run(job: &Job, sources: &[PathBuf], config: &str) -> Result<backup::SavedSnapshot> {
    runtime()?.block_on(async {
        let mut connection = Connection::open(job).await?;
        let result = connection.upload(job, sources, config).await;
        connection.close().await;
        let snapshot = result?;
        let settings = job
            .ssh
            .as_ref()
            .context("SSH connection settings are missing")?;
        let host = if settings.host.contains(':') {
            format!("[{}]", settings.host)
        } else {
            settings.host.clone()
        };
        let location = format!(
            "sftp://{}@{}:{}{}",
            settings.username, host, settings.port, snapshot.path
        );
        Ok(backup::SavedSnapshot::new(
            job,
            snapshot.name,
            location,
            &snapshot.manifest,
        ))
    })
}

pub fn repair(
    job: &Job,
    snapshot: &SnapshotReceipt,
    review_changes: bool,
) -> Result<recovery::Outcome> {
    runtime()?.block_on(async {
        let mut connection = Connection::open(job).await?;
        let root = connection.root.join(&snapshot.name);
        let reader = RemoteSnapshot {
            session: &connection.session,
            root,
        };
        let result = recovery::restore(&reader, job, snapshot, review_changes).await;
        connection.close().await;
        result
    })
}

struct RemoteSnapshot<'a> {
    session: &'a SftpSession,
    root: SftpString,
}

impl recovery::SnapshotReader for RemoteSnapshot<'_> {
    type File = russh_sftp::client::fs::File;

    async fn open(&self, relative: &Path) -> Result<Self::File> {
        ensure!(
            self.session
                .symlink_metadata(self.root.clone())
                .await?
                .is_dir(),
            "the remote snapshot is not a regular directory"
        );
        let mut path = self.root.clone();
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                bail!("unsafe remote recovery path")
            };
            let name = name
                .to_str()
                .context("remote recovery path must use UTF-8")?;
            ensure!(!name.contains('\\'), "unsafe remote recovery path");
            path = path.join(name);
            let metadata = self.session.symlink_metadata(path.clone()).await?;
            if components.peek().is_some() {
                ensure!(
                    metadata.is_dir(),
                    "remote recovery folder is not a regular directory"
                );
            } else {
                ensure!(
                    metadata.is_regular(),
                    "remote recovery data is not a regular file"
                );
            }
        }
        self.session
            .open(path)
            .await
            .context("read remote snapshot file")
    }
}

pub fn check_destination(job: &Job) -> Result<()> {
    runtime()?.block_on(async {
        let mut connection = Connection::open(job).await?;
        let result = connection.probe().await;
        connection.close().await;
        result
    })
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("start the SFTP runtime")
}

struct Connection {
    session: SftpSession,
    process: Child,
    _files: tempfile::TempDir,
    root: SftpString,
    id: String,
}

struct Published {
    name: String,
    path: SftpString,
    manifest: Vec<u8>,
}

impl Connection {
    async fn open(job: &Job) -> Result<Self> {
        job.validate()?;
        let settings = job
            .ssh
            .as_ref()
            .context("SSH connection settings are missing")?;
        let folder = job
            .destination
            .to_str()
            .context("the remote folder must use UTF-8")?;
        let files = tempfile::Builder::new()
            .prefix(SSH_STAGE_PREFIX)
            .rand_bytes(16)
            .tempdir()
            .context("create temporary SSH configuration")?;
        let id = files
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(SSH_STAGE_PREFIX))
            .context("get SSH staging ID")?
            .to_owned();
        fs::write(files.path().join("config"), b"").context("create isolated SSH client config")?;
        fs::copy(&settings.known_hosts, files.path().join("known_hosts"))
            .context("read the configured SSH known-hosts file")?;

        let (mut process, session) = connect(settings, files.path()).await?;
        let root = async {
            let root = session
                .canonicalize(folder)
                .await
                .with_context(|| format!("resolve remote folder {folder}"))?;
            let attributes = session
                .metadata(root.clone())
                .await
                .with_context(|| format!("read remote folder {folder}"))?;
            ensure!(
                attributes.is_dir(),
                "remote destination {folder} is not a folder"
            );
            Ok::<_, anyhow::Error>(root)
        }
        .await;
        match root {
            Ok(root) => Ok(Self {
                session,
                process,
                _files: files,
                root,
                id,
            }),
            Err(error) => {
                let _ = process.kill().await;
                Err(error)
            }
        }
    }

    async fn probe(&self) -> Result<()> {
        let path = self.root.join(format!(".nnbackup-check-{}", self.id));
        let mut file = self.create_file(&path).await?;
        let written = async {
            file.write_all(b"NNBackup destination check").await?;
            file.shutdown().await?;
            Ok::<_, io::Error>(())
        }
        .await;
        drop(file);
        let removed = self.session.remove_file(path).await;
        written.context("write the remote destination test file")?;
        removed.context("remove the remote destination test file")
    }

    async fn upload(&self, job: &Job, sources: &[PathBuf], config: &str) -> Result<Published> {
        let stage = self.root.join(format!(".nnbackup-partial-{}", self.id));
        self.session
            .create_dir(stage.clone())
            .await
            .with_context(|| format!("create remote staging folder {stage}"))?;
        let mut created = vec![(stage.clone(), true)];
        let result = self
            .upload_snapshot(&stage, job, sources, config, &mut created)
            .await;
        if result.is_err() {
            let _ = timeout(Duration::from_secs(10), async {
                for (path, directory) in created.into_iter().rev() {
                    if directory {
                        let _ = self.session.remove_dir(path).await;
                    } else {
                        let _ = self.session.remove_file(path).await;
                    }
                }
            })
            .await;
        }
        result
    }

    async fn upload_snapshot(
        &self,
        stage: &SftpString,
        job: &Job,
        sources: &[PathBuf],
        config: &str,
        created: &mut Vec<(SftpString, bool)>,
    ) -> Result<Published> {
        let exclusions = job.exclusions()?;
        let mut manifest = integrity::Manifest::new(sources);
        for (index, source) in sources.iter().enumerate() {
            let target = stage.join(format!("source-{}", index + 1));
            for entry in backup::entries(source, &exclusions) {
                let entry = entry?;
                let remote = join_relative(&target, &entry.relative)?;
                if entry.directory {
                    self.session
                        .create_dir(remote.clone())
                        .await
                        .with_context(|| format!("create remote folder {remote}"))?;
                    created.push((remote, true));
                    manifest.push(index, &entry.relative, None);
                } else {
                    let mut input = tokio::fs::File::open(&entry.path)
                        .await
                        .with_context(|| format!("open {}", entry.path.display()))?;
                    let mut output = self.create_file(&remote).await?;
                    created.push((remote.clone(), false));
                    let checksum = integrity::copy_async(&mut input, &mut output)
                        .await
                        .with_context(|| format!("upload {} to {remote}", entry.path.display()))?;
                    output
                        .shutdown()
                        .await
                        .with_context(|| format!("close remote file {remote}"))?;
                    if job.verify_copy {
                        let saved = integrity::copy_async(
                            self.session.open(remote.clone()).await?,
                            io::sink(),
                        )
                        .await?;
                        ensure!(
                            saved == checksum,
                            "verify copied remote backup file {remote}"
                        );
                    }
                    manifest.push(index, &entry.relative, Some(checksum));
                }
            }
        }

        let job_file = stage.join("job.toml");
        let mut file = self.create_file(&job_file).await?;
        created.push((job_file, false));
        file.write_all(config.as_bytes())
            .await
            .context("write remote snapshot job file")?;
        file.shutdown()
            .await
            .context("close remote snapshot job file")?;
        let manifest =
            serde_json::to_vec(&manifest).context("encode snapshot integrity manifest")?;
        let manifest_path = stage.join(integrity::MANIFEST);
        let mut file = self.create_file(&manifest_path).await?;
        created.push((manifest_path, false));
        file.write_all(&manifest)
            .await
            .context("write remote integrity manifest")?;
        file.shutdown()
            .await
            .context("close remote integrity manifest")?;
        let name = format!("backup-{}", self.id);
        let snapshot = self.root.join(&name);
        ensure!(
            !self.session.try_exists(snapshot.clone()).await?,
            "remote snapshot {snapshot} already exists"
        );
        self.session
            .rename(stage.clone(), snapshot.clone())
            .await
            .with_context(|| format!("publish remote snapshot {snapshot}"))?;
        Ok(Published {
            name,
            path: snapshot,
            manifest,
        })
    }

    async fn create_file(&self, remote: &SftpString) -> Result<russh_sftp::client::fs::File> {
        let mut attributes = FileAttributes::empty();
        attributes.permissions = Some(0o600);
        self.session
            .open_with_flags_and_attributes(
                remote.clone(),
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                attributes,
            )
            .await
            .with_context(|| format!("create remote file {remote}"))
    }

    async fn close(&mut self) {
        let _ = timeout(Duration::from_secs(3), self.session.close()).await;
        if !matches!(
            timeout(Duration::from_secs(3), self.process.wait()).await,
            Ok(Ok(_))
        ) {
            let _ = self.process.kill().await;
        }
    }
}

fn join_relative(base: &SftpString, relative: &Path) -> Result<SftpString> {
    let mut result = base.clone();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            bail!("unsupported source path {}", relative.display())
        };
        let name = name
            .to_str()
            .with_context(|| format!("source path must use UTF-8: {}", relative.display()))?;
        ensure!(
            !name.contains('\\'),
            "source name contains a backslash: {}",
            relative.display()
        );
        result = result.join(name);
    }
    Ok(result)
}

async fn connect(settings: &SshSettings, config_dir: &Path) -> Result<(Child, SftpSession)> {
    let mut command = Command::new("ssh");
    command
        .current_dir(config_dir)
        .arg("-F")
        .arg(config_dir.join("config"))
        .args([
            "-T",
            "-s",
            "-oBatchMode=yes",
            "-oIdentitiesOnly=yes",
            "-oIdentityAgent=none",
            "-oStrictHostKeyChecking=yes",
            "-oUserKnownHostsFile=known_hosts",
            "-oGlobalKnownHostsFile=none",
            "-oUpdateHostKeys=no",
            "-oPreferredAuthentications=publickey",
            "-oConnectTimeout=10",
            "-oServerAliveInterval=10",
            "-oServerAliveCountMax=2",
            "-oLogLevel=ERROR",
        ])
        .arg("-i")
        .arg(&settings.identity_file)
        .arg("-l")
        .arg(&settings.username)
        .arg("-p")
        .arg(settings.port.to_string())
        .arg("--")
        .arg(&settings.host)
        .arg("sftp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut process = command
        .spawn()
        .context("start OpenSSH (ssh must be installed and on PATH)")?;
    let stdin = process.stdin.take().context("open SSH input")?;
    let stdout = process.stdout.take().context("open SSH output")?;
    let stderr = process.stderr.take().context("open SSH diagnostics")?;
    let diagnostics = tokio::spawn(async move {
        let mut bytes = Vec::new();
        let _ = stderr.take(8192).read_to_end(&mut bytes).await;
        String::from_utf8_lossy(&bytes).trim().to_owned()
    });
    match timeout(
        Duration::from_secs(25),
        SftpSession::new(io::join(stdout, stdin)),
    )
    .await
    {
        Ok(Ok(session)) => {
            session.set_timeout(30);
            Ok((process, session))
        }
        failed => {
            let _ = process.kill().await;
            let diagnostic = diagnostics.await.unwrap_or_default();
            if !diagnostic.is_empty() {
                bail!("SSH connection to {} failed: {diagnostic}", settings.host);
            }
            match failed {
                Ok(Err(error)) => Err(error).context("initialize the SFTP subsystem"),
                _ => bail!("timed out opening the SFTP subsystem on {}", settings.host),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths_keep_their_snapshot_prefix() -> Result<()> {
        let base = SftpString::from("/backup/snapshot");
        let remote = join_relative(&base, Path::new("my folder/example.bin"))?;
        assert_eq!(remote.to_str()?, "/backup/snapshot/my folder/example.bin");
        assert!(join_relative(&base, Path::new("../outside")).is_err());
        Ok(())
    }
}
