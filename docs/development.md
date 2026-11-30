# Development and releases

Run these commands from the repository root. The pinned Rust toolchain includes
Clippy, rustfmt, and `rust-src`; standard-library sources keep compile-failure
diagnostics consistent across local machines and CI.

Repository tooling runs through [`cargo xtask`](../xtask/README.md). Its command
reference includes native broker evidence, skill packaging and acceptance checks.

## Debugging

For full debugger support, override the default `debug = 1`:

```sh
CARGO_PROFILE_DEV_DEBUG=2 cargo build
CARGO_PROFILE_TEST_DEBUG=2 cargo test
```

## Tests

Follow the [framework testing policy](testing/strategy.md) when choosing or
adding tests. Repository coding-agent guidance lives in [`AGENTS.md`](../AGENTS.md).

With the repository Rust toolchain, a running Docker engine, and native NATS
2.12.15 on PATH (or configured through `ROSTFREI_NATS_SERVER`), run the Rust workspace suite:

```sh
cargo xtask test
```

The runner fetches separately locked dependencies for offline macro tests,
starts an authenticated disposable NATS 2.12.15 container, prepares native
restart fixtures, waits for JetStream readiness, and
runs `cargo test --locked --workspace --all-features -- --test-threads=1`.
It uses fresh storage, random loopback ports, and bounded bike-rental stream
limits. It replaces any inherited `ROSTFREI_NATS_URL`, removes its resources on
exit, and prints broker logs on failure.

To run a narrower suite:

```sh
cargo xtask test --contracts -- cargo test --locked -p rostfrei-nats -p bike-rental -- --test-threads=1
```

For selections containing authenticated fault or native restart contracts, add
`--contracts` before `--`; this requires the native NATS binary as above. An
ordinary target such as `--test messaging_integration` only needs Docker. The
default workspace command enables contract setup automatically.

Shared-broker tests are non-ignored. Direct Cargo runs that include them require
an explicit, nonempty `ROSTFREI_NATS_URL`; missing configuration is an error.
Use a disposable broker because the tests provision and remove streams.
For the account-wide broker inventory contracts, the runner also supplies
`ROSTFREI_INVENTORY_NATS_URL` for a separate disposable account. This keeps
unrelated suites' streams from filling its bounded inventory.

Broker-free checks include:

```sh
cargo test --locked -p rostfrei-tracer --features http
cargo test --locked -p xtask
```

Check that a generated application builds outside this checkout:

```sh
cargo xtask acceptance new-project
```

This requires crates.io access and Docker. It builds the generated project outside the
checkout, verifies its registry dependencies and installed skill identities, and runs
the rental example twice against the same disposable broker.

### NATS authentication and workers

