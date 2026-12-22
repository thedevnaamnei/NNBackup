use std::env;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use iced::widget::{
    button, column, container, pick_list, row, scrollable, text, text_editor, text_input,
};
use iced::{Alignment, Element, Fill, Subscription, time};
use nnbackup_core::{DestinationKind, Job, Operation, Settings, SshSettings, State, Store, now};

#[derive(Clone, Debug)]
pub enum Message {
    Sources(text_editor::Action),
    Destination(String),
    DestinationKind(DestinationKind),
    Ssh(SshField, String),
    Interval(String),
    Save,
    Run(Operation),
    StartService,
    Refresh,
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
    destination: String,
    destination_kind: DestinationKind,
    ssh: SshInputs,
    interval: String,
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
            destination: String::new(),
            destination_kind: DestinationKind::Local,
            ssh: SshInputs::default(),
            interval: String::new(),
            dirty: false,
            running: false,
            child: None,
            notice: None,
            state_error: None,
        };
        app.refresh();
        app
    }

    pub fn subscription(&self) -> Subscription<Message> {
        time::every(Duration::from_secs(1)).map(|_| Message::Refresh)
    }

    pub fn update(&mut self, message: Message) {
        let result = match message {
            Message::Sources(action) => {
                self.dirty |= action.is_edit();
                self.sources.perform(action);
                return;
            }
            Message::Destination(path) => {
                self.destination = path;
                self.dirty = true;
                return;
            }
            Message::DestinationKind(kind) => {
                self.destination_kind = kind;
                self.dirty = true;
                return;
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
                return;
            }
            Message::Interval(interval) => {
                self.interval = interval;
                self.dirty = true;
                return;
            }
            Message::Refresh => {
                self.refresh();
                return;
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
        if self.destination_kind == DestinationKind::Ssh {
            job.ssh = Some(self.ssh.settings()?);
        }
        self.state = self.store.save(Settings {
            job,
            interval_minutes,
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
        let mut job = column![
            text("Source folders").size(16),
            text_editor(&self.sources)
                .placeholder("One absolute folder path per line")
                .height(110)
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
            text_input(hint, &self.destination).on_input(Message::Destination),
        ]
        .spacing(10);
        if self.destination_kind == DestinationKind::Ssh {
            job = job.push(self.ssh.view());
        }
        job = job.push(
            column![
                text("Run every (minutes)").size(16),
                text_input("Leave blank for manual backups", &self.interval)
                    .on_input(Message::Interval),
                row![
                    button("Save job")
                        .on_press_maybe((!busy && self.dirty).then_some(Message::Save)),
                    button("Test destination")
                        .on_press_maybe(ready.then_some(Message::Run(Operation::CheckDestination))),
                    button("Run backup")
                        .on_press_maybe(ready.then_some(Message::Run(Operation::Backup))),
                ]
                .spacing(8)
                .wrap(),
            ]
            .spacing(10),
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
            };
            activity = activity.push(text(label)).push(text(&report.message));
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
