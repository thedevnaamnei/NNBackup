use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use nnbackup_core::{Job, SnapshotReceipt};
use tokio::io::{AsyncRead, AsyncReadExt};
use uuid::Uuid;

use crate::integrity::{self, Checksum, MANIFEST, Manifest};

const STAGE_PREFIX: &str = ".nnbackup-repair-";
const REVIEW_SUFFIX: &str = ".nnbackup-recovered-";

pub trait SnapshotReader {
    type File: AsyncRead + Unpin;

    async fn open(&self, relative: &Path) -> Result<Self::File>;
}

pub struct FilesystemSnapshot(pub Dir);

impl SnapshotReader for FilesystemSnapshot {
    type File = tokio::fs::File;

    async fn open(&self, relative: &Path) -> Result<Self::File> {
        let (parents, name) = split_file_path(relative)?;
        let (directory, _) = open_children(self.0.try_clone()?, parents, false)?;
        open_regular(&directory, name)
    }
}

#[derive(Default)]
pub struct Outcome {
    restored: usize,
    folders: usize,
    reviews: usize,
    failures: usize,
    first_error: Option<String>,
}

impl Outcome {
    pub fn succeeded(&self) -> bool {
        self.failures == 0
    }

    pub fn message(&self) -> String {
        let mut message = format!(
            "Restored {} files and {} folders. Saved {} recovery copies beside existing files.",
            self.restored, self.folders, self.reviews
        );
        if let Some(error) = &self.first_error {
            message.push_str(&format!(
                " {} items could not be repaired. {error}",
                self.failures
            ));
        }
        message
    }
}

pub async fn restore(
    reader: &impl SnapshotReader,
    job: &Job,
    snapshot: &SnapshotReceipt,
    review_changes: bool,
) -> Result<Outcome> {
    ensure!(
        valid_snapshot_name(&snapshot.name),
        "invalid backup snapshot name"
    );
    let mut bytes = Vec::new();
    reader
        .open(Path::new(MANIFEST))
        .await?
        .take(snapshot.manifest_size.saturating_add(1))
        .read_to_end(&mut bytes)
        .await
        .context("read snapshot integrity manifest")?;
    ensure!(
        bytes.len() as u64 == snapshot.manifest_size
            && integrity::digest(&bytes) == snapshot.manifest_digest,
        "the backup integrity manifest changed or is incomplete"
    );
    let manifest: Manifest =
        serde_json::from_slice(&bytes).context("decode snapshot integrity manifest")?;
    manifest.validate(job.sources.len())?;
    let exclusions = job.exclusions()?;
    let roots = manifest
        .roots
        .iter()
        .zip(&job.sources)
        .map(|(root, configured)| {
            let expected = root.to_path()?;
            ensure!(
                resolved_location(configured)? == expected,
                "source folder {} now points to a different location",
                configured.display()
            );
            Ok(expected)
        })
        .collect::<Result<Vec<_>>>()?;

    let mut result = Outcome::default();
    for entry in &manifest.files {
        let relative = entry.path.to_path()?;
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "unsafe path in the backup manifest"
        );
        if relative
            .ancestors()
            .any(|path| !path.as_os_str().is_empty() && exclusions.is_match(path))
        {
            continue;
        }
        let root = roots
            .get(entry.source)
            .context("invalid source number in the backup manifest")?;
        let outcome = if let Some(expected) = &entry.checksum {
            let in_snapshot = PathBuf::from(format!("source-{}", entry.source + 1)).join(&relative);
            restore_file(
                reader,
                root,
                &relative,
                &in_snapshot,
                expected,
                &snapshot.name,
                review_changes,
            )
            .await
        } else {
            open_below_root(root, &relative, true)
                .map(|(_, new)| if new { Change::Folder } else { Change::None })
        };
        match outcome {
            Ok(Change::File) => result.restored += 1,
            Ok(Change::Folder) => result.folders += 1,
            Ok(Change::Review) => result.reviews += 1,
            Ok(Change::None) => {}
            Err(error) => {
                result.failures += 1;
                result.first_error.get_or_insert_with(|| {
                    format!("{}: {error:#}", root.join(&relative).display())
                });
            }
        }
    }
    Ok(result)
}

enum Change {
    None,
    File,
    Folder,
    Review,
}

async fn restore_file(
    reader: &impl SnapshotReader,
    root: &Path,
    relative: &Path,
    in_snapshot: &Path,
    expected: &Checksum,
    snapshot_name: &str,
    review_changes: bool,
) -> Result<Change> {
    let (parents, name) = split_file_path(relative)?;
    let (directory, _) = open_below_root(root, parents, true)?;
    let (target, change) = match directory.symlink_metadata(name) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "the source path is occupied by a link, folder, or special file"
            );
            if !review_changes {
                return Ok(Change::None);
            }
            if let Ok(file) = open_regular(&directory, name)
                && let Ok(current) = integrity::copy_async(file, tokio::io::sink()).await
                && current == *expected
            {
                return Ok(Change::None);
            }
            let mut copy_name = name.to_owned();
            copy_name.push(format!("{REVIEW_SUFFIX}{snapshot_name}"));
            match directory.symlink_metadata(&copy_name) {
                Ok(_) => return Ok(Change::None),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error).context("inspect existing recovery copy"),
            }
            (copy_name, Change::Review)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => (name.to_owned(), Change::File),
        Err(error) => return Err(error).context("inspect tracked file"),
    };

    let mut backup = reader
        .open(in_snapshot)
        .await
        .context("open the backed-up file")?;
    let stage = RecoveryStage::create(&directory)?;
    let mut output = stage.open_file()?;
    let received = integrity::copy_async(&mut backup, &mut output)
        .await
        .context("copy recovery data")?;
    ensure!(
        received == *expected,
        "the backed-up file failed its integrity check"
    );
    output
        .sync_all()
        .await
        .context("flush staged recovery data")?;
    drop(output);
    match stage.directory().hard_link("file", &directory, &target) {
        Ok(()) => Ok(change),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(Change::None),
        Err(error) => Err(error).context("publish recovery without replacing an existing file"),
    }
}