To qualify the [paired backup and restore procedure](completed-outcome-cutover.md#back-up-and-restore-a-split-authority),
build the operator CLI and run it against the private broker fixtures. The test
invokes the binary by absolute path with an empty `PATH`:

```sh
cargo build --locked -p rostfrei-structure --bin cargo-rostfrei
ROSTFREI_STORE_CLI="$PWD/target/debug/cargo-rostfrei" \
  ROSTFREI_RECOVERY_NATS_SERVER=/path/to/nats-server-2.14.10 \
  ROSTFREI_NATS_SERVER=/path/to/nats-server-2.12.15 cargo xtask test --contracts -- \
  cargo test --locked -p rostfrei-nats --test completed_outcome_fencing -- --ignored
```

The authentication acceptance suite starts its own Docker containers. It covers
credentials, reconnects, failover, command delivery, durable responses, replay,
and post-commit consumption:

```sh
cargo test --locked -p rostfrei-nats --test authentication_integration
```

For callback, signed-challenge, mutual TLS, and timeout fixtures, install NATS
2.12.15 and OpenSSL, then run:

```sh
ROSTFREI_NATS_SERVER=/path/to/nats-server \
  cargo test --locked -p rostfrei-nats --test connection_integration -- --include-ignored --test-threads=1
```

The replicated retained-inspection test owns a three-node file-backed cluster:

```sh
ROSTFREI_NATS_SERVER=/path/to/nats-server \
  cargo test --locked -p rostfrei-nats --test receipt_cluster_integration -- --ignored --test-threads=1
```

Native event-store contracts share the library test target so private wire checks
and test-only fault hooks compile once. To run its clustered replay checks:

```sh
ROSTFREI_NATS_SERVER=/path/to/nats-server \
  cargo test --locked -p rostfrei-nats --lib event_store_integration::history_cluster -- --ignored --test-threads=1
```

Run the [domain-event worker pool](domain-event-workers.md) checks with:

```sh
cargo xtask test -- cargo test --locked -p rostfrei-nats --test domain_event_consumer_integration
```

### Frontends and CI

The frontends use one pnpm workspace and root `pnpm-lock.yaml`. Install with
`pnpm install --frozen-lockfile` from the repository root. The internal
[`@rostfrei/ui`](../packages/ui/README.md) supplies grey/rust tokens, packaged fonts,
Radix controls, theme selection, and duck branding. Its UI-only evidence components
also expose plain CSS for embedded readers. Source is consumed by the application's
bundler directly; it does not require a separate publish/build step.

```sh
pnpm lint
pnpm build
pnpm test:docs
pnpm test:website
pnpm test:studio
```

See [website development](../website/README.md) and
[Studio development](../studio/README.md). Run `pnpm dev:ui` for the local gallery
in `packages/ui/gallery`, which shows shared components and their interactive states. The **Tests**
workflow runs Rust checks, the standalone starter acceptance check, shared UI
lint/typechecking, website lint, a deployment-base build and browser checks, and Studio
lint/build, mocked-API browser tests, a live application-linked host journey with
Studio's production bundle against real NATS, and visual inspection. Screenshots, layout
state, and browser diagnostics are uploaded as artifacts. The mocked browser
fixtures exercise presentation and interactions; the separate host journey
exercises live backend wiring. Both browser checks use Chrome; set
`CHROME_BIN` if it is not installed in a standard location. Website captures go
to `artifacts/website/`. Set `VITE_BASE_PATH` to the same value for the website
build and its browser check when verifying a non-root deployment.

The [saved-evidence reader](../packages/tracer-presentation/README.md) owns text
and Mermaid rendering; run `pnpm test:presentation` for its contracts. CI also
checks its installed package and qualifies the experimental
[MCP Apps reader](../experiments/studio-adapters/mcp-apps/README.md) in the official
Inspector. These checks reopen saved captures without executing the application.

## Benchmarks

```sh
cargo build --locked --release -p rostfrei-benchmarks --bins
target/release/rostfrei-benchmarks aggregate-loading -- \
  --events 0,100,1000 --samples 5 \
  --output target/benchmarks/aggregate-loading.json
```

The release-mode suite measures history loading, event application, complete
rehydration, and executor commands. It creates Test-fixture and
command-generated histories, verifies state, and writes raw samples and summaries
as JSON. Fixture setup is excluded from sample timings. See the
[methodology](benchmarks/aggregate-loading.md) and
[benchmark package](../crates/rostfrei-benchmarks/README.md) for read-model and
paired-comparison workloads. Benchmarking requires Rust and Docker, not Python.

## Crate versions and releases

Framework crates share `[workspace.package].version`. Internal dependencies,
including renamed dependencies, inherit paths and version requirements from
`[workspace.dependencies]`. Check this with:

```sh
cargo xtask versions check
```

To prepare a version:

```sh
cargo xtask versions bump 0.2.4
```

The command updates the root manifest and both Cargo lockfiles, including the
standalone macro dependency-matrix fixture. Cargo runs offline and retains locked
registry versions, so dependencies must be cached. Failure restores the manifest
and lockfiles. Review and commit the diff together; private fixture packages
retain version `0.0.0`.

The **Prepare GitHub release** workflow runs from `main` with a tag matching the
shared version, including the `v` prefix. Validate it locally with:

```sh
cargo xtask versions check --tag v0.2.4
```

The workflow creates a draft GitHub release; it does not publish crates.

The **Security** workflow audits both Rust lockfiles and both JavaScript dependency
graphs and scans the source tree for secrets. It runs on PRs, `main`, weekly, and
as a required job in release preparation. To run the dependency checks locally:

```sh
cargo install --locked cargo-audit --version 0.23.0
cargo audit --deny warnings
cargo audit --deny warnings --file crates/rostfrei-macros/tests/dependency-matrix/Cargo.lock
pnpm audit --audit-level low
npm --prefix experiments/studio-adapters/mcp-apps audit --package-lock-only --audit-level low
```

`.cargo/audit.toml` ignores RUSTSEC-2026-0620 (`curve25519-dalek` 4.1.3 via
`async-nats` → `nkeys`): its AVX-512 backend is compiled only on nightly Rust, and
the repository builds on the pinned stable toolchain. Remove the ignore when `nkeys`
releases with `ed25519-dalek` 3 ([#166](https://github.com/elbLabs/rostfrei/issues/166)).

The scoped minimatch override patches shadcn's `ts-morph` dependency chain
(GHSA-g3hv-75wg-m249). `@ts-morph/common` uses the supported `minimatch(path,
pattern)` API; remove the override when shadcn adopts a patched dependency chain.
The website explicitly supplies a patched Solid peer for TanStack devtools to
keep its Seroval dependency chain current.

### crates.io publication

All 15 public library/tooling packages have registry metadata. The benchmark and
bike-rental packages and `xtask` are explicitly `publish = false`. Freeze one
clean commit for the Git tag, Skills kit, CLI and registry packages; dependency-aware
Skills setup checks the published package's `.cargo_vcs_info.json` revision.

Adapters use `rostfrei-runtime`, including in their tests and package examples.
A dev-dependency on the `rostfrei` facade would create a publication cycle; facade
integration coverage lives in bike-rental and the standalone host consumer.

With the repository's pinned Cargo version, qualify the complete package graph:

```sh
cargo publish --dry-run --locked --workspace \
  --exclude rostfrei-benchmarks --exclude bike-rental --exclude xtask --all-features
```

Cargo packages the selected crates into a temporary registry, verifies their
extracted contents and determines dependency order. Inspect package metadata and
archive contents, retain checksums/provenance, and require exact-source CI and
matching Skills qualification before uploading. Authenticate locally with
`cargo login`, then publish that same clean source:

```sh
cargo publish --locked --workspace \
  --exclude rostfrei-benchmarks --exclude bike-rental --exclude xtask --all-features
```

If publication stops partway through, inspect crates.io/index state and archive
checksums before continuing with only the unpublished packages. Do not assume a
failed upload means the server rejected it. After publication, check every version
and checksum and build an external application using registry-only dependencies.
Install the registry CLI and qualify its dependency-aware Skills setup as well.

Registry consumers use [`rostfrei` with adapter features](getting-started.mdx#one-framework-dependency)
and install the CLI with `cargo install --locked --version 0.2.4 rostfrei-structure`.
The GitHub workflow is a separate publication step for the matching kit and checksum.

## Starter dependency contract

`cargo rostfrei new` pins the published `rostfrei` facade (`=0.2.3`, `nats` feature)
and installs Agent Skills matching that package's source revision. `--no-skills`
skips setup. The pin is independent of the generator's own version. Existing
projects keep their manifest and should commit `Cargo.lock`.

`cargo xtask versions bump` does not advance the starter pin. After publishing a
release, update `SCAFFOLD_RELEASE` and `SCAFFOLD_REVISION` in
`crates/rostfrei-structure/src/scaffold.rs`, the pin regression expectation, and
this guide. Run the external acceptance check in that follow-up PR. Templates
must remain compatible with the selected release; new runtime APIs require an
available release and a pin update, not a future tag or local fallback.

Use the published `rostfrei` crate's `.cargo_vcs_info.json` as the source revision.
The acceptance check compares both installed skills against this file independently.

To generate from this checkout:

```sh
cargo rostfrei-dev new ../my-application
cd ../my-application
cargo check
cargo test
```

Choose a lowercase ASCII package name of at most 64 bytes, starting with a letter;
use single hyphens between words. The rental demo uses this name verbatim as its
NATS application identity. `new` rejects names that collide with starter dependencies,
Cargo targets, or generated modules (e.g. use `serde-app` or `model-app`). The generated README documents its release pin,
broker-free checks, and Docker Compose startup.
