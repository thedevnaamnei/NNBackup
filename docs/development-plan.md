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

1. Define the job format and local service interface. Add local drive backups and an on-demand run that can be verified by restoring sample files.
2. Connect the Iced forms to the service for saving jobs, testing destinations, running a job, and viewing results. Add scheduling and prevent a second execution of the same job while it is running.
3. Add NAS and SFTP destinations. Test permissions, unavailable destinations, and interrupted transfers. Keep the last successful backup intact when a run fails, and record enough detail for users to diagnose the failure.
4. Package the GUI and service for Windows and Linux. Verify installation, background startup, upgrades, and backup and restore on the release test matrix.
