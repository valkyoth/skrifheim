use std::{
    fmt,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

#[cfg(unix)]
use std::{
    fs::Permissions,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
};

use skrifheim_core::SkrifheimError;
use skrifheim_crypto::EncryptionDomain;
use skrifheim_storage::{WAL_FRAME_HEADER_BYTES, WalFrameHeader, wal_body_crc64};

use crate::common::{add_no_follow, fsync_parent_dir, require_explicit_parent};

mod append;
mod limits;
pub use limits::{WAL_FILE_MAX_BYTES, WAL_FILE_MAX_FRAMES, WalFileLimits};
#[cfg(test)]
mod debug_tests;
mod scan;
mod transaction;
use append::AppendState;
pub use append::{DurabilityMode, WalAppendOutcome, WalReceipt};
pub use transaction::{WalCommitStatus, WalTransactionOutcome};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WalAppendOptions {
    durability: DurabilityMode,
    limits: WalFileLimits,
}

impl WalAppendOptions {
    #[must_use]
    pub const fn new(durability: DurabilityMode) -> Self {
        Self {
            durability,
            limits: WalFileLimits::maximum(),
        }
    }

    /// Lower the per-file operational budget. Existing data is never truncated.
    #[must_use]
    pub const fn with_limits(mut self, limits: WalFileLimits) -> Self {
        self.limits = limits;
        self
    }

    #[must_use]
    pub const fn durability(self) -> DurabilityMode {
        self.durability
    }
}

impl Default for WalAppendOptions {
    fn default() -> Self {
        Self::new(DurabilityMode::SyncAll)
    }
}

#[derive(Debug)]
pub enum WalFileError {
    Io(io::Error),
    InvalidFrame(SkrifheimError),
    BodyLengthMismatch,
    PartialFrame,
    ResourceLimitExceeded,
    Poisoned,
    RotationRequired,
    Ambiguous { receipt: WalReceipt },
}

impl fmt::Display for WalFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "WAL file I/O failed: {error}"),
            Self::InvalidFrame(error) => write!(f, "WAL frame validation failed: {error}"),
            Self::BodyLengthMismatch => write!(f, "WAL frame body length mismatch"),
            Self::PartialFrame => write!(f, "WAL file ended inside a frame"),
            Self::ResourceLimitExceeded => write!(f, "WAL reader allocation budget exceeded"),
            Self::Poisoned => write!(f, "WAL handle requires recovery"),
            Self::RotationRequired => write!(
                f,
                "WAL operational limit reached; checkpoint/rotation required"
            ),
            Self::Ambiguous { .. } => {
                write!(f, "WAL append durability is unknown; recovery required")
            }
        }
    }
}

impl std::error::Error for WalFileError {}

impl WalFileError {
    /// Diagnostic evidence only; contains a sensitive transaction identifier.
    pub fn ambiguous_evidence(&self) -> Option<[u8; 34]> {
        match self {
            Self::Ambiguous { receipt } => Some(receipt.encode_evidence(2)),
            _ => None,
        }
    }
}

impl From<io::Error> for WalFileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<SkrifheimError> for WalFileError {
    fn from(error: SkrifheimError) -> Self {
        Self::InvalidFrame(error)
    }
}

pub struct WalFileWriter {
    file: File,
    expected_domain: EncryptionDomain,
    options: WalAppendOptions,
    state: AppendState,
    frame_count: u64,
}

impl WalFileWriter {
    pub fn open_append(
        path: impl AsRef<Path>,
        expected_domain: EncryptionDomain,
        options: WalAppendOptions,
    ) -> Result<Self> {
        let path = path.as_ref();
        require_explicit_parent(path)?;
        let mut file = open_wal_for_append(path)?;
        if !file.metadata()?.is_file() {
            return Err(WalFileError::Io(io::Error::other(
                "WAL path must be a regular file",
            )));
        }
        lock_wal_writer(&file)?;
        let (next_offset, frame_count) =
            scan::validate_tail(&mut file, expected_domain, options.limits)?;
        file.seek(SeekFrom::End(0))?;
        #[cfg(unix)]
        {
            file.set_permissions(Permissions::from_mode(0o600))?;
            fsync_parent_dir(path)?;
        }
        Ok(Self {
            file,
            expected_domain,
            options,
            state: AppendState::new(next_offset),
            frame_count,
        })
    }

