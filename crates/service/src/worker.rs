use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::Result;
use nnbackup_core::{Operation, Report, Store};

use crate::backup;

pub fn run(stopped: Receiver<()>) -> Result<()> {
    let store = Store::discover()?;
    let _worker_lock = store.start_worker()?;
    println!("NNBackup service started.");

    loop {
        match stopped.recv_timeout(Duration::from_millis(500)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        if let Some((operation, job)) = store.claim()? {
            let result = match operation {
                Operation::CheckDestination => backup::check_destination(&job)
                    .map(|()| format!("Destination is writable: {}", job.destination.display())),
                Operation::Backup => {
                    backup::run(&job).map(|snapshot| format!("Backup saved to {snapshot}"))
                }
            };
            let success = result.is_ok();
            let message = result.unwrap_or_else(|error| format!("{error:#}"));
            if success {
                println!("{message}");
            } else {
                eprintln!("nnbackup-service: {message}");
            }
            store.finish(Report {
                operation,
                success,
                message,
            })?;
        }
    }

    println!("NNBackup service stopped.");
    Ok(())
}
