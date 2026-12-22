use std::fs::{self, File, Metadata};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use globset::GlobSet;
use nnbackup_core::{DestinationKind, Job};
use walkdir::WalkDir;

use crate::{nas, ssh};

const STAGING_PREFIX: &str = ".nnbackup-partial-";

pub fn run_file(job_path: &Path) -> Result<String> {
    let config = fs::read_to_string(job_path)
        .with_context(|| format!("read job file {}", job_path.display()))?;
    let job = Job::parse(&config)?;
    let base = job_path.parent().unwrap_or_else(|| Path::new("."));
    run_config(&job, base, &config)
}

pub fn run(job: &Job) -> Result<String> {
    run_config(job, Path::new("."), &job.to_toml()?)
}

fn run_config(job: &Job, base: &Path, config: &str) -> Result<String> {
    if job.destination_kind == DestinationKind::Ssh {
        return ssh::run(job, &resolve_sources(job, base)?, config);
    }
    Ok(copy_snapshot(job, base, config)?.display().to_string())
}

pub fn check_destination(job: &Job) -> Result<()> {
    if job.destination_kind == DestinationKind::Ssh {
        resolve_sources(job, Path::new("."))?;
        return ssh::check_destination(job);
    }
    let paths = resolve_paths(job, Path::new("."))?;
    let destination = paths.destination.display();
    let mut probe = tempfile::Builder::new()
        .prefix(".nnbackup-check-")
        .tempfile_in(paths.output_root())
        .with_context(|| format!("create a test file in {destination}"))?;
    probe
        .write_all(b"NNBackup destination check")
        .with_context(|| format!("write a test file in {destination}"))?;
    probe.close().context("remove destination test file")
}

fn copy_snapshot(job: &Job, base: &Path, config: &str) -> Result<PathBuf> {
    let paths = resolve_paths(job, base)?;
    let staging = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(paths.output_root())
        .with_context(|| {
            format!(
                "create staging directory in {}",
                paths.destination.display()
            )
        })?;

    let exclusions = job.exclusions()?;
    for (index, source) in paths.sources.iter().enumerate() {
        let folder = staging.path().join(format!("source-{}", index + 1));
        copy_tree(source, &folder, &exclusions)?;
    }
    fs::write(staging.path().join("job.toml"), config).context("save snapshot job file")?;

    let id = staging
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(STAGING_PREFIX))
        .context("identify staging directory")?;
    let name = format!("backup-{id}");
    let snapshot = paths.output_root().join(&name);
    let display_path = paths.destination.join(&name);
    ensure!(
        !snapshot.try_exists()?,
        "snapshot path {} already exists",
        display_path.display()
    );
    fs::rename(staging.path(), &snapshot)
        .with_context(|| format!("publish snapshot {}", display_path.display()))?;
    let _ = staging.keep();

    Ok(display_path)
}

struct Paths {
    sources: Vec<PathBuf>,
    destination: PathBuf,
    share: Option<nas::Share>,
}

impl Paths {
    fn output_root(&self) -> &Path {
        self.share
            .as_ref()
            .map_or(&self.destination, |share| &share.root)
    }
}

fn resolve_paths(job: &Job, base: &Path) -> Result<Paths> {
    job.validate()?;
    if job.destination_kind == DestinationKind::Nas {
        nas::validate_path(&job.destination)?;
    }
    let destination = resolve_directory(base, &job.destination).context("backup destination")?;
    let sources = resolve_sources(job, base)?;
    for source in &sources {
        ensure!(
            !destination.starts_with(source),
            "destination {} is inside source {}",
            destination.display(),
            source.display()
        );
    }
    Ok(Paths {
        sources,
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

fn copy_tree(source: &Path, destination: &Path, exclusions: &GlobSet) -> Result<()> {
    for entry in entries(source, exclusions) {
        let entry = entry?;
        let target = destination.join(&entry.relative);
        if entry.directory {
            fs::create_dir(&target)
                .with_context(|| format!("create backup folder {}", target.display()))?;
        } else {
            let mut input = File::open(&entry.path)
                .with_context(|| format!("open {}", entry.path.display()))?;
            let mut output = File::create_new(&target)
                .with_context(|| format!("create backup file {}", target.display()))?;
            io::copy(&mut input, &mut output).with_context(|| {
                format!("copy {} to {}", entry.path.display(), target.display())
            })?;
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
                || entry
                    .path()
                    .strip_prefix(source)
                    .is_ok_and(|relative| !exclusions.is_match(relative))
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
