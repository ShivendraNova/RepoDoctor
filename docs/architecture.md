# HyperVault X: architecture and delivery plan

## Product boundary

HyperVault X targets Windows 10/11 x64 and combines a download manager with archive workflows. It will never bypass authentication, DRM, TLS validation, or server policy, and it will never automatically execute downloaded content. Performance depends on server support, available bandwidth, and local hardware; parallel connections are an optimization, not a guarantee.

This repository is starting from an empty baseline. The implementation is deliberately incremental: every phase must have real behavior and focused tests before later layers depend on it. Unsupported features are listed as future work, not simulated.

## Architecture

```text
React + TypeScript desktop UI
          │ typed Tauri commands/events
          ▼
Tauri application shell ── notification / tray / OS integration
          │
          ▼
Rust application services
   ├── Task scheduler ── resource manager
   ├── Download engine ── network manager
   ├── Archive / compression / extraction engines
   ├── Download-to-extract pipeline
   ├── Security and integrity services
   ├── SQLite state and recovery
   ├── Browser native-messaging host
   └── Plugin boundary
```

The UI is a client of typed application services; it does not own job state or file operations. Long-running operations report structured events and can be interrupted. Persistent job records describe intent and checkpoints, while temporary artifacts are reconciled on startup. Filesystem paths and archive member names are validated at the engine boundary.

## Dependency analysis

| Area | Planned dependency / approach | Reason and constraints |
|---|---|---|
| Desktop shell | Tauri 2 | Native Windows shell with a small webview-based frontend. Add after the core command/event contract stabilizes. |
| Frontend | React, TypeScript, Tailwind CSS | Familiar component and type ecosystem; keep rendering lightweight and avoid doing I/O in the UI. |
| Async runtime | Tokio | Async task lifecycle, bounded channels, cancellation, and network/disk coordination. |
| HTTP(S) | Reqwest with Rustls | TLS certificate validation by default, streaming response bodies, and Range requests. Server behavior must be validated before resuming. |
| Persistence | SQLite with WAL (planned) | Durable queue/job state and crash recovery without a separate service. Migrations and transactional state transitions are required. |
| Hashing | RustCrypto SHA-2 (planned) | Streaming digest verification; MD5 only for compatibility checks, never as a security decision. |
| Archives | 7-Zip SDK and/or libarchive after license/platform review | Format coverage varies by backend. RAR extraction/creation licensing must be assessed separately; no RAR creation until authorized. |
| Browser handoff | WebExtensions + native messaging (planned) | Browser-specific extension packages pass URLs to the local app; credentials remain in the OS vault. |
| Windows packaging | Tauri bundler MSI/NSIS (planned) | Installer and portable builds need signing, upgrade/uninstall tests, and reproducible release automation. |

Only the initial core dependencies are currently in the build. Archive libraries and Windows integration dependencies will be selected in their respective phases after verifying format coverage, license compatibility, maintenance status, and Windows support.

## Intended repository structure

```text
crates/
  hypervault-core/       Download, archive, scheduler, and security domain logic
  hypervault-app/        Application services, persistence, and Tauri command layer
  hypervault-cli/        Headless diagnostics and automation entry point
frontend/                React + TypeScript desktop interface
extensions/
  chromium/              Chrome and Edge WebExtensions
  firefox/               Firefox WebExtension
docs/
  architecture.md
  user-guide.md
  dependencies.md
tests/
  integration/           Local protocol fixtures and filesystem safety tests
benches/                 Throughput, memory, and archive benchmarks
```

The current first-phase crate is at `crates/hypervault-core`; additional directories are introduced with working code rather than empty placeholders.

## Implementation roadmap and gates

1. **Core download engine (in progress):** HTTP(S) streaming, restart-safe partial state, validated Range resume, cancellation, transient retries, URL/destination validation, and local protocol tests. Then add segmented downloads only when server range/validator behavior can be handled safely; broaden protocols in separately tested adapters.
2. **Archive and compression engine:** format identification, safe listing/extraction, ZIP Slip and archive-bomb limits, password handling, split volumes, integrity tests, and compression. Gate each format on backend capability and licensing; RAR creation remains disabled absent an authorized backend.
3. **Parallel task scheduler:** durable task states, bounded worker pools, priorities, cancellation, and resource limits. Add CPU/RAM/disk monitoring only with platform-appropriate measurements and tests.
4. **Download-to-extract pipeline:** checksum verification, multipart readiness, nested depth limits, extraction ordering, organization, and crash recovery. Deletion is permitted only after verified success and explicit user configuration.
5. **Desktop interface:** wire real service events to downloads, queue, archive views, resource graphs, themes, and localization; do not expose controls before the backing operation exists.
6. **Browser and Windows integration:** extension/native messaging, credential vault, Explorer menu, tray, notifications, Defender integration, scheduling, and installers.
7. **Security and performance testing:** adversarial archive fixtures, filesystem path tests, fault-injected recovery, protocol edge cases, load tests, and measured resource budgets.
8. **Production packaging:** Windows 10/11 x64 CI, signed MSI/NSIS and portable builds, dependency/license inventory, user guide, and release verification.

Each phase has an explicit “done” gate: implementation, tests for behavior and failure paths, documented limitations, and a successful build on its supported target. Work should not be described as production-ready until the Windows packaging, security, and integration gates pass.
