# Using NNBackup

## Set up a job in the desktop app

Build and open the GUI using the [build guide](building.md), then select **Start service**. Use **Add folder** to select the files' source folders and choose a destination. Save the job and use **Test destination** before running the first backup.

- **Simple** provides folder pickers and manual, hourly, daily, or weekly schedules.
- **Advanced** lets you enter an exact interval in minutes, configure SSH, exclude files or folders, verify copies, and manage recovery. Enter one source-relative exclusion glob per line, such as `**/*.tmp`. A matched directory and its contents are skipped.

The desktop app stores one job per user and remembers the last tab. The background service continues when the GUI closes. For both processes to share the job, run them under the same account. An optional absolute `NNBACKUP_STATE_DIR` lets developers run both processes against a separate test state directory.

### Back up to a NAS share

Choose **NAS share** in the desktop app. On Windows, enter a UNC path such as `\\server\share\backups`. On Linux, mount the SMB or NFS share and enter its absolute path, such as `/mnt/nas/backups`. Grant the account running the service access to the share. Test the destination before enabling a schedule.

### Back up to a remote SSH server

Install OpenSSH on the machine running NNBackup and make `ssh` available on the service account's `PATH`. In Advanced, choose **SSH server (SFTP)** and enter an existing remote folder restricted to the backup account, the hostname, port, username, and absolute paths to the private key and `known_hosts` file. Restrict access to the private key to the service account. The key must work without interactive prompts. Verify the server's host key before adding it to `known_hosts`, then select **Test destination**.

The service streams files into a remote staging directory and publishes `backup-*` after all transfers succeed. An interrupted connection can leave a `.nnbackup-partial-*` directory on the server. Download files from a completed snapshot with an SFTP client to restore them manually.

## Verify backups and recover files

**Verify stored data after copying** reads files back and checks their contents before publishing the snapshot. Backups record file checksums regardless of this option. Run a backup through the service once to make it available for recovery.

**Repair from backup** checks tracked folders against the last completed backup for this job. **Restore missing files when the service starts** runs that check on startup. This opt-in setting can also restore intentionally deleted files. **Save separate recovery copies for changed or unreadable files** places a verified copy beside the existing file with a `.nnbackup-recovered-backup-*` suffix. Review the copy before choosing whether to replace the original.

Recovery checks the stored manifest and each file before publishing it. The source filesystem must support hard links so the service can publish recovered files without overwriting existing files. Older snapshots created before integrity tracking can be restored by copying files manually.

## Advanced command-line usage

The following commands run from the repository root. You can also use the [compiled service executable](building.md#compile-from-the-command-line) with the same arguments after `--`.

| Command | Purpose |
| --- | --- |
| `cargo run --locked -p nnbackup-service -- --help` | Show the available commands. |
| `cargo run --locked -p nnbackup-service -- --version` | Show the service version. |
| `cargo run --locked -p nnbackup-service -- run` | Run the desktop app's background service in a terminal and view its logs. Press Ctrl+C to stop after the current operation. |
| `cargo run --locked -p nnbackup-service -- backup path/to/job.toml` | Run a one-off backup from a TOML job file. |

GUI jobs use the app's per-user state. TOML job files are an alternate entry point for one-off command-line backups. They do not set a recurring schedule or register a snapshot for managed recovery.

### Run a local backup

Copy the [example job](../examples/local-backup.toml) to a test directory. Create a `source` folder and a `backups` folder next to the copy, then place a sample file in `source`. Run the `backup` command above with the path to the copied TOML file. Relative source and destination paths are resolved from the job file's directory.

Each successful run creates a new `backup-*` directory in the destination with `source-1`, `source-2`, and so on in the order listed in the job. To verify a restore, copy a backed-up file to a separate folder and compare its contents. The current copy engine handles regular files and folders. Encountering links or unsupported file types stops the run.

### TOML job reference

| Field | Value |
| --- | --- |
| `version` | `1`. |
| `sources` | A nonempty list of source folder paths. |
| `destination` | An existing folder. Use a UNC path on Windows or an absolute mounted path on Linux for a NAS. For SSH, use an absolute remote path such as `/backups`. |
| `destination_kind` | `"local"` by default, `"nas"`, or `"ssh"`. |
| `exclude` | Optional list of source-relative glob patterns. |
| `verify_copy` | Set to `true` to read back and verify copies before publishing. The default is `false`. |

For a Windows UNC path in TOML, use a single-quoted literal such as `'\\server\share\backups'`. For SSH, set `destination_kind = "ssh"` and add a connection section after the top-level job fields. The example below uses Linux paths for the SSH files.

```toml
[ssh]
host = "backup.example.net"
port = 22
username = "backup"
identity_file = "/home/me/.ssh/nnbackup_key"
known_hosts = "/home/me/.ssh/known_hosts"
```

## Managed startup and launchers

For Linux, the [example systemd user unit](../packaging/linux/systemd/nnbackup.service) expects the service executable at `/usr/bin/nnbackup-service`. The [desktop launcher](../packaging/linux/nnbackup.desktop) uses the SVG installed as `hicolor/scalable/apps/nnbackup.svg` under the install prefix's `share/icons` directory. Windows GUI builds embed the multi-size ICO in the executable.

The Windows Service Control Manager entry point is `nnbackup-service --service`, registered as `NNBackup`. A managed service uses the state and access permissions of the account it runs under.
