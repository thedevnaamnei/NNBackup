# NNBackup development plan

NNBackup has two Rust executables. The Iced desktop app lets users configure backup jobs, test destinations, and see recent results. The background service stores and validates jobs, runs backups on schedule, and records their outcomes independently of the GUI. The [README](../README.md#planned-os-support) lists the platform targets.

## Job configuration

A job specifies its source folders, destination, and schedule. The desktop app submits changes over a local connection to the service. The service tests destination access using the same account and settings it will use for scheduled runs. The GUI and a future headless command can use the same service operations.

| Destination | Configuration |
| --- | --- |
| Local drive | Destination folder on an internal or removable drive. |
| NAS share | A UNC share path on Windows or a mounted SMB or NFS share on Linux. The share must be accessible to the account running the service. [Windows service share access](https://learn.microsoft.com/en-us/windows/win32/services/services-and-redirected-drives) |
| SSH server | Host, port, username, remote folder, and an authentication reference. Use SFTP over SSH through an established client or library. Verify the host key and keep private keys and passwords out of job definitions and logs. [SFTP manual](https://man.openbsd.org/sftp), [SSH host-key settings](https://man.openbsd.org/ssh_config#StrictHostKeyChecking) |

## Implementation order

1. Deliver a local-drive prototype. Save a job from the Iced desktop app, test the destination, run manually or at an interval, and confirm that the copied files can be restored. The service owns execution and serializes operations on the job.
2. Add NAS destinations over Windows UNC paths and Linux-mounted SMB or NFS shares. Verify access as the service account, including unavailable shares and interrupted writes.
3. Add remote SSH destinations over SFTP. Verify authentication, host identity, and interrupted transfers. Preserve the last successful snapshot when a run fails.
4. Package the GUI and service for Windows and Linux. Verify installation, background startup, upgrades, and backup and restore on the release test matrix.