struct RecoveryStage<'a> {
    parent: &'a Dir,
    directory: Option<Dir>,
    name: String,
}

impl<'a> RecoveryStage<'a> {
    fn create(parent: &'a Dir) -> Result<Self> {
        let name = format!("{STAGE_PREFIX}{}", Uuid::new_v4().simple());
        parent
            .create_dir(&name)
            .context("create recovery staging folder")?;
        let directory = parent
            .open_dir_nofollow(&name)
            .context("open recovery staging folder")?;
        Ok(Self {
            parent,
            directory: Some(directory),
            name,
        })
    }

    fn open_file(&self) -> Result<tokio::fs::File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = self
            .directory()
            .open_with("file", &options)
            .context("create staged recovery file")?;
        Ok(tokio::fs::File::from_std(file.into_std()))
    }

    fn directory(&self) -> &Dir {
        self.directory
            .as_ref()
            .expect("open recovery staging folder")
    }
}

impl Drop for RecoveryStage<'_> {
    fn drop(&mut self) {
        if let Some(directory) = self.directory.take() {
            let _ = directory.remove_file("file");
        }
        let _ = self.parent.remove_dir(&self.name);
    }
}

fn open_regular(directory: &Dir, name: &std::ffi::OsStr) -> Result<tokio::fs::File> {
    ensure!(
        directory.symlink_metadata(name)?.is_file(),
        "expected a regular file instead of a link or folder"
    );
    let file = directory.open_with(
        name,
        OpenOptions::new().read(true).follow(FollowSymlinks::No),
    )?;
    Ok(tokio::fs::File::from_std(file.into_std()))
}

fn split_file_path(path: &Path) -> Result<(&Path, &std::ffi::OsStr)> {
    let name = path.file_name().context("missing file name")?;
    let parent = path.parent().context("missing parent folder")?;
    Ok((parent, name))
}

fn resolved_location(path: &Path) -> Result<PathBuf> {
    let mut missing = Vec::new();
    let mut candidate = path;
    loop {
        match candidate.canonicalize() {
            Ok(mut existing) => {
                for part in missing.into_iter().rev() {
                    existing.push(part);
                }
                return Ok(existing);
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                missing.push(
                    candidate
                        .file_name()
                        .context("locate the previous source folder")?,
                );
                candidate = candidate
                    .parent()
                    .context("locate the previous source parent")?;
            }
            Err(error) => return Err(error).context("resolve tracked source folder"),
        }
    }
}

fn open_below_root(root: &Path, relative: &Path, create: bool) -> Result<(Dir, bool)> {
    ensure!(root.is_absolute(), "the recovery root must be absolute");
    let mut parts = root.components();
    let mut volume = PathBuf::new();
    let mut root_part = parts.next();
    if let Some(Component::Prefix(prefix)) = root_part {
        volume.push(prefix.as_os_str());
        root_part = parts.next();
    }
    let Some(root_part @ Component::RootDir) = root_part else {
        anyhow::bail!("the recovery path has no volume root")
    };
    volume.push(root_part.as_os_str());
    let anchor =
        Dir::open_ambient_dir(&volume, ambient_authority()).context("open the tracked volume")?;
    let (root_dir, root_created) = open_children(anchor, parts.as_path(), create)?;
    let (directory, created) = open_children(root_dir, relative, create)?;
    Ok((directory, created || root_created))
}

fn open_children(mut open: Dir, path: &Path, create: bool) -> io::Result<(Dir, bool)> {
    let mut created = false;
    for part in path.components() {
        let Component::Normal(name) = part else {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "unsafe folder component",
            ));
        };
        open = match open.open_dir_nofollow(name) {
            Ok(next) => next,
            Err(error) if create && error.kind() == ErrorKind::NotFound => {
                match open.create_dir(name) {
                    Ok(()) => created = true,
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                open.open_dir_nofollow(name)?
            }
            Err(error) => return Err(error),
        };
    }
    Ok((open, created))
}

pub fn valid_snapshot_name(name: &str) -> bool {
    name.strip_prefix("backup-")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

pub fn generated_recovery_name(name: &std::ffi::OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    if bytes
        .strip_prefix(STAGE_PREFIX.as_bytes())
        .is_some_and(|id| id.len() == 32 && id.iter().all(u8::is_ascii_hexdigit))
    {
        return true;
    }
    let marker = REVIEW_SUFFIX.as_bytes();
    bytes
        .windows(marker.len())
        .rposition(|part| part == marker)
        .and_then(|index| std::str::from_utf8(&bytes[index + marker.len()..]).ok())
        .is_some_and(valid_snapshot_name)
}
