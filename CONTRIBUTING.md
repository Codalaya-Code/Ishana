# Contributing to Ishana

> [!NOTE]
> This is a draft. The contributor agreement is not ready yet, so we cannot merge outside code until it is published.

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
- Changes to an accepted decision need a new record in `docs/decisions`.

## Where code goes

| Crate | Holds | License |
|---|---|---|
| `ishana-core` | Data engine, with no network or async code | AGPL-3.0-only |
| `ishana-protocol` | Message types and error codes | MIT OR Apache-2.0 |
| `ishana-server` | Connections, configuration and logs | AGPL-3.0-only |

## Contributor agreement

Before your first contribution is merged, you will be asked to sign a contributor agreement. It allows Codalaya to distribute your contribution as part of Ishana, both under the open-source licenses above and under commercial terms.
