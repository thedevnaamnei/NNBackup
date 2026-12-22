use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result};
use nnbackup_core::{Operation, Report, Store, Work};

use crate::backup;

pub fn run(stopped: Receiver<()>) -> Result<()> {
    let store = Store::discover()?;
    let _worker_lock = store.start_worker()?;
    println!("NNBackup service started.");

    if let Some(work) = store.claim_startup_repair()? {
        perform(&store, work)?;
    }

    loop {
        match stopped.recv_timeout(Duration::from_millis(500)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        if let Some(work) = store.claim()? {
            perform(&store, work)?;
        }
    }

    println!("NNBackup service stopped.");
    Ok(())
}

fn perform(store: &Store, work: Work) -> Result<()> {
    let job = &work.settings.job;
    let mut receipt = None;
    let outcome = match work.operation {
        Operation::CheckDestination => backup::check_destination(job).map(|()| {
            (
                true,
                format!("Destination is writable: {}", job.destination.display()),
            )
        }),
        Operation::Backup => backup::run(job).map(|snapshot| {
            receipt = Some(snapshot.receipt);
            (true, format!("Backup saved to {}", snapshot.location))
        }),
        Operation::Repair => work
            .snapshot
            .as_ref()
            .context("run a new backup before repairing files")
            .and_then(|snapshot| {
                backup::repair(job, snapshot, work.settings.recovery.review_changes)
            })
            .map(|outcome| (outcome.succeeded(), outcome.message())),
    };
    let (success, message) = outcome.unwrap_or_else(|error| (false, format!("{error:#}")));
    if success {
        println!("{message}");
    } else {
        eprintln!("nnbackup-service: {message}");
    }
    store.finish(
        Report {
            operation: work.operation,
            success,
            message,
        },
        receipt,
    )
}
