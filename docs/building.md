# Building NNBackup

Run the commands from the repository root. Each Cargo build uses the checked-in `Cargo.lock`. The GUI and service can be built separately, but build the workspace to try the **Start service** button.

## Prerequisites

Install Git and [stable Rust with rustup](https://rust-lang.org/tools/install/). Verify the active toolchain and install the two check components.

```sh
rustc --version --verbose
cargo --version
rustup component add rustfmt clippy
```

The local Windows build was verified with Rust 1.97.0. Use stable Rust for new builds.

### Windows

- **MSVC toolchain.** Install the Desktop development with C++ workload and a Windows SDK. The GUI embeds its icon using the SDK's `rc.exe`. If Cargo cannot find the tools, open a Developer PowerShell for the matching Visual Studio installation. [Rust MSVC setup](https://rust-lang.github.io/rustup/installation/windows-msvc.html)
- **GNU toolchain.** Install matching MinGW-w64 tools and make the linker, `windres`, and `ar` available. Run `Get-Command gcc, windres, ar` in PowerShell to check the tool paths. Local Windows development has used x64 GNU. [Windows resource compilation](https://docs.rs/embed-resource/latest/embed_resource/)

Check the `host` line from `rustc --version --verbose` to see which set of build tools applies.

### Linux

Install the distribution's native compiler and linker. On Debian or Ubuntu, the following installs the standard build tools.

```sh
sudo apt-get install build-essential pkg-config
```

The GUI uses an X11 or Wayland desktop session. The folder picker uses the XDG Desktop Portal and an installed backend for the desktop. Terminal-only backup commands run in the service executable. [Folder picker requirements](https://docs.rs/rfd/0.18.0/rfd/#linux--bsd-backends)

OpenSSH is a runtime prerequisite for SSH backup jobs on either OS. The `ssh` executable must be on the service account's `PATH`.

## Compile from the command line

| Build | Command |
| --- | --- |
| GUI and service for development | `cargo build --locked --workspace` |
| GUI and service with optimizations | `cargo build --locked --release --workspace` |
| Service only | `cargo build --locked -p nnbackup-service` |

Development builds go to `target/debug/`. Optimized builds go to `target/release/`. The deliverables are `nnbackup-gui` and `nnbackup-service`, with `.exe` extensions on Windows. If you specify `--target`, Cargo inserts the target triple into the output path. Keep the two executables from the same build together so the GUI can start its sibling service executable. [Cargo build options](https://doc.rust-lang.org/cargo/commands/cargo-build.html)

To run the optimized GUI after building the workspace, use `./target/release/nnbackup-gui` on Linux or `.\target\release\nnbackup-gui.exe` in Windows PowerShell. Use `cargo run --locked -p nnbackup-service -- --help` to list supported service commands.

## Run the checks

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

[GitHub Actions](../.github/workflows/build.yml) runs these checks and a native build on standard Windows and Ubuntu runners. For a public repository, these standard runners are included on GitHub Free. The workflow uses read-only repository permissions and runs without signing credentials. Select **Run workflow** and enable **Also build optimized executables** to run a backup smoke test with the optimized service and download the executables for each platform from the completed run. [GitHub Actions billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions)

The CI jobs check compilation and automated tests. Installed service startup, live network destinations, and restore on the planned OS versions are covered by the [release test plan](development-plan.md#release-checks).
