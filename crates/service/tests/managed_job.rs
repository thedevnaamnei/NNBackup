use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use nnbackup_core::{Job, Operation, RecoveryOptions, Settings, Store};

struct RunningService(Child);

impl Drop for RunningService {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(root: &Path) -> Result<RunningService> {
    Ok(RunningService(
        Command::new(env!("CARGO_BIN_EXE_nnbackup-service"))
            .arg("run")
            .env("NNBACKUP_STATE_DIR", root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    ))
}

fn wait_for(mut condition: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition()? {
        ensure!(
            Instant::now() < deadline,
            "the service did not finish in time"
        );
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[test]
fn service_runs_jobs_requested_through_the_shared_store() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    let destination = root.join("backups");
    let state = root.join("state");
    fs::create_dir(&source)?;
    fs::create_dir(&destination)?;
    fs::write(source.join("example.bin"), b"\x01NNBackup\xff")?;

    let store = Store::open(state.clone())?;
    let _service = start(&state)?;
    wait_for(|| store.worker_running())?;
    store.save(Settings {
        job: Job::local(vec![source], destination.clone()),
        interval_minutes: None,
        recovery: Default::default(),
    })?;

    store.request(Operation::CheckDestination)?;
    wait_for(|| {
        Ok(store
            .load()?
            .last_report
            .is_some_and(|report| report.operation == Operation::CheckDestination))
    })?;
    assert!(store.load()?.last_report.unwrap().success);
    assert!(fs::read_dir(&destination)?.next().is_none());

    store.request(Operation::Backup)?;
    wait_for(|| {
        Ok(store
            .load()?
            .last_report
            .is_some_and(|report| report.operation == Operation::Backup))
    })?;
    let report = store.load()?.last_report.unwrap();
    assert!(report.success, "{}", report.message);
    let snapshot = fs::read_dir(destination)?.next().unwrap()?.path();
    assert_eq!(
        fs::read(snapshot.join("source-1/example.bin"))?,
        b"\x01NNBackup\xff"
    );
    Ok(())
}

#[test]
fn startup_repairs_only_verified_missing_files_and_preserves_changes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    let another = root.join("another-source");
    let destination = root.join("backups");
    let state = root.join("state");
    fs::create_dir_all(source.join("folder/empty"))?;
    fs::create_dir(&another)?;
    fs::create_dir(&destination)?;
    fs::write(source.join("folder/missing.bin"), b"verified data")?;
    fs::write(source.join("changed.bin"), b"previous version")?;
    fs::write(source.join("damaged.bin"), b"original valid data")?;
    fs::write(source.join("ignore.tmp"), b"excluded")?;
    fs::write(another.join("item.bin"), b"outside the first source")?;

    let store = Store::open(state.clone())?;
    let worker = start(&state)?;
    wait_for(|| store.worker_running())?;
    let mut job = Job::local(vec![source.clone(), another.clone()], destination.clone());
    job.exclude = vec!["**/*.tmp".into()];
    job.verify_copy = true;
    store.save(Settings {
        job,
        interval_minutes: None,
        recovery: RecoveryOptions {
            on_start: true,
            review_changes: true,
        },
    })?;
    store.request(Operation::Backup)?;
    wait_for(|| Ok(store.load()?.last_snapshot.is_some()))?;
    let snapshot = store.load()?.last_snapshot.unwrap();
    let backup = destination.join(&snapshot.name);
    assert!(!backup.join("source-1/ignore.tmp").exists());
    drop(worker);

    fs::remove_file(source.join("folder/missing.bin"))?;
    fs::remove_dir(source.join("folder/empty"))?;
    fs::remove_file(another.join("item.bin"))?;
    fs::remove_dir(&another)?;
    fs::write(source.join("changed.bin"), b"intentional edit")?;
    fs::remove_file(source.join("damaged.bin"))?;
    fs::write(backup.join("source-1/damaged.bin"), b"corrupt backup data")?;

    store.request(Operation::Backup)?;
    assert_eq!(store.claim()?.unwrap().operation, Operation::Backup);
    let worker = start(&state)?;
    wait_for(|| Ok(store.load()?.last_repair.is_some()))?;
    let report = store.load()?.last_repair.unwrap();
    assert!(!report.success);
    assert!(
        report.message.contains("failed its integrity check"),
        "{}",
        report.message
    );
    assert_eq!(
        fs::read(source.join("folder/missing.bin"))?,
        b"verified data"
    );
    assert!(source.join("folder/empty").is_dir());
    assert_eq!(
        fs::read(another.join("item.bin"))?,
        b"outside the first source"
    );
    assert_eq!(fs::read(source.join("changed.bin"))?, b"intentional edit");
    assert_eq!(
        fs::read(source.join(format!("changed.bin.nnbackup-recovered-{}", snapshot.name)))?,
        b"previous version"
    );
    assert!(!source.join("damaged.bin").exists());
    assert_eq!(store.load()?.last_snapshot.unwrap().name, snapshot.name);
    drop(worker);

    fs::remove_file(source.join("folder/missing.bin"))?;
    let mut changed_manifest = fs::read(backup.join("integrity.json"))?;
    changed_manifest.push(b' ');
    fs::write(backup.join("integrity.json"), changed_manifest)?;
    let _worker = start(&state)?;
    wait_for(|| {
        Ok(store
            .load()?
            .last_repair
            .is_some_and(|report| report.message.contains("integrity manifest changed")))
    })?;
    assert!(!source.join("folder/missing.bin").exists());
    Ok(())
}
