pub(crate) mod helpers;
mod segment;
mod segment_cleanup;
mod wal;
mod wal_domain_guard;
mod wal_limits;
mod wal_replay_guard;
mod wal_transaction;

#[test]
fn nofollow_opens_a_file_but_not_its_symlink() -> helpers::WalResult<()> {
    use std::{fs, os::unix::fs::DirBuilderExt};
    let dir = helpers::temp_path("nofollow")?;
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let file = dir.join("file");
    let link = dir.join("link");
    fs::File::create_new(&file)?;
    std::os::unix::fs::symlink(&file, &link)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    crate::common::add_no_follow(&mut options);
    options.open(&file)?;
    assert!(options.open(&link).is_err());
    fs::remove_file(link)?;
    fs::remove_file(file)?;
    fs::remove_dir(dir)?;
    Ok(())
}