    pub fn append_frame(
        &mut self,
        header: &WalFrameHeader,
        encrypted_body: &[u8],
    ) -> Result<WalAppendOutcome> {
        if self.state.is_poisoned() {
            return Err(WalFileError::Poisoned);
        }
        validate_body_len(header, encrypted_body)?;
        header.validate_for_domain(self.expected_domain)?;
        verify_body_crc(header, encrypted_body)?;
        self.require_append_capacity(
            WAL_FRAME_HEADER_BYTES as u64 + encrypted_body.len() as u64,
            1,
        )?;
        let outcome = self.state.append(
            &mut self.file,
            self.options.durability(),
            header,
            encrypted_body,
        )?;
        self.frame_count += 1; // Bounded by require_append_capacity before writing.
        Ok(outcome)
    }

    fn require_append_capacity(&self, bytes: u64, frames: u64) -> Result<()> {
        let bytes = self
            .state
            .next_offset()
            .checked_add(bytes)
            .ok_or(WalFileError::RotationRequired)?;
        let frames = self
            .frame_count
            .checked_add(frames)
            .ok_or(WalFileError::RotationRequired)?;
        self.options.limits.require(bytes, frames)
    }

    #[must_use]
    pub fn is_poisoned(&self) -> bool {
        self.state.is_poisoned()
    }
}

pub const WAL_READER_DEFAULT_BODY_BYTES: u64 = 16 * 1024 * 1024;

pub struct WalFileReader {
    max_body_bytes: u64,
    stopped: bool,
    file: File,
    expected_domain: EncryptionDomain,
}

impl WalFileReader {
    pub fn open(path: impl AsRef<Path>, expected_domain: EncryptionDomain) -> Result<Self> {
        Self::open_with_body_limit(path, expected_domain, WAL_READER_DEFAULT_BODY_BYTES)
    }

    /// Maximum bytes materialized per frame; never raises the format ceiling.
    pub fn open_with_body_limit(
        path: impl AsRef<Path>,
        expected_domain: EncryptionDomain,
        max_body_bytes: u64,
    ) -> Result<Self> {
        if max_body_bytes > skrifheim_storage::WAL_FRAME_BODY_MAX_BYTES {
            return Err(WalFileError::ResourceLimitExceeded);
        }
        let mut open_options = OpenOptions::new();
        open_options.read(true);
        add_no_follow(&mut open_options);
        let file = open_options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(WalFileError::Io(io::Error::other(
                "WAL path must be a regular file",
            )));
        }
        Ok(Self {
            file,
            expected_domain,
            max_body_bytes,
            stopped: false,
        })
    }

    pub fn next_frame(&mut self) -> Result<Option<WalFileFrame>> {
        if self.stopped {
            return Err(WalFileError::Poisoned);
        }
        let result = self.read_frame();
        self.stopped = result.is_err();
        result
    }

    fn read_frame(&mut self) -> Result<Option<WalFileFrame>> {
        let mut header_bytes = [0_u8; WAL_FRAME_HEADER_BYTES];
        match read_exact_or_clean_eof(&mut self.file, &mut header_bytes)? {
            ReadState::CleanEof => return Ok(None),
            ReadState::Complete => {}
        }
        let header = WalFrameHeader::parse_for_domain(&header_bytes, self.expected_domain)?;
        let len = header.encrypted_body_len();
        if len > self.max_body_bytes {
            return Err(WalFileError::ResourceLimitExceeded);
        }
        let remaining = self
            .file
            .metadata()?
            .len()
            .saturating_sub(self.file.stream_position()?);
        if len > remaining {
            return Err(WalFileError::PartialFrame);
        }
        let body_len = usize::try_from(len).map_err(|_| WalFileError::ResourceLimitExceeded)?;
        let mut encrypted_body = allocate_body(body_len)?;
        self.file
            .read_exact(&mut encrypted_body)
            .map_err(map_partial_read)?;
        verify_body_crc(&header, &encrypted_body)?;
        Ok(Some(WalFileFrame {
            header,
            encrypted_body,
        }))
    }
}

