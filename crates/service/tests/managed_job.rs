use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use nnbackup_core::{Job, Operation, Settings, Store};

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
