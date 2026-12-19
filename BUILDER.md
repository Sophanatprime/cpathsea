# Choosing a CPathSea Builder

`CPathSea::builder().build()` does not run `kpsewhich`, `tex`, or any other
program. It reads environment variables and configuration files in the current
process and creates one search context. It may identify a TeX installation
from paths on disk, but it does not require one: if no configuration is found,
`build()` still succeeds and an otherwise unconfigured format searches `.`.
Unreadable or invalid UTF-8 files that the builder is required to load are
reported as errors.

The filename database is lazy. `build()` reads `texmf.cnf` files, but does not
read `ls-R`, `aliases`, or `texfonts.map`. The first lookup that needs them
loads the configured `ls-R` files into the instance. Each `CPathSea` owns its
configuration and database; two contexts can use different TeX installations
in the same process.

`CPathSea::builder().build()` returns configuration read errors to the caller.
`CPathSea::new()` uses the default builder too, but logs a warning and falls
back to an empty context if configuration loading fails. Prefer `builder()` in
applications that need to handle errors.

## Pick the right starting point

| Start with | Use it when | Installation discovery | Inherited environment |
| --- | --- | --- | --- |
| `CPathSea::builder().build()` | You want the normal application behavior | Yes. Uses configuration hints, the executable's location, then absolute `PATH` entries | Yes |
| `CPathSea::builder().tex_live(root).build()` | You know the TeX Live root and want that installation | No. Uses the supplied root | Yes, except inherited `TEXMFCNF` does not choose another tree |
| `CPathSea::builder().first_cnf_file(file).build()` | You know the exact configuration file to start from | No | Ordinary variables are inherited; inherited installation-selection variables are ignored |
| `CPathSea::builder().config_file(file).build()` | You want an exact, ordered list of configuration files | No | Yes |
| `CPathSea::builder().standalone().build()` | You want no automatic installation discovery or inherited variable overrides | No | No |

These settings can be combined where noted below. In particular,
`standalone()` disables automatic discovery and inherited variable overrides;
it does not undo an explicit root, config file, first config file, or
`variable()` override.

## What the default builder does

The default builder uses program name `cpathsea`. Set `.program("latex")`
when configuration has program-specific keys such as `TEXINPUTS.latex`.
It builds sequentially by default. Even with the crate's default `parallel`
feature enabled, call `.parallel(true)` to build large `ls-R` indexes with
Rayon. This setting changes index construction only, not lookup order or the
ability to query a shared context from multiple threads.

When no explicit config files or TeX root are supplied, configuration
selection follows this order:

1. Inherited `TEXMFCNF`, if present, selects the configuration search list.
   Entries are tried in order. A value that names a `texmf.cnf` file is
   accepted as well as a list of directories. An empty list element requests
   the normal installation defaults.
2. If the executable is in a recognizable TeX installation, use that tree.
   A portable `texmf.cnf` beside the executable is also supported.
3. Otherwise, inspect absolute `PATH` entries in order. A directory containing
   `kpsewhich` or `tex` is accepted only if its layout leads to a supported
   `texmf.cnf` location.
4. If none of these finds configuration, continue without `texmf.cnf`.

An inherited `TEXMFROOT` supplies the installation root when one is not
explicitly selected. The configuration search location and the installation
root are separate choices: `TEXMFCNF` selects files; `TEXMFROOT` sets the
installation base and the `SELFAUTO*` variables. The first applicable root
source wins; for example, a root inferred from an executable is not used when
an explicit `TEXMFCNF` list points to an unrelated tree.

The default builder does not search for `kpsewhich` beside the application.
It looks at the running executable's path to recognize an installation, then
checks executable names in `PATH` if needed. If your application should use
the first supported TeX installation containing `kpsewhich` or `tex`, use
`resolve_tex_environment()` instead. That helper checks the application's
directory for those programs, then walks `PATH`, and returns `None` when it
cannot recognize a compatible installation. It does not run either program.

If a TeX Live root is selected, its `texmf.cnf` files are searched using the
installation's own defaults, including the platform-specific `bin` location,
the installation root, `texmf-local`, `texmf-dist`, and `texmf` configuration
directories. This is based on the actual layout, not a hard-coded release
year. The installed `texmf.cnf` determines settings such as `TEXMFLOCAL`.

Normal environment variables are copied into this context and can override
configuration values. For example, inherited `TEXINPUTS` can override the
file paths from the selected `texmf.cnf`. `Builder::variable(name, value)` sets an instance-local
override that takes precedence over the inherited value. No builder method
changes the process environment.

## Control the configuration

### Select a TeX Live root

Use the directory containing `bin` and the `texmf-*` trees. This does not need
to include a year in its name.

