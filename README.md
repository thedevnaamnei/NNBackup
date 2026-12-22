# NNBackup
No Nonsense Backup automatically backs up your files on Windows or Linux to a local drive, a NAS share, or a remote server over SSH. No cloud service or subscription required.

## Planned OS support

- **Windows desktop.** Windows 10 and later.
- **Windows Server.** Windows Server 2016 and later.
- **Linux.** All distribution releases with active long-term support (LTS).

Release testing prioritizes Windows editions that still receive security updates. Release notes will list the OS versions and CPU architectures tested for each release.

## Development

Install stable Rust with Cargo. From the repository root, build both executables with `cargo build --locked --workspace`.

- Open the desktop prototype with `cargo run --locked -p nnbackup-gui`.
- Start the service in the foreground with `cargo run --locked -p nnbackup-service -- run`. Press Ctrl+C to stop it.

The service can also run in the background. On Windows, register it with the Service Control Manager as `NNBackup` and pass `--service` to the executable. On Linux, the [example systemd user unit](packaging/linux/systemd/nnbackup.service) supervises the same executable and expects it at `/usr/bin/nnbackup-service`.

The [development plan](docs/development-plan.md) covers job configuration, scheduling, and backup destinations.

## License

The NNBackup documentation © 2026 by [Sayantan Bakshi](https://naamnei.dev) is licensed under [Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-nc-sa/4.0/). See [LICENSE](LICENSE) for the full terms.
