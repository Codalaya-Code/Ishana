# Contributing to Ishana

## Before you write code

1. Read the [Phase 1 plan](./phase-1-plan.md) and the [recorded decisions](./docs/decisions/README.md).
2. [Open an issue](https://github.com/Codalaya-Code/Ishana/issues) that describes the problem or idea, and wait for a reply before you start.

Feedback on the design is as useful as code.

## Set up

Install Rust with [rustup](https://rustup.rs). The first `cargo` command downloads the version pinned in `rust-toolchain.toml`.

## Check your change

Every pull request runs these checks, so run them first:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Pull requests

- Keep each pull request to one change, and link its issue.
- Add tests for new behaviour and for bug fixes.
- Add a line to the [changelog](#versions-and-changelog). Leave the version number alone.
- Changes to an accepted decision need a new record in `docs/decisions`.
- [Sign off](#license-and-sign-off) every commit with `git commit -s`.

## Versions and changelog

Ishana follows [Semantic Versioning](https://semver.org). All crates share one version, set in the root `Cargo.toml`.

| Stage | Version | When it goes up |
|---|---|---|
| Before 1.0 (now) | `0.MINOR.PATCH` | MINOR for features and breaking changes, PATCH for fixes |
| From 1.0 | `MAJOR.MINOR.PATCH` | MAJOR for breaking changes, MINOR for features, PATCH for fixes |

Every `0.x` version is a beta, so there is no `-beta` suffix. The protocol has its own version number, which clients send in `auth`.

**With each change** that a user or contributor would notice, add a line to `CHANGELOG.md` under **Unreleased**, in `Added`, `Changed`, `Fixed` or `Removed`. Say what is different for them, and start breaking changes with **Breaking:**.

**To release** (maintainers, at most once a day):

1. In the last commit of the work, not in a commit of its own:
   - Set the new version in the root `Cargo.toml`, and run `cargo check` to update `Cargo.lock`.
   - Rename **Unreleased** to `[X.Y.Z] - YYYY-MM-DD`, and add a new empty **Unreleased** above it.
   - Write the release notes in `docs/releases/X.Y.Z.md`, with full links, and update the version in the README and the docs.
2. When the checks pass on `main`, tag that commit: `git tag -a vX.Y.Z -m "vX.Y.Z"`, then push the tag. This builds, tests and publishes the downloads with the release notes.

Never move or reuse a published tag. If a release is wrong, make a new one.

## Where code goes

| Crate | Holds | License |
|---|---|---|
| `ishana-core` | Data engine, with no network or async code | Apache-2.0 |
| `ishana-protocol` | Message types and error codes | MIT OR Apache-2.0 |
| `ishana-server` | Connections, configuration and logs | Apache-2.0 |

## License and sign-off

There is no contributor agreement to sign, and you keep the copyright to your work. Your contribution is licensed under the license of the part it changes:

- `ishana-protocol` and the JavaScript client, `ishana.js`: MIT OR Apache-2.0
- Everything else: Apache-2.0

Sign off each commit to confirm the [Developer Certificate of Origin](https://developercertificate.org), which says that you have the right to submit the work under that license:

```bash
git commit -s
```

This adds a line with the name and email from your Git settings. Both become public with the commit:

```text
Signed-off-by: Your Name <you@example.com>
```

If you forgot, `git commit --amend -s` adds it to your last commit.
