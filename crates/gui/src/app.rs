use std::env;
use std::fmt;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, text, text_editor, text_input,
};
use iced::{Alignment, Element, Fill, Subscription, Task, time};
use nnbackup_core::{
    DestinationKind, GuiMode, Job, Operation, RecoveryOptions, Settings, SshSettings, State, Store,
    now,
};

#[derive(Clone, Debug)]
pub enum Message {
    Mode(GuiMode),
    Schedule(Schedule),
    Sources(text_editor::Action),
    Exclude(text_editor::Action),
    Browse(FolderField),
    Folder(FolderField, Option<PathBuf>),
    Destination(String),
    DestinationKind(DestinationKind),
    Ssh(SshField, String),
    Interval(String),
    VerifyBackup(bool),
    RepairOnStart(bool),
    ReviewChanges(bool),
    Save,
    Run(Operation),
    StartService,
    Refresh,
}

#[derive(Clone, Copy, Debug)]
pub enum FolderField {
    Source,
    Destination,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Manual,
    Hourly,
    Daily,
    Weekly,
    Custom,
}

impl Schedule {
    fn from_interval(value: &str) -> Self {
        match value.trim() {
            "" => Self::Manual,
            "60" => Self::Hourly,
            "1440" => Self::Daily,
            "10080" => Self::Weekly,
            _ => Self::Custom,
        }
    }

    fn interval(self) -> Option<&'static str> {
        match self {
            Self::Manual => Some(""),
            Self::Hourly => Some("60"),
            Self::Daily => Some("1440"),
            Self::Weekly => Some("10080"),
            Self::Custom => None,
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Manual => "Manual",
            Self::Hourly => "Every hour",
            Self::Daily => "Every day",
            Self::Weekly => "Every week",
            Self::Custom => "Custom interval",
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SshField {
    Host,
    Port,
    Username,
    Identity,
    KnownHosts,
}

#[derive(Default)]
struct SshInputs {
    host: String,
    port: String,
    username: String,
    identity: String,
    known_hosts: String,
}

impl SshInputs {
    fn settings(&self) -> Result<SshSettings> {
        let port = self.port.trim();
        Ok(SshSettings {
            host: self.host.trim().to_owned(),
            port: if port.is_empty() {
                SshSettings::default_port()
            } else {
                port.parse::<NonZeroU16>()
                    .context("enter an SSH port from 1 to 65535")?
            },
            username: self.username.trim().to_owned(),
            identity_file: PathBuf::from(self.identity.trim()),
            known_hosts: PathBuf::from(self.known_hosts.trim()),
        })
    }

    fn view(&self) -> Element<'_, Message> {
        column![
            row![
                column![
                    text("SSH host"),
                    text_input("Host or IP address", &self.host)
                        .on_input(|value| Message::Ssh(SshField::Host, value))
                ]
                .spacing(5),
                column![
                    text("Port"),
                    text_input("22", &self.port)
                        .on_input(|value| Message::Ssh(SshField::Port, value))
                ]
                .spacing(5)
                .width(95),
            ]
            .spacing(8),
            text("SSH username"),
            text_input("Account on the remote host", &self.username)
                .on_input(|value| Message::Ssh(SshField::Username, value)),
            text("Private key file"),
            text_input("Absolute path to the SSH identity", &self.identity)
                .on_input(|value| Message::Ssh(SshField::Identity, value)),
            text("Known-hosts file"),
            text_input(
                "Absolute path with the verified host key",
                &self.known_hosts
            )
            .on_input(|value| Message::Ssh(SshField::KnownHosts, value)),
        ]
        .spacing(7)
        .into()
    }
}

pub struct App {
    store: Store,
    state: State,
    sources: text_editor::Content,
    exclude: text_editor::Content,
    mode: GuiMode,
    destination: String,
    destination_kind: DestinationKind,
    ssh: SshInputs,
    interval: String,
    verify_backup: bool,
    recovery: RecoveryOptions,
    dirty: bool,
    running: bool,
    child: Option<Child>,
    notice: Option<String>,
    state_error: Option<String>,
}

impl App {
    pub fn new(store: Store) -> Self {
        let mut app = Self {
            store,
            state: State::default(),
            sources: text_editor::Content::new(),
            exclude: text_editor::Content::new(),
            mode: GuiMode::Simple,
            destination: String::new(),
            destination_kind: DestinationKind::Local,
            ssh: SshInputs::default(),
            interval: String::new(),
            verify_backup: false,
            recovery: RecoveryOptions::default(),
            dirty: false,
            running: false,
            child: None,
            notice: None,
            state_error: None,
        };
        app.refresh();
        app.mode = app.state.gui_mode;
        app
    }

