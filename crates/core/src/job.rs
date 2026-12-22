use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    version: u32,
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
}

impl Job {
    pub fn local(sources: Vec<PathBuf>, destination: PathBuf) -> Self {
        Self {
            version: FORMAT_VERSION,
            sources,
            destination,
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
        Ok(())
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string(self).context("serialize backup job")
    }
}
