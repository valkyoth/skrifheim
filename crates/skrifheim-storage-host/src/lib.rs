#![forbid(unsafe_code)]

#[cfg(not(unix))]
compile_error!("skrifheim-storage-host: no qualified non-Unix storage adapter");

#[cfg(unix)]
mod common;
#[cfg(unix)]
mod segment;
#[cfg(unix)]
mod wal;

#[cfg(unix)]
pub use segment::{
    MAX_IN_MEMORY_SEGMENT_BYTES, SegmentContentVerifier, SegmentFileError, SegmentFileReader,
    SegmentFileSegment, SegmentFileWriter, SegmentPublishOutcome, SegmentWriteOptions,
    cleanup_staged_segments,
};
#[cfg(unix)]
pub use wal::{
    DurabilityMode, WAL_FILE_MAX_BYTES, WAL_FILE_MAX_FRAMES, WAL_READER_DEFAULT_BODY_BYTES,
    WalAppendOptions, WalAppendOutcome, WalCommitStatus, WalFileError, WalFileFrame, WalFileLimits,
    WalFileReader, WalFileWriter, WalReceipt, WalTransactionOutcome,
};

#[cfg(all(unix, test))]
mod tests;