```rust,no_run
let tex = cpathsea::CPathSea::builder()
    .tex_live("D:/texlive/2026")
    .program("latex")
    .build()?;
# Ok::<(), std::io::Error>(())
```

The root is explicit, so the library does not choose an installation from the
executable location or `PATH`. Other inherited environment variables still
apply. To isolate it from them:

```rust,no_run
let tex = cpathsea::CPathSea::builder()
    .standalone()
    .tex_live("D:/texlive/2026")
    .build()?;
# Ok::<(), std::io::Error>(())
```

### Start from one known configuration file

The first file is required, must be readable UTF-8, and is loaded before any
other configuration. Its `TEXMFCNF` is then expanded once to select later
files; earlier files have priority. Relative paths are resolved against the
first file's directory. If it does not define `TEXMFCNF`, an installation
root inferred from the file location or its `TEXMFROOT` supplies defaults.
When no installation can be inferred, only the first file is loaded.

This mode does not inspect the executable or `PATH` to select another
installation. Inherited `TEXMFCNF`, `TEXMFROOT`, and `SELFAUTO*` values cannot
redirect the first-file selection. An explicit `.variable("TEXMFCNF", ...)` is
applied after inherited selection variables are cleared. Other inherited
variables, such as `TEXINPUTS`, still apply unless `.standalone()` is used.

```rust,no_run
let tex = cpathsea::CPathSea::builder()
    .first_cnf_file("./settings/texmf.cnf")
    .program("latex")
    .build()?;
println!("{:?}", tex.config_files());
# Ok::<(), std::io::Error>(())
```

The `CPathSea::from_first_cnf_file(file)` convenience method has the same
two-stage behavior. Add `.standalone()` to prevent unrelated environment
overrides.

### Supply an exact configuration list

Use `config_file()` when the files and their order are already known. Every
listed file is required and must be readable UTF-8. They are loaded in call
order; earlier definitions win. This mode does not follow `TEXMFCNF` from
those files and cannot be combined with `first_cnf_file()`.

```rust,no_run
let tex = cpathsea::CPathSea::builder()
    .config_file("./settings/site.cnf")
    .config_file("./settings/project.cnf")
    .build()?;
# Ok::<(), std::io::Error>(())
```

If a listed file is inside a recognized TeX tree, its parent can be used to
infer the installation root. Otherwise, inherited `TEXMFROOT` may still
provide the root unless `.standalone()` is set. Provide search roots or
variables as needed.

### Skip automatic discovery

`standalone()` means: do not choose an installation from the executable or
`PATH`, and do not import environment-variable overrides. It does not mean
"search nothing". Use `variable()`, `search_root()`, `first_cnf_file()`, or
`config_file()` to supply what the application needs.

```rust,no_run
let tex = cpathsea::CPathSea::builder()
    .standalone()
    .search_root("./my-tex-files")
    .variable("TEXINPUTS", "./my-tex-files/tex//")
    .build()?;
let article = tex.find_path("article.cls", cpathsea::FileFormat::TeX, false);
# Ok::<(), std::io::Error>(())
```

`search_root()` is a fallback tree and a source for filename databases. It
does not load `texmf.cnf` or turn the directory into a TeX installation.

## How a lookup finds a file

`find_path(name, format, must_exist)` derives a path list from the selected
format. Configuration variables, environment overrides, built-in defaults,
and program-specific variables are combined and expanded. `find_path` also
applies that format's suffix rules; `path_search(path, name, must_exist)` uses
the supplied, already-expanded path and adds no suffix.

Elements are searched in order. An ordinary element covered by a loaded
`ls-R` index is checked in that index first. Without a covering index, files
are searched on disk. If the index covers the element but has no match, disk
fallback occurs only when `must_exist` is true. A `!!` element is database-only:
it never falls back to disk, even with `must_exist = true`. `find_paths()`
keeps the same order and lazily yields all distinct results.

Database files are loaded only when the first lookup needs them. The database
search path comes from `TEXMFDBS` and, when configured, the TeX installation's
default database roots. `search_root()` supplies the fallback path for formats
whose configured path leaves a default slot to fill. It does not select or
load `texmf.cnf`. Consequently,
`build()` can succeed without a TeX installation, but an unconfigured context
then searches only its available paths and roots. Use `config_files()` to see
which configuration files were read, `init_format()` to inspect an expanded
format path, `path_db()` to initialize and inspect the filename index, and
`db_dir_list()` to see roots with a successfully loaded nonempty index.

For `cpsewhich`, default startup enables parallel index construction; pass
`--no-parallel` to turn it off. The Rust library defaults to sequential index
construction and enables it per context with `.parallel(true)`. Lookup results
and their order are the same either way.
