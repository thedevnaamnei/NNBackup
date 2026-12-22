use std::fmt;
use std::net::IpAddr;
use std::num::NonZeroU16;
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    #[default]
    Local,
    Nas,
    Ssh,
}

impl fmt::Display for DestinationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Local => "Local drive",
            Self::Nas => "NAS share",
            Self::Ssh => "SSH server (SFTP)",
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SshSettings {
    pub host: String,
    #[serde(default = "SshSettings::default_port")]
    pub port: NonZeroU16,
    pub username: String,
    pub identity_file: PathBuf,
    pub known_hosts: PathBuf,
}

impl SshSettings {
    pub const fn default_port() -> NonZeroU16 {
        NonZeroU16::new(22).unwrap()
    }

    fn validate(&self) -> Result<()> {
        let is_hostname = !self.host.is_empty()
            && !self.host.starts_with('-')
            && self
                .host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte));
        ensure!(
            is_hostname || self.host.parse::<IpAddr>().is_ok(),
            "enter an SSH hostname or IP address"
        );
        ensure!(
            !self.username.is_empty() && !self.username.chars().any(char::is_control),
            "enter an SSH username"
        );
        ensure!(
            self.identity_file.is_absolute(),
            "use an absolute path for the SSH identity file"
        );
        ensure!(
            self.known_hosts.is_absolute(),
            "use an absolute path for the known-hosts file"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    version: u32,
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
    #[serde(default)]
    pub destination_kind: DestinationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub verify_copy: bool,
}

impl Job {
    pub fn local(sources: Vec<PathBuf>, destination: PathBuf) -> Self {
        Self::new(sources, destination, DestinationKind::Local)
    }

    pub fn new(
        sources: Vec<PathBuf>,
        destination: PathBuf,
        destination_kind: DestinationKind,
    ) -> Self {
        Self {
            version: FORMAT_VERSION,
            sources,
            destination,
            destination_kind,
            ssh: None,
            exclude: Vec::new(),
            verify_copy: false,
        }
    }

    pub fn parse(config: &str) -> Result<Self> {
        let job: Self = toml::from_str(config).context("parse backup job")?;
        job.validate()?;
        Ok(job)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == FORMAT_VERSION,
            "unsupported backup job version {} (expected {FORMAT_VERSION})",
            self.version
        );
        ensure!(!self.sources.is_empty(), "add at least one source folder");
        ensure!(
            self.sources.iter().all(|path| !path.as_os_str().is_empty()),
            "source folder path is empty"
        );
        ensure!(
            !self.destination.as_os_str().is_empty(),
            "destination folder path is empty"
        );
        if self.destination_kind == DestinationKind::Ssh {
            self.ssh
                .as_ref()
                .context("SSH connection settings are missing")?
                .validate()?;
            ensure!(
                self.destination
                    .to_str()
                    .is_some_and(|path| path.starts_with('/') && !path.contains(['\\', '\0'])),
                "use an absolute remote folder path such as /backups"
            );
        } else {
            ensure!(
                self.ssh.is_none(),
                "SSH connection settings require an SSH destination"
            );
        }
        self.exclusions()?;
        Ok(())
    }

    pub fn exclusions(&self) -> Result<GlobSet> {
        let mut set = GlobSetBuilder::new();
        for pattern in &self.exclude {
            set.add(
                GlobBuilder::new(pattern)
                    .literal_separator(true)
                    .backslash_escape(false)
                    .build()
                    .with_context(|| format!("invalid exclusion pattern {pattern:?}"))?,
            );
        }
        set.build().context("compile file exclusion rules")
    }

    pub fn same_locations(&self, other: &Self) -> bool {
        self.sources == other.sources
            && self.destination == other.destination
            && self.destination_kind == other.destination_kind
            && self.ssh == other.ssh
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string(self).context("serialize backup job")
    }
}
