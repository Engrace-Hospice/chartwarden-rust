# ChartWarden Rust workspace

CW-RUST-M02 P0: the first Rust endpoint, `GET /api/v1/me/permissions`. The spec is `docs/CW-RUST-M02.md`, and the
evidence for this phase is `verification/M02-P0-EVIDENCE.md`.

| Crate | Role |
| --- | --- |
| `cw-actor` | Verifies the signed actor assertion Bun attaches (strict EdDSA JWS, method/path binding, single-use `jti`) |
| `cw-authz` | Port of upstream `roleConfersKey`, `loadGrants` and `resolveEffectivePermissions` |
| `cw-tenancy` | `READ ONLY` org-scoped transactions with bound `set_config`; startup role check |
| `cw-server` | Axum binary: `/health`, `/version`, `/api/v1/me/permissions`, on a Unix socket |

`unsafe` is forbidden in every crate. `unwrap()` is denied outside tests.

## Commands

Everything below in one go, on your own machine with Docker (a throwaway database, removed afterwards):

```sh
./scripts/m02-local-check.sh        # writes verification/output/m02/local-report.txt
```

Individually:

```sh
cd rust
cargo build --locked
cargo test --locked --workspace                      # unit tests, no database
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo fmt --all --check
scripts/supply-chain.sh                              # toolchain pin, build, fmt, clippy, cargo deny, cargo audit

# Live tests: a migrated database on a DEDICATED, disposable, loopback PostgreSQL cluster, marked with
#   COMMENT ON DATABASE <name> IS 'cw-ephemeral-test-db';
# They change cluster-wide roles and rewrite fixture rows, so they refuse non-loopback hosts, unmarked databases,
# and clusters holding any other database. Destroy the cluster afterwards.
CW_TEST_ADMIN_DATABASE_URL=postgres://postgres@localhost:5433/chartwarden_catalog \
  cargo test --locked -p cw-server --features live

# Parity with upstream's real resolver (from the repo root)
bun run verify:m02-reserved --source <upstream checkout>
# The platform-owned `superadmin` answers from upstream's code catalog (superadmin_catalog.json). The source must contain
# migration 1501 (newer than the M00 pin, so CI does not run this yet); add --write to regenerate after a catalog change.
bun run verify:m02-superadmin --source <upstream checkout at or after migration 1501>
bun run verify:m02-parity --source <upstream checkout with node_modules> \
  --admin-url postgres://postgres@localhost:5433/chartwarden_catalog --rust-bin rust/target/debug/cw-server
```

The toolchain is pinned in `rust-toolchain.toml` (1.97.0). Where rustup cannot download it (as in the build sandbox),
`RUSTUP_TOOLCHAIN=stable` works only if `rustc --version` reports exactly 1.97.0.

## Running the server

| Variable | Meaning |
| --- | --- |
| `DATABASE_URL` | `chartwarden_app` connection. Startup refuses any other role, a superuser, or BYPASSRLS |
| `CW_ACTOR_PUBLIC_KEYS` | `kid=<base64url Ed25519 public key>[,kid=...]` |
| `CW_RUST_SOCKET` | Unix socket (default `/run/cw-rust/cw-rust.sock`, mode 0660) |
| `CW_RUST_TCP` | Development only: loopback TCP address instead of the socket |
| `CW_DB_MAX_CONNECTIONS` | Pool size (default 5) |
| `APP_VERSION`, `GIT_SHA`, `BUILD_TIME` | Reported by `/version` |

`cw-server --healthcheck` probes `/health` over `CW_RUST_SOCKET` and exits 0 or 1. It is the compose health check,
so the image needs no shell or curl.

## Container image (P1)

`rust/Dockerfile`:

- multi-stage, with Debian 13 for both builder and runtime;
- distroless runtime: no shell, no package manager;
- user `65532:1000`, where 1000 is the `bun` user of upstream's `api` image;
- socket directory `/run/cw-rust` with mode 0750, owned `65532:1000`, so only `api` can reach the socket.

It is built and published by `.github/workflows/rust-image.yml` (manual only):

1. `resolve-digests` prints the base-image digests to pin in the Dockerfile. This sandbox cannot reach any registry,
   so the placeholders stay until that run.
2. `build-push` refuses unpinned bases, builds, smoke-tests the binary inside the image, pushes
   `ghcr.io/engrace-hospice/chartwarden-rust:sha-<commit>`, and prints the digest for upstream's
   `CHARTWARDEN_RUST_IMAGE`.
