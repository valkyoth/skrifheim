# skrifheim portability baseline

The default library uses `core` and `alloc`. A target that can compile it
does not automatically have a qualified filesystem, entropy source or
durable storage adapter. No platform is qualified for production in v0.18.6.

| Target | Evidence in this candidate | Limit |
| --- | --- | --- |
| Linux x86_64 | Native public-consumer tests, storage tests and filesystem probes | Local filesystem only; not a power-loss test |
| Linux AArch64 | GNU compile checks; musl no-follow test under QEMU | Emulated CPU uses the Linux host filesystem |
| Windows x86_64 | MSVC public consumers and filesystem probes type-check; storage host explicitly rejects build | No adapter or native runtime result |
| macOS AArch64; FreeBSD and NetBSD x86_64 | Unix adapter, public consumers and probes type-check | No native filesystem result |
| Android and iOS AArch64 | Same compile checks | No device, sandbox, data-protection or suspend tests |
| Linux RISC-V64, big-endian PowerPC64, i686 | Same compile checks | No native execution on these ABIs |
| Bare-metal RISC-V32 and Thumb; WASI Preview 1 | Bare-metal facade compiles; public wire and crypto fixtures execute under Wasmtime | No durable adapter implied |
| aesynx | Future target | Requires its own target specification, entropy and host contracts |

Run `python3 scripts/portability.py` from the checkout. Install the five
targets in its `REQUIRED` list using `rustup target add`; a missing required
target fails the gate. Additional installed targets are checked, and optional
runners execute their named cases when present. The JSON result distinguishes
native execution, compilation, emulation and skipped optional checks.
Run `cargo test --locked -p xtask --test host_contract` on a native runner
and filesystem before claiming that host's primitives work. A probe failure
is evidence against qualification, not permission to skip synchronization.

## Filesystem contract

The probe checks exclusive creation, independent file handles contending for
one writer lock, no-replace publication by link, rename to an absent name,
directory sync and reopen. A private staging directory, owner-only creation
and access on reopen, safe path traversal, durable file contents before
publication and durable directory entries afterwards are adapter requirements.
Advisory locks only coordinate participating writers.

- Unix: the scaffold sets owner-only file creation modes and uses the
  target's no-follow flag on final opens. This does not protect hostile parent
  directories. Require a trusted directory tree until descriptor-relative
  traversal and checks on existing files are qualified.
- macOS and BSD: validate lock, link and directory sync on each claimed
  filesystem; a successful sync call alone does not establish physical-media
  power-loss behavior. Qualify any stronger flush primitive separately.
- Windows: before enabling storage, validate owner-restricted ACLs at creation
  and reopen, reject reparse-point traversal including ancestors, coordinate
  handle sharing and locks, prove no-clobber publication and directory-entry
  durability on the claimed filesystem. The probe tries a directory handle,
  not a silently successful fallback.
- Linux-specific acceleration is optional. No format, correctness rule or
  recovery operation may require io_uring, mmap, direct I/O or SIMD.
  Unsupported adapters fail at build time; operation failures propagate.

## Format contract

WAL v1 uses a 120-byte fixed-offset header; segment v1 uses 256-byte header
and footer records with a bounded body. The generic AEAD envelope has a
44-byte header and an explicit ciphertext length. Numeric fields use explicit
widths and byte order; these formats do not serialize Rust struct layouts.
The public consumer reads an offset WAL slice containing a full-width,
non-symmetric transaction ID and checks exact re-encoding.

Apply the same review to WAL v2, tables, manifests, backups, audit exports
and network encodings **at each format's introduction**: specify endian,
width, bounds, reserved fields and version handling; check conversions and
length arithmetic before allocation. Do not persist native integers, pointer
width, padding or alignment. Keep exact valid and invalid fixtures and test
them through a public consumer. Cross checks supplement, not replace, native
runtime evidence before declaring platform support.
