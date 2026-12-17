# HyperVault X

HyperVault X is a planned Windows download and archive manager. This repository starts with the Rust core; the product is being built in verified phases rather than shipping a decorative UI around unfinished engines.

## Current implementation

Phase 1 is underway: the core crate contains an HTTP(S) downloader with persistent partial files, HTTP Range resume, exponential retry for transient network/server failures, and cancellation. The current backend is not yet a complete desktop application and does not claim FTP/SFTP, segmented downloading, archive handling, browser integration, or Windows packaging.

## Build and test

Install the stable Rust toolchain, then run:

```sh
cargo test --workspace
```

See [docs/architecture.md](docs/architecture.md) for the architecture, dependency rationale, target repository layout, security boundaries, and delivery roadmap.
