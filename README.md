# cpathsea

cpathsea is a Rust rewrite of [kpathsea](https://tug.org/kpathsea/), the TeX
path-search library. It reads `texmf.cnf` and `ls-R`, expands kpathsea-style
paths, and searches by file format. The workspace also includes `cpsewhich`, a
command-line program with options based on `kpsewhich`.

It does not need to start TeX programs or load a TeX Live DLL. A single process
can create separate contexts for separate installations.
cpathsea is thread-safe: a `CPathSea` instance can be shared for concurrent
lookups. It also supports Unicode file names and uses native operating-system
paths rather than treating paths as encoded byte strings. Configuration and
ls-R must be UTF-8 encoding; file names are passed to the operating system without
lossy conversion or Unicode normalization. The library uses the LGPL
2.1-or-later license.

## Start with a context

```rust,no_run
use cpathsea::{CPathSea, FileFormat};

fn main() -> std::io::Result<()> {
    let tex = CPathSea::builder()
        .program("latex")
        .build()?;

    if let Some(path) = tex.find_path("article.cls", FileFormat::TeX, false) {
        println!("{}", path.display());
    }
    Ok(())
}
```

The default builder reads environment variables and configuration files. An
explicit `TEXMFCNF` chooses the config search list; `TEXMFROOT` chooses the
installation root. Otherwise, it checks the current executable's location,
then absolute `PATH` entries for a supported TeX installation. It does not run
`kpsewhich` or `tex`. Missing configuration is not an error, although a
malformed or unreadable config file that it tries to load is an error. With no
configuration or configured paths, lookups fall back to `.`. The first lookup
loads `ls-R` on demand.

Use `CPathSea::builder().build()` when configuration errors should be returned
to the caller. `CPathSea::new()` logs a warning and returns an empty context if
configuration loading fails.

The choices are easy to mix up. See [Builder and configuration guide](BUILDER.md)
before choosing between automatic discovery, a TeX Live root, an explicit
`texmf.cnf`, an exact config file list, or standalone mode. For method-level
details, see [API.md](API.md).

## Point at a particular installation

If the application should use one specific TeX Live tree, name its root:

```rust,no_run
let tex = CPathSea::builder()
    .standalone()
    .tex_live("D:/texlive/2026")
    .program("latex")
    .build()?;
# Ok::<(), std::io::Error>(())
```

`tex_live()` uses that installation's configuration and defaults; `standalone()`
prevents environment variables from overriding its settings. If you already
know the configuration file, use `first_cnf_file()` instead. It loads that
file first and follows its `TEXMFCNF` list. See [BUILDER.md](BUILDER.md) for
the exact differences and examples.

## Look up files

```rust,no_run
let tex = CPathSea::builder().program("latex").build()?;

let first = tex.find_path("article.cls", FileFormat::TeX, false);
let all = tex.find_paths("color.sty", FileFormat::TeX, false, true);
for path in all {
    println!("{}", path.display());
}
# Ok::<(), std::io::Error>(())
```

Format searches choose the configured path and add the format's suffixes.
For a path you supply yourself, use `path_search()`; it does not add suffixes.
Paths are searched in order, and results stay in that order. An `!!` path
element uses `ls-R` only and never falls back to disk. `must_exist` permits a
disk retry after an index miss on ordinary elements.

For `File::open` or similar OS file operations, `find_raw_path()` and
`find_raw_paths()` skip Windows case and long-name restoration. They use the
same format paths, suffixes, and search order. `open_file()` uses this faster
path directly. Use `find_path()` when you need the on-disk spelling in the
returned path.

The context can be shared between threads. Library lookups are sequential by
default, which preserves lazy early exit for a single file. To build large
`ls-R` indexes in parallel, opt in with `.parallel(true)`. Applications that
already have many independent filenames can also query them concurrently
using Rayon; each query then keeps its own ordered search.

## Command line

```sh
cargo build --release --bin cpsewhich
cargo run --release --bin cpsewhich -- --all color.sty
cargo run --release --bin cpsewhich -- --first-cnf-file /path/to/texmf.cnf article.cls
```

`cpsewhich` enables parallel index construction by default. Use
`--no-parallel` to disable it. The option changes database loading, not search
order. See `cpsewhich --help` for the available options.

## Development

```sh
cargo test --locked --workspace
cargo test -p cpathsea --lib --test search --no-default-features
```

Benchmarks use the TeX installation discovered by `resolve_tex_environment()`.
The large-index benchmark uses `tests/ls-R-large` when available. It is not
included in the repository. Windows path restoration has a separate benchmark:
`cargo bench --bench windows_path`.

The previous Chinese README is [README.zh-CN.md](README.zh-CN.md). The detailed
configuration notes are in [BUILDER.md](BUILDER.md).
