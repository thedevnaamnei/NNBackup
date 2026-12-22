use std::fs::{self, File, Metadata};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use globset::GlobSet;
use nnbackup_core::{DestinationKind, Job, SnapshotReceipt};
use walkdir::WalkDir;

use crate::{integrity, nas, recovery, ssh};

const STAGING_PREFIX: &str = ".nnbackup-partial-";

pub struct SavedSnapshot {
    pub location: String,
    pub receipt: SnapshotReceipt,
}

impl SavedSnapshot {
    pub fn new(job: &Job, name: String, location: String, manifest: &[u8]) -> Self {
        Self {
            location,
            receipt: SnapshotReceipt {
                job: job.clone(),
                name,
                manifest_size: manifest.len() as u64,
                manifest_digest: integrity::digest(manifest),
            },
        }
    }
}

pub fn run_file(job_path: &Path) -> Result<SavedSnapshot> {
    let config = fs::read_to_string(job_path)
        .with_context(|| format!("read job file {}", job_path.display()))?;
    let job = Job::parse(&config)?;
    let base = job_path.parent().unwrap_or_else(|| Path::new("."));
    run_config(&job, base, &config)
}

pub fn run(job: &Job) -> Result<SavedSnapshot> {
    run_config(job, Path::new("."), &job.to_toml()?)
}

fn run_config(job: &Job, base: &Path, config: &str) -> Result<SavedSnapshot> {
    if job.destination_kind == DestinationKind::Ssh {
        return ssh::run(job, &resolve_sources(job, base)?, config);
    }
    copy_snapshot(job, base, config)
}

pub fn repair(
    job: &Job,
    snapshot: &SnapshotReceipt,
    review_changes: bool,
) -> Result<recovery::Outcome> {
    use cap_fs_ext::DirExt;
    use cap_std::{ambient_authority, fs::Dir};

    ensure!(
        job.same_locations(&snapshot.job),
        "the backup belongs to a different source or destination"
    );
    ensure!(
        recovery::valid_snapshot_name(&snapshot.name),
        "invalid backup snapshot name"
    );
    if job.destination_kind == DestinationKind::Ssh {
        return ssh::repair(job, snapshot, review_changes);
    }
    let destination = resolve_output(job, Path::new("."))?;
    let root = Dir::open_ambient_dir(destination.root(), ambient_authority())
        .context("open backup destination")?;
    let source = recovery::FilesystemSnapshot(
        root.open_dir_nofollow(&snapshot.name)
            .context("open the last completed snapshot")?,
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(recovery::restore(&source, job, snapshot, review_changes))
}

pub fn check_destination(job: &Job) -> Result<()> {
    if job.destination_kind == DestinationKind::Ssh {
        resolve_sources(job, Path::new("."))?;
        return ssh::check_destination(job);
    }
    let paths = resolve_paths(job, Path::new("."))?;
    let destination = paths.output.destination.display();
    let mut probe = tempfile::Builder::new()
        .prefix(".nnbackup-check-")
        .tempfile_in(paths.output.root())
        .with_context(|| format!("create a test file in {destination}"))?;
    probe
        .write_all(b"NNBackup destination check")
        .with_context(|| format!("write a test file in {destination}"))?;
    probe.close().context("remove destination test file")
}

fn copy_snapshot(job: &Job, base: &Path, config: &str) -> Result<SavedSnapshot> {
    let paths = resolve_paths(job, base)?;
    let staging = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(paths.output.root())
        .with_context(|| {
            format!(
                "create staging directory in {}",
                paths.output.destination.display()
            )
        })?;

    let exclusions = job.exclusions()?;
    let mut manifest = integrity::Manifest::new(&paths.sources);
    for (index, source) in paths.sources.iter().enumerate() {
        let folder = staging.path().join(format!("source-{}", index + 1));
        copy_tree(
            source,
            &folder,
            &exclusions,
            job.verify_copy,
            index,
            &mut manifest,
        )?;
    }
    fs::write(staging.path().join("job.toml"), config).context("save snapshot job file")?;
    let manifest = serde_json::to_vec(&manifest).context("encode snapshot integrity manifest")?;
    fs::write(staging.path().join(integrity::MANIFEST), &manifest)
        .context("save snapshot integrity manifest")?;

    let id = staging
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(STAGING_PREFIX))
        .context("identify staging directory")?;
    let name = format!("backup-{id}");
    let snapshot = paths.output.root().join(&name);
    let display_path = paths.output.destination.join(&name);
    ensure!(
        !snapshot.try_exists()?,
        "snapshot path {} already exists",
        display_path.display()
    );
    fs::rename(staging.path(), &snapshot)
        .with_context(|| format!("publish snapshot {}", display_path.display()))?;
    let _ = staging.keep();

    Ok(SavedSnapshot::new(
        job,
        name,
        display_path.display().to_string(),
        &manifest,
    ))
}

