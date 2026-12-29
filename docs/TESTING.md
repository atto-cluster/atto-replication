# Testing

This repo is qualified by a Rust contract model plus an Atto fixture, per
the mandatory language policy in README.md: Rust and Atto are the only
implementation and testing languages, negative cases are required, skipped
cases never count as passing, and runs record exact revisions and outcomes.

## How to run

```bash
cargo test --all-targets
```

The CI contract workflow (`.github/workflows/contract.yml`) runs the same
command on every push and pull request.

## Rust contract model — `tests/model.rs`

A std-only model of the replication contract: unique ownership, fencing,
convergence after partition healing and explicit CRDT semantics. Each
rule carries a positive and a negative case:

- `one_owner_per_partition` — ownership is fenced by epoch.
- `a_fenced_leader_cannot_write` — fencing precedes acceptance.
- `followers_converge_after_healing` — the committed log agrees.
- `crdt_semantics_are_declared` — an undeclared merge is an error.

Seeded tests use a deterministic LCG so a failure is replayable from the
same seed.

## Atto fixture — `atto/replication.atto` (executed)

The same rules expressed in Atto. `atto/run.atto` drives every contract
function in the fixture — one positive and one negative case per function —
each scoring a bit (1, 2, 4, … 128); the exported `main` returns the sum of
passing-case bits. `tests/atto.rs` compiles the fixture with the Atto
compiler (`atto-compiler-browser`, dev-dependency pinned to
`atto-lang/atto-source.rs` rev `a034f20bbf1821848e59a424dc2b8dbd0a371860`)
via `compile_with_imports` rooted at `atto/`, instantiates the result in
Wasmtime 29, and asserts the score.

Outcome: **passed** — score 255 (all 8 cases: 1+2+4+8+16+32+64+128), on
`cluster/fixture-exec`, 2026-12-29, `cargo test --all-targets`.

## Qualification areas

README.md names: partitions, convergence, fencing and recovery, plus the
eventual-metadata vs strongly-consistent-ownership/journals split.
Covered today by the fencing and convergence cases; the metadata/
journal consistency split is tracked as an issue in this repo.