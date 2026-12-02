use std::{
    fs::{self, OpenOptions},
    io::Write,
};

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};

use skrifheim_core::SkrifheimError;
use skrifheim_crypto::EncryptionDomain;

use crate::{WalAppendOptions, WalFileError, WalFileReader, WalFileWriter};

use super::helpers::*;

#[test]
fn append_rejects_every_truncated_tail_without_modifying_it() -> WalResult<()> {
    let path = temp_path("append-tail")?;
    let body = [42; 17];
    let mut complete = header(100, &body)?.encode().to_vec();
    complete.extend_from_slice(&body);
    for end in 1..complete.len() {
        fs::write(&path, &complete[..end])?;
        assert!(
            WalFileWriter::open_append(&path, wal_domain()?, WalAppendOptions::default()).is_err()
        );
        assert_eq!(fs::read(&path)?, &complete[..end]);
    }
    *complete.last_mut().ok_or(WalFileError::PartialFrame)? ^= 1;
    fs::write(&path, &complete)?;
    assert!(WalFileWriter::open_append(&path, wal_domain()?, WalAppendOptions::default()).is_err());
    assert_eq!(fs::read(&path)?, complete);
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn materializing_reader_enforces_budget_and_stops_after_rejection() -> WalResult<()> {
    let path = temp_path("reader-budget")?;
    let body = [1, 2, 3];
    let mut encoded = header(42, &body)?.encode().to_vec();
    encoded.extend_from_slice(&body);
    fs::write(&path, encoded)?;
    let mut reader = WalFileReader::open_with_body_limit(&path, wal_domain()?, 2)?;
    assert!(matches!(
        reader.next_frame(),
        Err(WalFileError::ResourceLimitExceeded)
    ));
    assert!(matches!(reader.next_frame(), Err(WalFileError::Poisoned)));
    let mut reader = WalFileReader::open_with_body_limit(&path, wal_domain()?, 3)?;
    assert_eq!(
        reader
            .next_frame()?
            .ok_or(WalFileError::PartialFrame)?
            .encrypted_body(),
        body
    );
    assert!(reader.next_frame()?.is_none());
    assert!(matches!(
        WalFileReader::open_with_body_limit(&path, wal_domain()?, u64::MAX),
        Err(WalFileError::ResourceLimitExceeded)
    ));
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn validated_reopen_continues_receipt_offset() -> WalResult<()> {
    let path = temp_path("reopen-offset")?;
    let body = [23; 9000];
    {
        let mut writer =
            WalFileWriter::open_append(&path, wal_domain()?, WalAppendOptions::default())?;
        assert!(matches!(writer.append_frame(&header(100, &body)?, &body)?,
            crate::WalAppendOutcome::Durable(r) if r.start() == 0));
    }
    let previous_len = fs::metadata(&path)?.len();
    {
        let mut writer =
            WalFileWriter::open_append(&path, wal_domain()?, WalAppendOptions::default())?;
        assert!(matches!(writer.append_frame(&header(101, &body)?, &body)?,
            crate::WalAppendOutcome::Durable(r) if r.start() == previous_len));
    }
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn wal_writer_and_reader_round_trip_encrypted_frames() -> WalResult<()> {
    let path = temp_path("round-trip")?;
    let first_body = [11_u8; 4];
    let second_body = [12_u8; 5];
    {
        let mut writer = WalFileWriter::open_append(
            &path,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered),
        )?;
        let _outcome = writer.append_frame(&header(10, &first_body)?, &first_body)?;
        let _outcome = writer.append_frame(&header(11, &second_body)?, &second_body)?;
    }

    let mut reader = WalFileReader::open(&path, wal_domain()?)?;
    let first = reader.next_frame()?.ok_or(WalFileError::PartialFrame)?;
    let second = reader.next_frame()?.ok_or(WalFileError::PartialFrame)?;

    assert_eq!(first.header().tx_id().get(), 10);
    assert_eq!(first.encrypted_body(), first_body);
    assert_eq!(second.header().tx_id().get(), 11);
    assert_eq!(second.encrypted_body(), second_body);
    assert!(reader.next_frame()?.is_none());
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn wal_writer_rejects_body_length_mismatch() -> WalResult<()> {
    let path = temp_path("length-mismatch")?;
    let mut writer = WalFileWriter::open_append(
        &path,
        wal_domain()?,
        WalAppendOptions::new(crate::DurabilityMode::Buffered),
    )?;
    let result = writer.append_frame(&header(12, &[1, 2, 3, 4])?, &[1, 2, 3]);

    assert!(matches!(
        result,
        Err(WalFileError::InvalidFrame(SkrifheimError::InvalidWalFrame(
            _
        )))
    ));
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn wal_reader_rejects_body_crc_mismatch() -> WalResult<()> {
    let path = temp_path("crc-mismatch")?;
    let original_body = [1_u8, 2, 3, 4];
    let tampered_body = [1_u8, 2, 3, 5];
    let header = header(15, &original_body)?;
    {
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        file.write_all(&header.encode())?;
        file.write_all(&tampered_body)?;
        file.flush()?;
    }
    let mut reader = WalFileReader::open(&path, wal_domain()?)?;

    assert!(matches!(
        reader.next_frame(),
        Err(WalFileError::InvalidFrame(SkrifheimError::InvalidWalFrame(
            _
        )))
    ));
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_writer_creates_owner_only_files() -> WalResult<()> {
    let path = temp_path("permissions")?;
    {
        let _writer = WalFileWriter::open_append(
            &path,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered),
        )?;
    }
    let mode = fs::metadata(&path)?.permissions().mode() & 0o777;

    assert_eq!(mode, 0o600);
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_writer_tightens_existing_file_permissions() -> WalResult<()> {
    let path = temp_path("existing-permissions")?;
    fs::write(&path, [])?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    {
        let _writer = WalFileWriter::open_append(
            &path,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered),
        )?;
    }
    let mode = fs::metadata(&path)?.permissions().mode() & 0o777;

    assert_eq!(mode, 0o600);
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_writer_rejects_second_concurrent_writer() -> WalResult<()> {
    let path = temp_path("exclusive-writer")?;
    let writer = WalFileWriter::open_append(
        &path,
        wal_domain()?,
        WalAppendOptions::new(crate::DurabilityMode::Buffered),
    )?;

    assert!(matches!(
        WalFileWriter::open_append(
            &path,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered)
        ),
        Err(WalFileError::Io(_))
    ));

    drop(writer);
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_writer_requires_explicit_parent_for_new_files() -> WalResult<()> {
    let path = format!(
        "skrifheim-bare-wal-{}-{}.wal",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| WalFileError::Io(std::io::Error::other(error)))?
            .as_nanos()
    );
    let result = WalFileWriter::open_append(
        &path,
        wal_domain()?,
        WalAppendOptions::new(crate::DurabilityMode::Buffered),
    );

    assert!(matches!(result, Err(WalFileError::Io(_))));
    assert!(!std::path::Path::new(&path).exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_writer_rejects_symlink_paths() -> WalResult<()> {
    let target = temp_path("symlink-target")?;
    let link = temp_path("symlink-link")?;
    fs::write(&target, [])?;
    symlink(&target, &link)?;

    assert!(matches!(
        WalFileWriter::open_append(
            &link,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered)
        ),
        Err(WalFileError::Io(_))
    ));

    fs::remove_file(link)?;
    fs::remove_file(target)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn wal_reader_rejects_symlink_paths() -> WalResult<()> {
    let target = temp_path("read-symlink-target")?;
    let link = temp_path("read-symlink-link")?;
    fs::write(&target, [])?;
    symlink(&target, &link)?;

    assert!(matches!(
        WalFileReader::open(&link, wal_domain()?),
        Err(WalFileError::Io(_))
    ));

    fs::remove_file(link)?;
    fs::remove_file(target)?;
    Ok(())
}

#[test]
fn wal_reader_rejects_unexpected_domain() -> WalResult<()> {
    let path = temp_path("domain")?;
    let body = [21_u8; 4];
    {
        let mut writer = WalFileWriter::open_append(
            &path,
            wal_domain()?,
            WalAppendOptions::new(crate::DurabilityMode::Buffered),
        )?;
        let _outcome = writer.append_frame(&header(13, &body)?, &body)?;
    }
    let other_domain = EncryptionDomain::wal(tenant()?, None, None);
    let mut reader = WalFileReader::open(&path, other_domain)?;

    assert!(matches!(
        reader.next_frame(),
        Err(WalFileError::InvalidFrame(SkrifheimError::InvalidWalFrame(
            _
        )))
    ));
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn wal_reader_detects_partial_header_and_body() -> WalResult<()> {
    let header_path = temp_path("partial-header")?;
    fs::write(&header_path, [1_u8; 4])?;
    let mut reader = WalFileReader::open(&header_path, wal_domain()?)?;
    assert!(matches!(
        reader.next_frame(),
        Err(WalFileError::PartialFrame)
    ));
    fs::remove_file(header_path)?;

    let body_path = temp_path("partial-body")?;
    let header = header(14, &[1_u8; 4])?;
    {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&body_path)?;
        file.write_all(&header.encode())?;
        file.write_all(&[1_u8; 2])?;
        file.flush()?;
    }
    let mut reader = WalFileReader::open(&body_path, wal_domain()?)?;
    assert!(matches!(
        reader.next_frame(),
        Err(WalFileError::PartialFrame)
    ));
    fs::remove_file(body_path)?;
    Ok(())
}
