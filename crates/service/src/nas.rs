use std::path::{Path, PathBuf};

use anyhow::Result;

pub struct Share {
    pub root: PathBuf,
    #[cfg(target_os = "linux")]
    _directory: std::fs::File,
}

#[cfg(windows)]
pub fn validate_path(path: &Path) -> Result<()> {
    use std::path::{Component, Prefix};
    anyhow::ensure!(
        matches!(path.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))),
        r"use a UNC network share path such as \\server\share for a NAS destination"
    );
    Ok(())
}

#[cfg(not(windows))]
pub fn validate_path(path: &Path) -> Result<()> {
    anyhow::ensure!(
        path.is_absolute(),
        "use the absolute path to the mounted NAS share"
    );
    Ok(())
}

#[cfg(windows)]
pub fn open(directory: &Path) -> Result<Share> {
    validate_path(directory)?;
    Ok(Share {
        root: directory.to_owned(),
    })
}

#[cfg(target_os = "linux")]
pub fn open(path: &Path) -> Result<Share> {
    use anyhow::{Context, ensure};
    use std::fs::{self, File};
    use std::os::fd::AsRawFd;

    // Keep directory operations on the opened mount even if the mount path goes away.
    let directory =
        File::open(path).with_context(|| format!("open NAS folder {}", path.display()))?;
    let fd = directory.as_raw_fd();
    let fdinfo =
        fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).context("read NAS mount ID")?;
    let mount_id = fdinfo
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:").map(str::trim))
        .context("identify the destination mount")?;
    let mounts = fs::read("/proc/self/mountinfo").context("read mounted filesystems")?;
    let filesystem =
        mount_filesystem(&mounts, mount_id.as_bytes()).context("the NAS mount is unavailable")?;
    ensure!(
        is_network_filesystem(filesystem),
        "{} is not on a mounted SMB or NFS share",
        path.display()
    );

    Ok(Share {
        root: PathBuf::from(format!("/proc/self/fd/{fd}")),
        _directory: directory,
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn open(_: &Path) -> Result<Share> {
    anyhow::bail!("NAS destinations are supported on Windows and Linux")
}

#[cfg(any(target_os = "linux", test))]
fn mount_filesystem<'a>(mounts: &'a [u8], id: &[u8]) -> Option<&'a [u8]> {
    mounts.split(|byte| *byte == b'\n').find_map(|line| {
        let mut fields = line.split(|byte| *byte == b' ');
        (fields.next()? == id).then_some(())?;
        fields.find(|field| *field == b"-")?;
        fields.next()
    })
}

#[cfg(any(target_os = "linux", test))]
fn is_network_filesystem(filesystem: &[u8]) -> bool {
    matches!(filesystem, b"cifs" | b"smb3" | b"nfs" | b"nfs4")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_filesystem_by_open_mount_id() {
        let info = b"31 1 1:1 / / rw - ext4 /dev/sda rw\n\
                     48 31 0:3 / /mnt/files\\040backup rw shared:2 - cifs //server/share rw\n\
                     50 31 0:5 / /mnt/archive rw - nfs4 server:/archive rw\n";
        assert!(is_network_filesystem(
            mount_filesystem(info, b"48").unwrap()
        ));
        assert!(is_network_filesystem(
            mount_filesystem(info, b"50").unwrap()
        ));
        assert!(!is_network_filesystem(
            mount_filesystem(info, b"31").unwrap()
        ));
        assert_eq!(mount_filesystem(info, b"49"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_nas_requires_a_unc_share() {
        assert!(validate_path(Path::new(r"\\server\share\backups")).is_ok());
        assert!(validate_path(Path::new(r"\\?\UNC\server\share\backups")).is_ok());
        assert!(validate_path(Path::new(r"X:\backups")).is_err());
    }
}
