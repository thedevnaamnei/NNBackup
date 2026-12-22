use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Settings {
    pub job: crate::Job,
    pub interval_minutes: Option<NonZeroU32>,
    #[serde(default)]
    pub recovery: RecoveryOptions,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct RecoveryOptions {
    pub on_start: bool,
    pub review_changes: bool,
}

impl Settings {
    fn next_run(&self, from: u64) -> Option<u64> {
        self.interval_minutes
            .map(|interval| from + u64::from(interval.get()) * 60)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Operation {
    CheckDestination,
    Backup,
    Repair,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Report {
    pub operation: Operation,
    pub success: bool,
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct State {
    #[serde(default)]
    pub gui_mode: GuiMode,
    pub settings: Option<Settings>,
    pub next_run: Option<u64>,
    pub pending: Option<Operation>,
    pub active: Option<Operation>,
    pub last_report: Option<Report>,
    #[serde(default)]
    pub last_repair: Option<Report>,
    #[serde(default)]
    pub last_snapshot: Option<SnapshotReceipt>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SnapshotReceipt {
    pub name: String,
    pub job: crate::Job,
    pub manifest_size: u64,
    pub manifest_digest: [u8; 32],
}

pub struct Work {
    pub operation: Operation,
    pub settings: Settings,
    pub snapshot: Option<SnapshotReceipt>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum GuiMode {
    #[default]
    Simple,
    Advanced,
}

impl State {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.active.is_some()
    }

    pub fn repair_available(&self) -> bool {
        self.repair_snapshot().is_some()
    }

    fn repair_snapshot(&self) -> Option<&SnapshotReceipt> {
        let settings = self.settings.as_ref()?;
        self.last_snapshot
            .as_ref()
            .filter(|snapshot| snapshot.job.same_locations(&settings.job))
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn discover() -> Result<Self> {
        if let Some(root) = std::env::var_os("NNBACKUP_STATE_DIR") {
            return Self::open(PathBuf::from(root));
        }
        let dirs = ProjectDirs::from("dev", "Naamnei", "NNBackup")
            .context("find the current user's application directory")?;
        Self::open(
            dirs.state_dir()
                .unwrap_or_else(|| dirs.data_local_dir())
                .to_owned(),
        )
    }

    pub fn open(root: PathBuf) -> Result<Self> {
        ensure!(
            root.is_absolute(),
            "the state directory must be an absolute path"
        );
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&root)
            .with_context(|| format!("create state directory {}", root.display()))?;
        Ok(Self { root })
    }

    pub fn load(&self) -> Result<State> {
        let lock = self.open_lock("state.lock")?;
        lock.lock_shared().context("read lock for backup state")?;
        self.load_unlocked()
    }

    pub fn remember_mode(&self, mode: GuiMode) -> Result<()> {
        self.update(|state| {
            state.gui_mode = mode;
            Ok(())
        })
    }

    pub fn save(&self, settings: Settings) -> Result<State> {
        settings.job.validate()?;
        ensure!(
            settings
                .job
                .sources
                .iter()
                .all(|source| source.is_absolute()),
            "use absolute paths for the source folders"
        );
        ensure!(
            settings.job.destination_kind == crate::DestinationKind::Ssh
                || settings.job.destination.is_absolute(),
            "use an absolute path for the destination folder"
        );
        self.update(|state| {
            ensure!(!state.busy(), "wait for the current operation to finish");
            if state
                .settings
                .as_ref()
                .is_some_and(|previous| !previous.job.same_locations(&settings.job))
            {
                state.last_repair = None;
            }
            state.next_run = settings.next_run(now());
            state.settings = Some(settings);
            state.last_report = None;
            Ok(state.clone())
        })
    }

    pub fn request(&self, operation: Operation) -> Result<State> {
        self.update(|state| {
            ensure!(state.settings.is_some(), "save a backup job first");
            ensure!(!state.busy(), "wait for the current operation to finish");
            if operation == Operation::Repair {
                ensure!(
                    state.repair_available(),
                    "run a new backup for these folders before repairing files"
                );
            }
            state.pending = Some(operation);
            Ok(state.clone())
        })
    }

    pub fn start_worker(&self) -> Result<File> {
        let lock = self
            .try_worker_lock()?
            .context("the backup service is already running")?;
        if let Some(operation) = self.load()?.active {
            self.finish(
                Report {
                    operation,
                    success: false,
                    message: "The service stopped before the operation completed.".into(),
                },
                None,
            )?;
        }
        Ok(lock)
    }

    pub fn worker_running(&self) -> Result<bool> {
        Ok(self.try_worker_lock()?.is_none())
    }

    pub fn claim_startup_repair(&self) -> Result<Option<Work>> {
        let state = self.load()?;
        if !state.repair_available()
            || !state
                .settings
                .as_ref()
                .is_some_and(|settings| settings.recovery.on_start)
        {
            return Ok(None);
        }
        self.update(|state| {
            ensure!(state.active.is_none(), "another operation is active");
            let Some(settings) = state
                .settings
                .clone()
                .filter(|settings| settings.recovery.on_start)
            else {
                return Ok(None);
            };
            let Some(snapshot) = state.repair_snapshot().cloned() else {
                return Ok(None);
            };
            state.active = Some(Operation::Repair);
            if state.pending == Some(Operation::Repair) {
                state.pending = None;
            }
            Ok(Some(Work {
                operation: Operation::Repair,
                settings,
                snapshot: Some(snapshot),
            }))
        })
    }

    pub fn claim(&self) -> Result<Option<Work>> {
        let state = self.load()?;
        if state.pending.is_none() && state.next_run.is_none_or(|time| time > now()) {
            return Ok(None);
        }

        self.update(|state| {
            ensure!(state.active.is_none(), "another operation is active");
            let settings = state.settings.clone().context("backup job is missing")?;
            let operation = state.pending.take().or_else(|| {
                state
                    .next_run
                    .filter(|time| *time <= now())
                    .map(|_| Operation::Backup)
            });
            state.active = operation;
            Ok(operation.map(|operation| Work {
                operation,
                settings,
                snapshot: state.repair_snapshot().cloned(),
            }))
        })
    }

    pub fn finish(&self, report: Report, snapshot: Option<SnapshotReceipt>) -> Result<()> {
        self.update(|state| {
            ensure!(
                state.active == Some(report.operation),
                "the completed operation is no longer active"
            );
            if report.operation == Operation::Backup {
                state.next_run = state
                    .settings
                    .as_ref()
                    .and_then(|settings| settings.next_run(now()));
                if report.success
                    && let Some(snapshot) = snapshot
                {
                    state.last_snapshot = Some(snapshot);
                }
            }
            if report.operation == Operation::Repair {
                state.last_repair = Some(report.clone());
            }
            state.active = None;
            state.last_report = Some(report);
            Ok(())
        })
    }

    fn open_lock(&self, name: &str) -> Result<File> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(name))
            .with_context(|| format!("open {name}"))
    }

    fn try_worker_lock(&self) -> Result<Option<File>> {
        let lock = self.open_lock("worker.lock")?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(lock)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error).context("lock the backup service"),
        }
    }

    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    fn load_unlocked(&self) -> Result<State> {
        match fs::read(self.state_path()) {
            Ok(contents) => serde_json::from_slice(&contents).context("read backup state"),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(State::default()),
            Err(error) => Err(error).context("open backup state"),
        }
    }

    fn update<T>(&self, edit: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let lock = self.open_lock("state.lock")?;
        lock.lock().context("write lock for backup state")?;
        let mut state = self.load_unlocked()?;
        let result = edit(&mut state)?;
        save_atomically(&self.state_path(), &state)?;
        Ok(result)
    }
}

fn save_atomically(path: &Path, state: &State) -> Result<()> {
    let Some(parent) = path.parent() else {
        bail!("backup state path has no parent folder")
    };
    let mut staging =
        tempfile::NamedTempFile::new_in(parent).context("create staged backup state")?;
    serde_json::to_writer(staging.as_file_mut(), state).context("serialize backup state")?;
    staging.as_file().sync_all().context("flush backup state")?;
    staging.persist(path).context("replace backup state")?;
    Ok(())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_last_tab_without_changing_job_requests() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path().to_owned())?;
        assert_eq!(store.load()?.gui_mode, GuiMode::Simple);
        store.remember_mode(GuiMode::Advanced)?;
        let reopened = Store::open(directory.path().to_owned())?;
        assert_eq!(reopened.load()?.gui_mode, GuiMode::Advanced);
        assert!(!reopened.load()?.busy());
        Ok(())
    }

    #[test]
    fn a_due_backup_runs_once_and_reschedules_after_completion() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path().to_owned())?;
        let source = directory.path().join("source");
        let destination = directory.path().join("backups");
        store.save(Settings {
            job: crate::Job::local(vec![source], destination),
            interval_minutes: NonZeroU32::new(1),
            recovery: RecoveryOptions::default(),
        })?;
        assert!(store.claim()?.is_none());

        store.update(|state| {
            state.next_run = Some(now());
            Ok(())
        })?;
        let _worker = store.start_worker()?;
        assert_eq!(store.claim()?.unwrap().operation, Operation::Backup);
        assert!(store.request(Operation::Backup).is_err());
        store.finish(
            Report {
                operation: Operation::Backup,
                success: true,
                message: String::new(),
            },
            None,
        )?;
        assert!(store.load()?.next_run.unwrap() > now());
        assert!(store.claim()?.is_none());
        Ok(())
    }
}
