# nix-bloat

Rust CLI that measures how much space each top-level package of a Nix closure really costs.

## Commands

- `make check`: everything CI runs, plus a release build. Run it before every commit.
- `cargo test --test metrics`: the brute-force checks of the size metrics.
- `cargo run -- analyze tests/fixtures/generation-41.json`: try a change without Nix.

## Modules

Data flows one way: `nix` → `graph` → `packages`, `diff` → `report`, `svg`. A module never imports from a later stage, except that `svg` uses `report::human`.

| Module | Owns |
| --- | --- |
| `nix` | Running `nix` and every JSON layout. Nothing else spawns processes or knows the layouts. |
| `name` | Splitting store paths into hash, package name, version and output. |
| `graph` | Validation, reachability, shortest chains, dominators. Knows nothing about packages. |
| `packages` | What counts as glue or as a package, size metrics, `why`. |
| `diff` | Changes between two closures, by package name. |
| `report`, `svg` | Rendering only. They compute no metrics. |
| `main` | Arguments, output format, exit codes. |

## Invariants

- A `ClosureGraph` is complete and acyclic, and every node is reachable from a root. Self-references are dropped. `ClosureGraph::new` returns an error for anything else; do not patch over bad input.
- `closure = unique + shared` for every package.
- `unique` is what becomes unreachable when glue stops referencing that one package. References from other packages stay, so a package that another one needs has `unique = 0`.
- Outputs with the same deriver are one package.
- In `diff`, the deltas of all changes add up to the total delta.
- Results do not depend on input order.
- `--json` prints raw bytes and is never truncated unless `--top` is given. Treat its field names as public API.

## Changing things

- A new kind of glue derivation goes in the `GLUE_*` lists in `packages.rs`, with a test.
- A new `nix path-info` layout goes in `nix::parse`, and in the test that all layouts parse to the same records.
- Any change to the metrics must keep `tests/metrics.rs` passing. Do not derive its expected values from the crate.
- Fixtures are synthetic. Never commit the closure of a real machine: it reveals user names and installed software.
- When the output changes, update the examples in `README.md` and run `cargo run -- analyze tests/fixtures/generation-41.json --top 10 --svg docs/example.svg`.
