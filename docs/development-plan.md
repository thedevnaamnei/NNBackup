# NNBackup development plan

NNBackup has two Rust executables. The Iced desktop app lets users configure backup jobs, test destinations, and see recent results. The background service validates and runs jobs independently of the GUI. The [README](../README.md#planned-os-support) lists the platform targets.

## Repository layout

| Path | Purpose |
| --- | --- |
| [`crates/core`](../crates/core) | Shared job types, per-user state, scheduling, and coordination between the desktop app and service. |
| [`crates/gui`](../crates/gui) | Desktop app and Windows icon build. |
| [`crates/service`](../crates/service) | Worker, command-line entry points, backup destinations, and recovery. |
| [`assets`](../assets) | Project icon sources and desktop assets. |
| [`packaging`](../packaging) | Linux desktop launcher and sample systemd user unit. |
| [`examples`](../examples) | Example configurations for the advanced command-line workflow. |

The workspace root [Cargo manifest](../Cargo.toml) and lockfile drive builds for both executables. See the [build and test commands](building.md).

## Job configuration

A job specifies its source folders, destination, and schedule. The GUI and service coordinate through a shared state directory for the user. The service tests destination access using the same account and settings it uses for scheduled runs. The service also exposes a one-off command-line backup entry point.

| Destination | Configuration |
| --- | --- |
| Local drive | Destination folder on an internal or removable drive. |
| NAS share | A UNC share path on Windows or a mounted SMB or NFS share on Linux. The share must be accessible to the account running the service. [Windows service share access](https://learn.microsoft.com/en-us/windows/win32/services/services-and-redirected-drives) |
| SSH server | Host, port, username, remote folder, and an authentication reference. Use SFTP over SSH through an established client or library. Verify the host key and keep private keys and passwords out of job definitions and logs. [SFTP manual](https://man.openbsd.org/sftp), [SSH host-key settings](https://man.openbsd.org/ssh_config#StrictHostKeyChecking) |

## Current preview

The preview includes Simple and Advanced desktop modes, one saved job per user, local/NAS/SSH destinations, on-demand and scheduled backup runs, and opt-in recovery. The automated tests cover local snapshots and startup recovery. The SSH transport and recovery have also been exercised against an isolated SFTP server. [Usage and limitations](usage.md)

## Release checks

1. Package both executables for Windows and Linux. Verify clean install, service startup, upgrade with saved jobs, and uninstall with user backups preserved.
2. Run backup and restore on each OS and architecture listed in the release notes. Include a live NAS, interrupted writes, and restart after an incomplete backup.
3. Decide the software distribution terms and include the appropriate third-party notices. Sign and timestamp Windows release binaries and the installer before publishing.
