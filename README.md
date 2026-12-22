# NNBackup

<img src="assets/nnbackup.svg" width="96" height="96" alt="NNBackup icon">

No Nonsense Backup automatically backs up your files on Windows or Linux to a local drive, a NAS share, or a remote server over SSH. No cloud service or subscription required.

## Planned OS support

- **Windows desktop.** Windows 10 and later.
- **Windows Server.** Windows Server 2016 and later.
- **Linux.** All distribution releases with active long-term support (LTS).

Release testing prioritizes Windows editions that still receive security updates. Release notes will list the OS versions and CPU architectures tested for each release.

## Development

Install stable Rust with Cargo. From the repository root, build both executables with `cargo build --locked --workspace`.

- Open the desktop prototype with `cargo run --locked -p nnbackup-gui`. Select **Start service**, enter one absolute source folder per line and an existing destination folder, then select **Save job**. Use **Test destination** and **Run backup** to check the setup.
- Enter a positive interval in minutes to run the saved job automatically while the service is running. Leave the interval blank for manual backups. The background service keeps running when the GUI closes. The prototype stores one job per user.
- For terminal logs, start the service with `cargo run --locked -p nnbackup-service -- run` before opening the GUI. Press Ctrl+C to shut it down after the current operation.

**Simple** offers folder pickers and common schedules. **Advanced** lets you enter an exact interval, configure SSH connection details, and exclude files or folders with one source-relative glob per line, such as `**/*.tmp`. Switch tabs while editing the same job. NNBackup remembers the last tab for your account.

### Verify backups and recover files

In **Advanced**, turn on **Verify stored data after copying** to read files back and check their contents before publishing the snapshot. New backups record file checksums. Run a backup through the service once to make it available for recovery.

Use **Repair from backup** to check the tracked folders against the last completed backup for this job. To run the same check at every service startup, enable **Restore missing files when the service starts** and save the job. This opt-in setting can also restore files you deleted intentionally. Enable **Save separate recovery copies** to compare changed or unreadable files with their backed-up versions. Recovery copies appear beside the originals with a `.nnbackup-recovered-backup-*` suffix. Review them before replacing an original yourself.

Recovery checks the stored manifest and each file before publishing it. The source filesystem must support hard links for safe publication without overwriting existing files. Snapshots created before integrity tracking can still be restored by copying files manually.

For managed startup, the [example systemd user unit](packaging/linux/systemd/nnbackup.service) supervises the executable at `/usr/bin/nnbackup-service`. The Windows Service Control Manager entry point is `nnbackup-service --service`, registered as `NNBackup`. The service uses the job store of the account it runs under. Run the GUI and the prototype service under the same account to share settings.

On Linux, the [desktop launcher](packaging/linux/nnbackup.desktop) uses the SVG as `hicolor/scalable/apps/nnbackup.svg` under the install prefix's `share/icons` directory. Windows builds embed the multi-size ICO in the GUI executable.

### Run a local backup

Create a `job.toml` with existing source and destination folders. Relative paths are resolved from the job file's directory.

```toml
version = 1
sources = ["documents", "photos"]
destination = "backups"
```

Run it with `cargo run --locked -p nnbackup-service -- backup path/to/job.toml`. Each successful run creates a new `backup-*` directory in the destination, with `source-1`, `source-2`, and so on in the order listed in the job. To verify a restore, copy a backed-up file to a separate folder and compare its contents. This first implementation copies regular files and folders and stops the run on links or unsupported file types.

The [development plan](docs/development-plan.md) covers the GUI configuration flow, scheduling, and network destinations.

### Back up to a NAS share

Choose **NAS share** in the desktop app. On Windows, enter a UNC path such as `\\server\share\backups`. On Linux, mount the SMB or NFS share and enter its absolute path, such as `/mnt/nas/backups`. Grant the account running the service access to the share, then use **Test destination** before enabling a schedule.

For command-line jobs, add `destination_kind = "nas"` to the job file and use the same destination path. For a Windows UNC path in TOML, use a single-quoted string such as `'\\server\share\backups'`.

### Back up to a remote SSH server

Install the OpenSSH client and make `ssh` available on the service account's `PATH`. Choose **SSH server (SFTP)** in the desktop app. Enter an existing remote folder restricted to the backup account, the hostname, port, username, and absolute paths to the SSH private key and a `known_hosts` file. Restrict access to the key file to the service account and use a key that works without interactive prompts. Verify the server's host key before placing it in `known_hosts`, then select **Test destination**.

For command-line jobs, set `destination_kind = "ssh"` and give the job an absolute remote `destination`, such as `/backups`. Add the connection settings in a TOML section like this.

```toml
[ssh]
host = "backup.example.net"
port = 22
username = "backup"
identity_file = "/home/me/.ssh/nnbackup_key"
known_hosts = "/home/me/.ssh/known_hosts"
```

The service streams files into a separate remote staging folder and publishes `backup-*` after all transfers succeed. An interrupted connection can leave a `.nnbackup-partial-*` directory on the server. Restore files by downloading them from a completed snapshot with an SFTP client.

## License

The NNBackup documentation © 2026 by [Sayantan Bakshi](https://naamnei.dev) is licensed under [Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-nc-sa/4.0/). See [LICENSE](LICENSE) for the full terms.
