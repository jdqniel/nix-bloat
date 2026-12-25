# nix-bloat

[![CI](https://github.com/jdqniel/nix-bloat/actions/workflows/ci.yml/badge.svg)](https://github.com/jdqniel/nix-bloat/actions/workflows/ci.yml)

Find out which packages bloat a Nix closure, and how much space removing each one really frees.

`nix path-info -S` tells you that a package has a 900 MiB closure. It does not tell you that 890 MiB of it would stay on disk anyway, because something else in your system needs the same libraries. `nix-bloat` separates the two for every top-level package of a NixOS, nix-darwin or Home Manager system, or of any other store path.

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

4 more not shown; raise --top to see them
```

Removing `texlive` frees 1.3 GiB. Removing `cargo` looks just as tempting by closure size, but frees only 34 MiB.

![Bar chart of unique and shared size per package](docs/example.svg)

## Install

```sh
cargo install --git https://github.com/jdqniel/nix-bloat
```

This needs Rust 1.88 or later. `nix-bloat` runs the `nix` command to read the store, but it can also work [without Nix](#without-nix) from a saved file.

## Usage

### Rank packages

```sh
nix-bloat analyze                          # the running system
nix-bloat analyze ./result                 # any store path or symlink
nix-bloat analyze nixpkgs#ffmpeg           # a flake reference that is already built
nix-bloat analyze --sort closure --top 50  # or: unique (default), nar
nix-bloat analyze --svg bloat.svg          # also draw the chart above
nix-bloat analyze --json                   # every package, sizes in bytes
```

If your system groups packages in its own `buildEnv`, it shows up as one big package. Use `--expand <name>` to look inside it.

### Compare two generations

```console
$ nix-bloat diff /nix/var/nix/profiles/system-41-link /nix/var/nix/profiles/system-42-link
2.9 GiB -> 1.7 GiB (-1.2 GiB), 38 -> 37 store paths

    DELTA        OLD        NEW  STATUS   PACKAGE
 -1.3 GiB    1.3 GiB        0 B  removed  texlive-texmf 2025
+58.3 MiB        0 B   58.3 MiB  added    ollama 0.12.6
-38.4 MiB   38.4 MiB        0 B  removed  texlive 2025
+27.7 MiB  176.2 MiB  203.9 MiB  grew     nodejs 22.20.0 -> 24.11.0

17 packages rebuilt without a size change
```

Store hashes change on every rebuild, so paths are matched by package name.

### Explain why a path is there

```console
$ nix-bloat why /run/current-system x265
/nix/store/9an9r0vd9h57mpj7zf4vpcif6633m20x-x265-4.1
1 shortest chain of 6 steps from darwin-system-25.11.a1b2c3d, 1 shown

  darwin-system-25.11.a1b2c3d
  └─ activation-user
     └─ home-manager-generation
        └─ home-manager-path
           └─ ffmpeg-7.1.1-bin
              └─ ffmpeg-7.1.1-lib
                 └─ x265-4.1
```

The target can be a package name, a name with its version, a hash or a full store path. When there are several shortest chains, `--limit` sets how many to show.

### Without Nix

Save the graph once, then analyze it anywhere, for example in CI:

```sh
nix path-info -r -S --json /run/current-system > system.json
nix-bloat analyze --input system.json
nix-bloat why git openssl --input system.json   # start from a package in the graph
nix-bloat diff system.json ./result             # saved and live graphs can be mixed
```

## What the sizes mean

| Column | Meaning |
| --- | --- |
| `NAR` | The package's own files |
| `CLOSURE` | The package and everything it depends on, directly or not |
| `UNIQUE` | What becomes unreachable if you remove only this package |
| `SHARED` | `CLOSURE` minus `UNIQUE`: what something else keeps alive |

In this graph, `left` and `right` are installed and both need `base`:

```text
        system
       /      \
  left 1 KB   right 2 KB
      |      /    |
      |     /   private 4 KB
      |    /      |
     base 8 KB ---+
```

| Package | Closure | Unique |
| --- | --- | --- |
| `left` | 9 KB | 1 KB |
| `right` | 14 KB | 6 KB |

Some consequences:

- **Unique sizes do not add up.** `base` belongs to neither package, yet removing both frees it too.
- **Unique can be 0.** If you install `python3` and `git` depends on the same `python3`, removing yours frees nothing.
- **Outputs count together.** `jq-1.8.1-bin` and `jq-1.8.1-man` come from one derivation, so they are one package.
- **Freed means after garbage collection.** Older generations and other GC roots can still hold a path. Sizes are NAR sizes, so store optimisation or a compressed file system will make the change on disk smaller.

## How it works

```text
nix path-info ─┐
               ├─> nix ─> graph ─┬─> packages ─┬─> report (text), svg, JSON
saved .json ───┘                 └─> diff ─────┘
```

1. **`nix`** runs `nix path-info -r -S --json` or reads its saved output. It accepts the array layout of older versions, and formats 1, 2 and 3.
2. **`graph`** builds the dependency graph and rejects incomplete or inconsistent closures rather than reporting wrong numbers.
3. **`packages`** walks from the root through the glue that system builders generate, such as `system-path`, `etc` and `home-manager-path`. The first real packages it meets are the top-level ones.
4. **Unique sizes** come from a [dominator tree](https://en.wikipedia.org/wiki/Dominator_(graph_theory)): the paths a package dominates are the ones that only it keeps alive. One pass gives the exact answer for every package, with no need to simulate each removal.

The tests do simulate each removal, on hundreds of random graphs and on a realistic system, and check that both answers match.

## Development

```sh
make check   # format, clippy, tests and release build
```

See [AGENTS.md](AGENTS.md) for module boundaries and invariants. The fixtures are synthetic.

## License

[MIT](LICENSE)
