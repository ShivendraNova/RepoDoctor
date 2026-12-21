# RepoDoctor

Check what Git tracks before sharing a repository. This read-only Rust CLI flags missing root documentation, tracked dotenv files, potential key files and common generated artifacts.

## Quick start

Install Git and a Rust toolchain with edition 2024 support. From this checkout, run

```sh
cargo run --release --locked -- .
cargo run --release --locked -- ../another-project
cargo test --locked
```

Example report for a project with a tracked local configuration and a build artifact

```text
Tracked environment file: "api/.env.local"
Generated file: "target/demo"
2 finding(s)
```

Exit codes are 0 for no findings, 1 for review items and 2 for usage or Git errors.

The tool checks paths in the Git index, including staged additions. It skips untracked files, file contents and commit history. A clean result cannot rule out secrets. Review findings manually before changing tracked files. Reports contain file names.

[Read the Rust source](src/main.rs)

## Manual review

A manual checklist for reviewing a repository before sharing it. Copy the checklist into a pull request and record what you tested.

## First five minutes

- [ ] Open the README in a fresh browser session. Can you tell what the project does?
- [ ] Clone into a new folder. Follow only the documented setup steps.
- [ ] Run the smallest example and compare its output with the README.
- [ ] Follow each relative link and check image previews on GitHub.
- [ ] Review tracked files for credentials, local configuration and build output.
- [ ] Verify the license and third-party notices before distribution.

## Review notes

```text
Commit reviewed
OS and tool versions
Command that failed
Expected result
Actual result (remove sensitive data)
Smallest reproducible fix
```

