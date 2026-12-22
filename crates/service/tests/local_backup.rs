use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Output};

fn backup(workspace: &Path) -> io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_nnbackup-service"))
        .current_dir(workspace)
        .args(["backup", "job.toml"])
        .output()
}

#[test]
fn repeated_backups_preserve_restorable_copies() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir_all(root.join("docs/empty"))?;
    fs::create_dir(root.join("photos"))?;
    fs::create_dir(root.join("backups"))?;
    fs::write(root.join("docs/item.bin"), b"\x00\x01original\xff")?;
    fs::write(root.join("photos/item.bin"), b"other folder")?;
    fs::write(
        root.join("job.toml"),
        "version = 1\nsources = ['docs', 'photos']\ndestination = 'backups'\n",
    )?;

    let first = backup(root)?;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let snapshots = fs::read_dir(root.join("backups"))?.collect::<io::Result<Vec<_>>>()?;
    assert_eq!(snapshots.len(), 1);
    let snapshot = snapshots[0].path();
    assert!(snapshot.join("source-1/empty").is_dir());
    assert_eq!(
        fs::read(snapshot.join("source-2/item.bin"))?,
        b"other folder"
    );

    fs::write(root.join("docs/item.bin"), b"modified")?;
    let second = backup(root)?;
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let snapshots = fs::read_dir(root.join("backups"))?.collect::<io::Result<Vec<_>>>()?;
    assert_eq!(snapshots.len(), 2);
    let new_snapshot = snapshots
        .iter()
        .find(|entry| entry.path() != snapshot)
        .unwrap();
    assert_eq!(
        fs::read(new_snapshot.path().join("source-1/item.bin"))?,
        b"modified"
    );

    fs::copy(
        snapshot.join("source-1/item.bin"),
        root.join("restored.bin"),
    )?;
    assert_eq!(
        fs::read(root.join("restored.bin"))?,
        b"\x00\x01original\xff"
    );
    Ok(())
}

#[test]
fn destination_inside_source_is_rejected_before_copying() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir_all(root.join("source/backups"))?;
    fs::write(
        root.join("job.toml"),
        "version = 1\nsources = ['source']\ndestination = 'source/backups'\n",
    )?;

    let output = backup(root)?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is inside source"));
    assert!(fs::read_dir(root.join("source/backups"))?.next().is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn unreadable_file_leaves_previous_snapshot_intact() -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("source"))?;
    fs::create_dir(root.join("backups"))?;
    let source_file = root.join("source/locked.txt");
    fs::write(&source_file, b"last successful copy")?;
    fs::write(
        root.join("job.toml"),
        "version = 1\nsources = ['source']\ndestination = 'backups'\n",
    )?;
    assert!(backup(root)?.status.success());

    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&source_file)?;
    let failed = backup(root)?;
    drop(locked);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("locked.txt"));

    let snapshots = fs::read_dir(root.join("backups"))?.collect::<io::Result<Vec<_>>>()?;
    assert_eq!(snapshots.len(), 1);
    assert_eq!(
        fs::read(snapshots[0].path().join("source-1/locked.txt"))?,
        b"last successful copy"
    );
    Ok(())
}