    pub fn subscription(&self) -> Subscription<Message> {
        time::every(Duration::from_secs(1)).map(|_| Message::Refresh)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let result = match message {
            Message::Mode(mode) => self.select_mode(mode),
            Message::Schedule(schedule) => {
                if let Some(interval) = schedule.interval() {
                    self.interval = interval.into();
                    self.dirty = true;
                    Ok(())
                } else {
                    self.select_mode(GuiMode::Advanced)
                }
            }
            Message::Browse(field) => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .pick_folder()
                            .await
                            .map(|folder| folder.path().to_owned())
                    },
                    move |folder| Message::Folder(field, folder),
                );
            }
            Message::Folder(field, Some(folder)) => {
                let path = folder.display().to_string();
                match field {
                    FolderField::Source => {
                        let current = self.sources.text();
                        if !current.lines().any(|line| line == path) {
                            let mut paths = current.trim_end_matches('\n').to_owned();
                            if !paths.is_empty() {
                                paths.push('\n');
                            }
                            paths.push_str(&path);
                            self.sources = text_editor::Content::with_text(&paths);
                            self.dirty = true;
                        }
                    }
                    FolderField::Destination => {
                        self.destination = path;
                        self.dirty = true;
                    }
                }
                Ok(())
            }
            Message::Folder(_, None) => Ok(()),
            Message::Sources(action) => {
                self.dirty |= action.is_edit();
                self.sources.perform(action);
                return Task::none();
            }
            Message::Exclude(action) => {
                self.dirty |= action.is_edit();
                self.exclude.perform(action);
                return Task::none();
            }
            Message::Destination(path) => {
                self.destination = path;
                self.dirty = true;
                return Task::none();
            }
            Message::DestinationKind(kind) => {
                self.destination_kind = kind;
                self.dirty = true;
                return Task::none();
            }
            Message::Ssh(field, value) => {
                match field {
                    SshField::Host => self.ssh.host = value,
                    SshField::Port => self.ssh.port = value,
                    SshField::Username => self.ssh.username = value,
                    SshField::Identity => self.ssh.identity = value,
                    SshField::KnownHosts => self.ssh.known_hosts = value,
                }
                self.dirty = true;
                return Task::none();
            }
            Message::Interval(interval) => {
                self.interval = interval;
                self.dirty = true;
                return Task::none();
            }
            Message::VerifyBackup(enabled) => {
                self.verify_backup = enabled;
                self.dirty = true;
                return Task::none();
            }
            Message::RepairOnStart(enabled) => {
                self.recovery.on_start = enabled;
                self.dirty = true;
                return Task::none();
            }
            Message::ReviewChanges(enabled) => {
                self.recovery.review_changes = enabled;
                self.dirty = true;
                return Task::none();
            }
            Message::Refresh => {
                self.refresh();
                return Task::none();
            }
            Message::Save => self.save(),
            Message::Run(operation) => self.store.request(operation).map(|state| {
                self.state = state;
                self.notice = None;
            }),
            Message::StartService => self.start_service(),
        };
        if let Err(error) = result {
            self.notice = Some(format!("{error:#}"));
        }
        Task::none()
    }

    fn select_mode(&mut self, mode: GuiMode) -> Result<()> {
        self.store.remember_mode(mode)?;
        self.mode = mode;
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        let sources = self
            .sources
            .text()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect();
        let interval = self.interval.trim();
        let interval_minutes = if interval.is_empty() {
            None
        } else {
            Some(
                interval
                    .parse::<NonZeroU32>()
                    .context("enter a positive number of minutes for the interval")?,
            )
        };
        let mut job = Job::new(
            sources,
            PathBuf::from(self.destination.trim()),
            self.destination_kind,
        );
        job.exclude = self
            .exclude
            .text()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if self.destination_kind == DestinationKind::Ssh {
            job.ssh = Some(self.ssh.settings()?);
        }
        job.verify_copy = self.verify_backup;
        self.state = self.store.save(Settings {
            job,
            interval_minutes,
            recovery: self.recovery,
        })?;
        self.dirty = false;
        self.notice = Some("Backup job saved.".into());
        Ok(())
    }

    fn refresh(&mut self) {
        self.state_error = None;
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    if !status.success() {
                        self.notice = Some(format!("The backup service exited with {status}."));
                    }
                }
                Ok(None) => {}
                Err(error) => self.state_error = Some(format!("Read service status: {error}")),
            }
        }
        match self.store.worker_running() {
            Ok(running) => self.running = running,
            Err(error) => {
                self.running = false;
                self.state_error = Some(format!("Check service connection: {error:#}"));
            }
        }
        match self.store.load() {
            Ok(state) => {
                if !self.dirty
                    && let Some(settings) = &state.settings
                {
                    let paths = settings
                        .job
                        .sources
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if self.sources.text().trim_end_matches('\n') != paths {
                        self.sources = text_editor::Content::with_text(&paths);
                    }
                    let excluded = settings.job.exclude.join("\n");
                    if self.exclude.text().trim_end_matches('\n') != excluded {
                        self.exclude = text_editor::Content::with_text(&excluded);
                    }
                    self.destination = settings.job.destination.display().to_string();
                    self.destination_kind = settings.job.destination_kind;
                    if let Some(ssh) = &settings.job.ssh {
                        self.ssh = SshInputs {
                            host: ssh.host.clone(),
                            port: ssh.port.to_string(),
                            username: ssh.username.clone(),
                            identity: ssh.identity_file.display().to_string(),
                            known_hosts: ssh.known_hosts.display().to_string(),
                        };
                    }
                    self.interval = settings
                        .interval_minutes
                        .map(|minutes| minutes.to_string())
                        .unwrap_or_default();
                    self.verify_backup = settings.job.verify_copy;
                    self.recovery = settings.recovery;
                }
                self.state = state;
            }
            Err(error) => self.state_error = Some(format!("Read backup settings: {error:#}")),
        }
    }

    fn start_service(&mut self) -> Result<()> {
        if self.child.is_some() || self.store.worker_running()? {
            return Ok(());
        }
        let gui = env::current_exe().context("locate the NNBackup executable")?;
        let filename = format!("nnbackup-service{}", env::consts::EXE_SUFFIX);
        let service = gui.with_file_name(filename);
        self.child = Some(spawn_service(&service)?);
        self.notice = None;
        Ok(())
    }

    pub fn view(&self) -> Element<'_, Message> {
        let busy = self.state.busy();
        let ready = self.running && !busy && !self.dirty && self.state.settings.is_some();
        let online = if self.running {
            "Service running"
        } else if self.child.is_some() {
            "Starting service…"
        } else {
            "Service stopped"
        };
        let hint = match self.destination_kind {
            DestinationKind::Local => "Absolute folder path",
            DestinationKind::Nas if cfg!(windows) => r"\\server\share\folder",
            DestinationKind::Nas => "/mnt/nas/folder",
            DestinationKind::Ssh => "/backups",
        };
        let advanced = self.mode == GuiMode::Advanced;
        let destination = text_input(hint, &self.destination).on_input(Message::Destination);
        let mut destination_field = row![destination].spacing(8).align_y(Alignment::Center);
        if self.destination_kind != DestinationKind::Ssh {
            destination_field = destination_field
                .push(button("Browse…").on_press(Message::Browse(FolderField::Destination)));
        }
        let mut job = column![
            row![
                text("Source folders").size(16).width(Fill),
                button("Add folder…").on_press(Message::Browse(FolderField::Source))
            ]
            .align_y(Alignment::Center),
            text_editor(&self.sources)
                .placeholder("One absolute folder path per line")
                .height(if advanced { 110 } else { 72 })
                .on_action(Message::Sources),
            text("Destination").size(16),
            pick_list(
                [
                    DestinationKind::Local,
                    DestinationKind::Nas,
                    DestinationKind::Ssh
                ],
                Some(self.destination_kind),
                Message::DestinationKind
            ),
            destination_field,
        ]
        .spacing(10);
        if self.destination_kind == DestinationKind::Ssh {
            job = if advanced {
                job.push(self.ssh.view())
            } else {
                job.push(
                    button("SSH settings")
                        .style(button::secondary)
                        .on_press(Message::Mode(GuiMode::Advanced)),
                )
            };
        }
        if advanced {
            job = job.push(
                column![
                    text("Run every (minutes)").size(16),
                    text_input("Leave blank for manual backups", &self.interval)
                        .on_input(Message::Interval),
                    text("Exclude files or folders").size(16),
                    text_editor(&self.exclude)
                        .placeholder("One source-relative pattern per line, e.g. **/*.tmp")
                        .height(82)
                        .on_action(Message::Exclude),
                    checkbox(self.verify_backup)
                        .label("Verify stored data after copying")
                        .on_toggle(Message::VerifyBackup),
                    text("File recovery").size(20),
                    checkbox(self.recovery.on_start)
                        .label("Restore missing files when the service starts")
                        .on_toggle(Message::RepairOnStart),
                    checkbox(self.recovery.review_changes)
                        .label("Save separate recovery copies for changed or unreadable files")
                        .on_toggle(Message::ReviewChanges),
                    text(if self.state.repair_available() {
                        "Recovery uses the last successful backup. Existing files are preserved."
                    } else {
                        "Run a new backup for this job to make recovery available."
                    })
                    .size(14),
                    button("Repair from backup")
                        .style(button::secondary)
                        .on_press_maybe(
                            (ready && self.state.repair_available())
                                .then_some(Message::Run(Operation::Repair))
                        ),
                ]
                .spacing(10),
            );
        } else {
            job = job.push(
                row![
                    text("Schedule").size(16),
                    pick_list(
                        [
                            Schedule::Manual,
                            Schedule::Hourly,
                            Schedule::Daily,
                            Schedule::Weekly,
                            Schedule::Custom
                        ],
                        Some(Schedule::from_interval(&self.interval)),
                        Message::Schedule
                    )
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }
        job = job.push(
            row![
                button("Save job").on_press_maybe((!busy && self.dirty).then_some(Message::Save)),
                button("Test destination")
                    .on_press_maybe(ready.then_some(Message::Run(Operation::CheckDestination))),
                button("Run backup")
                    .on_press_maybe(ready.then_some(Message::Run(Operation::Backup))),
            ]
            .spacing(8)
            .wrap(),
        );

        if let Some(notice) = &self.notice {
            job = job.push(text(notice));
        }
        if let Some(error) = &self.state_error {
            job = job.push(text(error));
        }

        let mut activity = column![text("Activity").size(22)].spacing(8);
        if let Some(operation) = self.state.active {
            activity = activity.push(text(match operation {
                Operation::CheckDestination => "Testing destination…",
                Operation::Backup => "Running backup…",
                Operation::Repair => "Checking files against the last backup…",
            }));
        } else if self.state.pending.is_some() {
            activity = activity.push(text("Waiting for the service…"));
        } else if self.running
            && let Some(next_run) = self.state.next_run
        {
            let remaining = next_run.saturating_sub(now()).div_ceil(60);
            activity = activity.push(text(format!("Next backup in {remaining} min")));
        }
        if let Some(report) = &self.state.last_report {
            let label = match (report.operation, report.success) {
                (Operation::Backup, true) => "Last backup succeeded",
                (Operation::Backup, false) => "Last backup failed",
                (Operation::CheckDestination, true) => "Destination test passed",
                (Operation::CheckDestination, false) => "Destination test failed",
                (Operation::Repair, true) => "Recovery completed",
                (Operation::Repair, false) => "Recovery needs attention",
            };
            activity = activity.push(text(label)).push(text(&report.message));
        }
        if advanced
            && self
                .state
                .last_report
                .as_ref()
                .is_some_and(|report| report.operation != Operation::Repair)
            && let Some(report) = &self.state.last_repair
        {
            activity = activity
                .push(text("Last recovery"))
                .push(text(&report.message));
        }
        if activity_has_no_entries(&self.state) {
            activity = activity.push(text("No operations yet."));
        }

        let content = column![
            text("NNBackup").size(32),
            row![
                text(online).width(Fill),
                button("Start service").on_press_maybe(
                    (!self.running && self.child.is_none()).then_some(Message::StartService)
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                button("Simple")
                    .style(if advanced {
                        button::secondary
                    } else {
                        button::primary
                    })
                    .on_press(Message::Mode(GuiMode::Simple)),
                button("Advanced")
                    .style(if advanced {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::Mode(GuiMode::Advanced)),
            ]
            .spacing(8),
            job,
            activity,
        ]
        .spacing(20)
        .max_width(620);
        scrollable(container(content).width(Fill).center_x(Fill).padding(24)).into()
    }
}

fn activity_has_no_entries(state: &State) -> bool {
    !state.busy() && state.last_report.is_none()
}

fn spawn_service(service: &Path) -> Result<Child> {
    let mut command = Command::new(service);
    command
        .arg("run")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .with_context(|| format!("start {}", service.display()))
}