struct Paths {
    sources: Vec<PathBuf>,
    output: Output,
}

struct Output {
    destination: PathBuf,
    share: Option<nas::Share>,
}

impl Output {
    fn root(&self) -> &Path {
        self.share
            .as_ref()
            .map_or(&self.destination, |share| &share.root)
    }
}

fn resolve_paths(job: &Job, base: &Path) -> Result<Paths> {
    let output = resolve_output(job, base)?;
    let sources = resolve_sources(job, base)?;
    for source in &sources {
        ensure!(
            !output.destination.starts_with(source),
            "destination {} is inside source {}",
            output.destination.display(),
            source.display()
        );
    }
    Ok(Paths { output, sources })
}

fn resolve_output(job: &Job, base: &Path) -> Result<Output> {
    job.validate()?;
    if job.destination_kind == DestinationKind::Nas {
        nas::validate_path(&job.destination)?;
    }
    let destination = resolve_directory(base, &job.destination).context("backup destination")?;
    Ok(Output {
        share: if job.destination_kind == DestinationKind::Nas {
            Some(nas::open(&destination)?)
        } else {
            None
        },
        destination,
    })
}

fn resolve_sources(job: &Job, base: &Path) -> Result<Vec<PathBuf>> {
    job.validate()?;
    job.sources
        .iter()
        .map(|path| resolve_directory(base, path).context("backup source"))
        .collect()
}

fn resolve_directory(base: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(!path.as_os_str().is_empty(), "folder path is empty");
    let path = base.join(path);
    let directory = path
        .canonicalize()
        .with_context(|| format!("open folder {}", path.display()))?;
    ensure!(directory.is_dir(), "{} is not a folder", path.display());
    Ok(directory)
}

fn copy_tree(
    source: &Path,
    destination: &Path,
    exclusions: &GlobSet,
    verify: bool,
    index: usize,
    manifest: &mut integrity::Manifest,
) -> Result<()> {
    for entry in entries(source, exclusions) {
        let entry = entry?;
        let target = destination.join(&entry.relative);
        if entry.directory {
            fs::create_dir(&target)
                .with_context(|| format!("create backup folder {}", target.display()))?;
            manifest.push(index, &entry.relative, None);
        } else {
            let input = File::open(&entry.path)
                .with_context(|| format!("open {}", entry.path.display()))?;
            let output = File::create_new(&target)
                .with_context(|| format!("create backup file {}", target.display()))?;
            let checksum = integrity::copy(input, output).with_context(|| {
                format!("copy {} to {}", entry.path.display(), target.display())
            })?;
            if verify {
                let saved = integrity::copy(File::open(&target)?, io::sink())?;
                ensure!(
                    saved == checksum,
                    "verify copied backup file {}",
                    target.display()
                );
            }
            manifest.push(index, &entry.relative, Some(checksum));
        }
    }

    Ok(())
}

pub struct Entry {
    pub path: PathBuf,
    pub relative: PathBuf,
    pub directory: bool,
}

pub fn entries<'a>(
    source: &'a Path,
    exclusions: &'a GlobSet,
) -> impl Iterator<Item = Result<Entry>> + 'a {
    WalkDir::new(source)
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            entry.depth() == 0
                || (!recovery::generated_recovery_name(entry.file_name())
                    && entry
                        .path()
                        .strip_prefix(source)
                        .is_ok_and(|relative| !exclusions.is_match(relative)))
        })
        .map(move |entry| {
            let path = entry
                .with_context(|| format!("read source tree {}", source.display()))?
                .into_path();
            let relative = path.strip_prefix(source)?.to_owned();
            let metadata = fs::symlink_metadata(&path)
                .with_context(|| format!("read metadata for {}", path.display()))?;
            ensure!(
                !is_redirected(&metadata),
                "source contains a symbolic link or reparse point at {}",
                path.display()
            );
            ensure!(
                metadata.is_dir() || metadata.is_file(),
                "unsupported file type at {}",
                path.display()
            );
            Ok(Entry {
                path,
                relative,
                directory: metadata.is_dir(),
            })
        })
}

fn is_redirected(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }

    metadata.is_symlink()
}
