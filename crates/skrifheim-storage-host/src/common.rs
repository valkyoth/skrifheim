use std::{fs::File, io, path::Path};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "illumos",
        target_os = "solaris",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
compile_error!("skrifheim-storage-host: no reviewed adapter for this Unix platform");

const _: () = assert!(
    usize::BITS >= 32,
    "skrifheim-storage-host requires at least a 32-bit address space"
);

#[cfg(unix)]
pub(crate) fn add_no_follow(options: &mut std::fs::OpenOptions) {
    options.custom_flags(libc::O_NOFOLLOW);
}

#[cfg(unix)]
pub(crate) fn require_explicit_parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "path must include an explicit parent directory for durable fsync",
            )
        })
}

#[cfg(unix)]
pub(crate) fn fsync_parent_dir(path: &Path) -> io::Result<()> {
    let parent = require_explicit_parent(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
