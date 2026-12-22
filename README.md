# NNBackup

<img src="assets/nnbackup.svg" width="96" height="96" alt="NNBackup icon">

No Nonsense Backup automatically backs up your files on Windows or Linux to a local drive, a NAS share, or a remote server over SSH. No cloud service or subscription required.

NNBackup is a development preview available to build from source. Installers are in development.

## Planned OS support

- **Windows desktop.** Windows 10 and later.
- **Windows Server.** Windows Server 2016 and later.
- **Linux.** All distribution releases with active long-term support (LTS).

Release notes will list the OS versions and CPU architectures verified for each release.

## Try the preview

Install [the build prerequisites](docs/building.md#prerequisites), then run these commands from the repository root.

```sh
cargo build --locked --workspace
cargo run --locked -p nnbackup-gui
```

1. Open the **Simple** tab and select **Start service**.
2. Choose the folders you want to back up, pick a destination, and select **Save job**.
3. Select **Test destination**, then **Run backup**. Set a schedule when you want backups to run automatically.

The **Advanced** tab gives you more control over scheduling, SSH destinations, exclusions, verification, and recovery. Backups keep running when the window closes while the service is running.

## Documentation and contributing

- [Build guide](docs/building.md) for Windows and Linux prerequisites, Cargo commands, and hosted checks.
- [Usage guide](docs/usage.md) for desktop setup, backup destinations, recovery, and advanced command-line usage.
- [Development plan](docs/development-plan.md) for the workspace layout and release checks still to complete.
- [Contributing](CONTRIBUTING.md) for the local checks and details that help reproduce a bug.

## License

The NNBackup documentation © 2026 by [Sayantan Bakshi](https://naamnei.dev) is licensed under [Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-nc-sa/4.0/). See [LICENSE](LICENSE) for the full terms.
