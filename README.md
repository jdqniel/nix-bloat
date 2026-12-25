# nix-bloat

[![CI](https://github.com/jdqniel/nix-bloat/actions/workflows/ci.yml/badge.svg)](https://github.com/jdqniel/nix-bloat/actions/workflows/ci.yml)

See which packages bloat a Nix closure—and how much space removing each one **actually** frees.

```sh
cargo install --git https://github.com/jdqniel/nix-bloat
```

```console
$ nix-bloat analyze --top 8
darwin-system-25.11.a1b2c3d: 2.9 GiB in 38 store paths, 12 top-level packages

PACKAGE               UNIQUE     SHARED    CLOSURE        NAR
texlive-2025         1.3 GiB  105.0 MiB    1.4 GiB   38.4 MiB
awscli2-2.31.11    257.9 MiB  128.1 MiB  386.0 MiB  139.2 MiB
nodejs-22.20.0     176.2 MiB   50.4 MiB  226.6 MiB  176.2 MiB
git-2.51.2          47.9 MiB  192.8 MiB  240.7 MiB   47.9 MiB
cargo-1.91.0        33.7 MiB  890.1 MiB  923.8 MiB   33.7 MiB
yt-dlp-2025.10.22   21.5 MiB  177.5 MiB  199.0 MiB   21.5 MiB
ripgrep-15.1.0       5.6 MiB    1.9 MiB    7.5 MiB    5.6 MiB
jq-1.8.1           686.1 KiB        0 B  686.1 KiB   71.7 KiB
```

`cargo` has a 924 MiB closure, but removing it frees only 34 MiB—everything else is shared. Removing `texlive` frees 1.3 GiB.

![Bar chart of unique and shared size per package](docs/example.svg)

## Usage

```sh
nix-bloat analyze                          # /run/current-system
nix-bloat analyze ./result --svg bloat.svg # any store path, symlink, or built flake ref
nix-bloat analyze --sort closure --json    # sort: unique (default) | closure | nar
nix-bloat analyze --expand my-env          # look inside a custom buildEnv
```

### Diff two generations

```console
$ nix-bloat diff /nix/var/nix/profiles/system-41-link /nix/var/nix/profiles/system-42-link
2.9 GiB -> 1.7 GiB (-1.2 GiB), 38 -> 37 store paths

    DELTA        OLD        NEW  STATUS   PACKAGE
 -1.3 GiB    1.3 GiB        0 B  removed  texlive-texmf 2025
+58.3 MiB        0 B   58.3 MiB  added    ollama 0.12.6
-38.4 MiB   38.4 MiB        0 B  removed  texlive 2025
+27.7 MiB  176.2 MiB  203.9 MiB  grew     nodejs 22.20.0 -> 24.11.0
```

### Trace why a path is pulled in

```console
$ nix-bloat why /run/current-system x265
/nix/store/9an9r0vd9h57mpj7zf4vpcif6633m20x-x265-4.1
1 shortest chain of 6 steps from darwin-system-25.11.a1b2c3d

  darwin-system-25.11.a1b2c3d
  └─ activation-user
     └─ home-manager-generation
        └─ home-manager-path
           └─ ffmpeg-7.1.1-bin
              └─ ffmpeg-7.1.1-lib
                 └─ x265-4.1
```

### Offline / CI mode

```sh
nix path-info -r -S --json /run/current-system > system.json
nix-bloat analyze --input system.json
nix-bloat diff system.json ./result
```

## How unique size works

| Column | Meaning |
| --- | --- |
| `NAR` | Package's own files |
| `CLOSURE` | Package + all transitive dependencies |
| `UNIQUE` | Exact bytes freed if **only** this package is removed (and GC'd) |
| `SHARED` | `CLOSURE - UNIQUE` (kept alive by other packages) |

Computed in one pass via a [dominator tree](https://en.wikipedia.org/wiki/Dominator_(graph_theory)): a package's unique bytes are the NAR sizes of the store paths it dominates. Multiple outputs of one derivation (`-bin`, `-man`) count as one package; unique sizes are non-additive across packages.

```text
nix path-info ─┐
               ├─> nix ─> graph (dominator tree) ─┬─> packages ─> text / svg / JSON
saved .json ───┘                                  └─> diff
```

## Development

```sh
make check   # fmt, clippy, 45 tests (incl. 300 random-graph brute-force checks), release build
```

Requires Rust 1.88+. Invariants: [AGENTS.md](AGENTS.md). License: [MIT](LICENSE).
