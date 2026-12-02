//! Host primitive probe, not a storage adapter or a power-loss test.
#![forbid(unsafe_code)]

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for n in 0..64 {
            let path =
                std::env::temp_dir().join(format!("skrifheim-probe-{}-{n}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("no fresh probe directory"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["stage", "published", "moved"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn create_open_and_exclusive_ownership() -> io::Result<()> {
    let dir = Scratch::new()?;
    let path = dir.0.join("stage");
    let writer = File::create_new(&path)?;
    assert!(matches!(File::create_new(&path), Err(e) if e.kind() == ErrorKind::AlreadyExists));
    writer.try_lock()?;
    let contender = OpenOptions::new().read(true).write(true).open(&path)?;
    assert!(matches!(
        contender.try_lock(),
        Err(TryLockError::WouldBlock)
    ));
    drop(writer);
    contender.try_lock()?;
    Ok(())
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS opens a directory handle, not a normal file.
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x0200_0000)
            .open(path)?
            .sync_all()
    }
    #[cfg(not(windows))]
    File::open(path)?.sync_all()
}

#[test]
fn no_replace_publication_rename_and_directory_sync() -> io::Result<()> {
    let dir = Scratch::new()?;
    let stage = dir.0.join("stage");
    let published = dir.0.join("published");
    let moved = dir.0.join("moved");
    let mut file = File::create_new(&stage)?;
    file.write_all(b"first")?;
    file.sync_all()?;
    drop(file);
    fs::hard_link(&stage, &published)?;
    fs::remove_file(&stage)?;
    fs::write(&stage, b"second")?;
    assert!(
        matches!(fs::hard_link(&stage, &published), Err(e) if e.kind()==ErrorKind::AlreadyExists)
    );
    fs::rename(&published, &moved)?;
    sync_directory(&dir.0)?;
    assert!(!published.try_exists()?);
    assert_eq!(fs::read(moved)?, b"first");
    Ok(())
}
