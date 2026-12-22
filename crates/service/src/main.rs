use std::env;
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc;

mod backup;
#[cfg(windows)]
mod windows;

const USAGE: &str = "Usage: nnbackup-service [run | backup <job.toml> | --help | --version]\n\n\
                     Run in the foreground with `nnbackup-service run`. Stop with Ctrl+C.\n\
                     Run a local backup with `nnbackup-service backup <job.toml>`.";

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    match (args.next().as_deref(), args.next().as_deref(), args.next()) {
        (None, None, None) => println!("{USAGE}"),
        (Some(flag), None, None) if flag == "--help" || flag == "-h" => println!("{USAGE}"),
        (Some(flag), None, None) if flag == "--version" || flag == "-V" => {
            println!("nnbackup-service {}", env!("CARGO_PKG_VERSION"));
        }
        (Some(command), None, None) if command == "run" => {
            if let Err(error) = run() {
                eprintln!("nnbackup-service: {error}");
                return ExitCode::FAILURE;
            }
        }
        (Some(command), Some(job), None) if command == "backup" => {
            match backup::run(Path::new(job)) {
                Ok(snapshot) => println!("Backup saved to {}", snapshot.display()),
                Err(error) => {
                    eprintln!("nnbackup-service: {error:#}");
                    return ExitCode::FAILURE;
                }
            }
        }
        #[cfg(windows)]
        (Some(command), None, None) if command == "--service" => {
            if let Err(error) = windows::dispatch() {
                eprintln!("nnbackup-service: {error}");
                return ExitCode::FAILURE;
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }

    ExitCode::SUCCESS
}

fn run() -> Result<(), Box<dyn Error>> {
    let (shutdown, stopped) = mpsc::sync_channel(1);
    ctrlc::set_handler(move || {
        let _ = shutdown.try_send(());
    })?;

    println!("NNBackup service started.");
    stopped.recv()?;
    println!("NNBackup service stopped.");
    Ok(())
}
