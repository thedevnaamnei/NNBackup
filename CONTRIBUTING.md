# Contributing to NNBackup

Use the [build guide](docs/building.md) to set up Rust and native build tools, build both executables, and run formatting, Clippy, and the workspace tests. The [development plan](docs/development-plan.md) shows where each part of the app lives and what the preview supports.

Make changes on a branch or fork and submit a pull request with a short description and the checks you ran. For backup or recovery changes, include a small reproducible case with disposable files and describe which bytes or files should be restored.

When reporting a problem, include the commit or version, OS and architecture, destination type, steps to reproduce, and the relevant service log. Remove credentials, private file contents, and sensitive paths before sharing logs or configurations.
