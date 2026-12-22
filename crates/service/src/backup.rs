use std::fs::{self, File, Metadata};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use nnbackup_core::{DestinationKind, Job};
use walkdir::WalkDir;

use crate::nas;

const STAGING_PREFIX: &str = ".nnbackup-partial-";

pub fn run_file(job_path: &Path) -> Result<PathBuf> {
    let config = fs::read_to_string(job_path)
        .with_context(|| format!("read job file {}", job_path.display()))?;
    let job = Job::parse(&config)?;
    let base = job_path.parent().unwrap_or_else(|| Path::new("."));
    copy_snapshot(&job, base, &config)
}

pub fn run(job: &Job) -> Result<PathBuf> {
    copy_snapshot(job, Path::new("."), &job.to_toml()?)
}

pub fn check_destination(job: &Job) -> Result<()> {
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

    for (index, source) in paths.sources.iter().enumerate() {
        let folder = staging.path().join(format!("source-{}", index + 1));
        copy_tree(source, &folder)?;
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
    let mut sources = Vec::with_capacity(job.sources.len());
    for source in &job.sources {
        let source = resolve_directory(base, source).context("backup source")?;
        ensure!(
            !destination.starts_with(&source),
            "destination {} is inside source {}",
            destination.display(),
            source.display()
        );
        sources.push(source);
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

fn resolve_directory(base: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(!path.as_os_str().is_empty(), "folder path is empty");
    let path = base.join(path);
    let directory = path
        .canonicalize()
        .with_context(|| format!("open folder {}", path.display()))?;
    ensure!(directory.is_dir(), "{} is not a folder", path.display());
    Ok(directory)
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    for entry in WalkDir::new(source).follow_links(false) {
        let entry = entry.with_context(|| format!("read source tree {}", source.display()))?;
        let path = entry.path();
        let relative = path.strip_prefix(source)?;
        let target = destination.join(relative);
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("read metadata for {}", path.display()))?;

        ensure!(
            !is_redirected(&metadata),
            "source contains a symbolic link or reparse point at {}",
            path.display()
        );
        if metadata.is_dir() {
            fs::create_dir(&target)
                .with_context(|| format!("create backup folder {}", target.display()))?;
        } else {
            ensure!(
                metadata.is_file(),
                "unsupported file type at {}",
                path.display()
            );
            let mut input = File::open(path).with_context(|| format!("open {}", path.display()))?;
            let mut output = File::create_new(&target)
                .with_context(|| format!("create backup file {}", target.display()))?;
            io::copy(&mut input, &mut output)
                .with_context(|| format!("copy {} to {}", path.display(), target.display()))?;
        }
    }

    Ok(())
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