fn allocate_body(len: usize) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    body.try_reserve_exact(len)
        .map_err(|_| WalFileError::ResourceLimitExceeded)?;
    body.resize(len, 0);
    Ok(body)
}

pub struct WalFileFrame {
    header: WalFrameHeader,
    encrypted_body: Vec<u8>,
}

impl fmt::Debug for WalFileFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WalFileFrame(<redacted>)")
    }
}

impl WalFileFrame {
    #[must_use]
    pub const fn header(&self) -> &WalFrameHeader {
        &self.header
    }

    #[must_use]
    pub fn encrypted_body(&self) -> &[u8] {
        &self.encrypted_body
    }
}

pub(crate) type Result<T> = core::result::Result<T, WalFileError>;

fn validate_body_len(
    header: &WalFrameHeader,
    encrypted_body: &[u8],
) -> core::result::Result<(), SkrifheimError> {
    if encrypted_body.len() as u64 != header.encrypted_body_len() {
        return Err(SkrifheimError::InvalidWalFrame(
            "WAL frame body length mismatch".into(),
        ));
    }
    Ok(())
}

fn verify_body_crc(
    header: &WalFrameHeader,
    encrypted_body: &[u8],
) -> core::result::Result<(), SkrifheimError> {
    if wal_body_crc64(encrypted_body) != header.body_crc64() {
        return Err(SkrifheimError::InvalidWalFrame(
            "WAL frame body CRC mismatch".into(),
        ));
    }
    Ok(())
}

fn open_wal_for_append(path: &Path) -> Result<File> {
    let mut create_options = OpenOptions::new();
    create_options.create_new(true).read(true).append(true);
    add_no_follow(&mut create_options);
    #[cfg(unix)]
    create_options.mode(0o600);

    match create_options.open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let mut existing_options = OpenOptions::new();
            existing_options.read(true).append(true);
            add_no_follow(&mut existing_options);
            existing_options.open(path).map_err(WalFileError::Io)
        }
        Err(error) => Err(WalFileError::Io(error)),
    }
}

fn lock_wal_writer(file: &File) -> Result<()> {
    file.try_lock().map_err(|error| {
        WalFileError::Io(match error {
            std::fs::TryLockError::Error(error) => error,
            std::fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "WAL file is already locked by another writer",
            ),
        })
    })
}

enum ReadState {
    CleanEof,
    Complete,
}

fn read_exact_or_clean_eof(file: &mut File, mut buf: &mut [u8]) -> Result<ReadState> {
    let mut read_any = false;
    while !buf.is_empty() {
        match file.read(buf) {
            Ok(0) if read_any => return Err(WalFileError::PartialFrame),
            Ok(0) => return Ok(ReadState::CleanEof),
            Ok(read) => {
                read_any = true;
                let remaining = buf;
                buf = &mut remaining[read..];
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(WalFileError::Io(error)),
        }
    }
    Ok(ReadState::Complete)
}

fn map_partial_read(error: io::Error) -> WalFileError {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        WalFileError::PartialFrame
    } else {
        WalFileError::Io(error)
    }
}

#[cfg(test)]
mod reader_allocation_tests {
    use super::*;
    #[test]
    fn allocation_capacity_error_is_recoverable() {
        assert!(matches!(
            allocate_body(usize::MAX),
            Err(WalFileError::ResourceLimitExceeded)
        ));
    }
}
