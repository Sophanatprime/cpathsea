/* config.rs: configuration.

This file is a Rust rewrite of the https://tug.org/kpathsea/.

Copyright 2025-2026 Wenjian Chern.

Original C implementation:
  Copyright 1994, 1995, 1996, 1997, 2008, 2009, 2011, 2012, 2016,
            2017, 2018, 2019 Karl Berry.
  Copyright 1997-2005 Olaf Weber.

This library is free software; you can redistribute it and/or
modify it under the terms of the GNU Lesser General Public
License as published by the Free Software Foundation; either
version 2.1 of the License, or (at your option) any later version.

This library is distributed in the hope that it will be useful,
but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
Lesser General Public License for more details.

You should have received a copy of the GNU Lesser General Public License
along with this library; if not, see <http://www.gnu.org/licenses/>. */

use crate::{
    cnf::{load_files, CNF_NAME},
    types::ENV_SEP,
    CPathSea,
};
use std::{
    collections::HashMap,
    env, io,
    path::{Path, PathBuf},
};

/// Configures a single [`CPathSea`] instance. No method changes the process environment.
///
/// Choose [`Self::first_cnf_file`] for two-stage loading, [`Self::config_file`]
/// for an exact ordered list, or [`Self::tex_live`] for installation defaults.
#[derive(Default)]
pub struct Builder {
    program: Option<String>,
    installation: Option<PathBuf>,
    resolved_bin: Option<PathBuf>,
    first_cnf_file: Option<PathBuf>,
    files: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    variables: HashMap<String, String>,
    standalone: bool,
    parallel: bool,
    debug: crate::types::DebugKinds,
    fallback_font: Option<String>,
    fallback_resolutions: Vec<u32>,
}

pub(crate) fn normalize_separators(text: String) -> String {
    #[cfg(windows)]
    if let Some(first) = text.find('\\') {
        let mut bytes = text.into_bytes();
        for byte in &mut bytes[first..] {
            if *byte == b'\\' {
                *byte = b'/';
            }
        }
        return String::from_utf8(bytes).expect("ASCII separator replacement preserves UTF-8");
    }
    text
}

pub(crate) fn path_string(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 search path"))?;
    Ok(normalize_separators(text.to_owned()))
}

fn tree_root(dir: &Path) -> Option<PathBuf> {
    let root = if dir.ends_with("web2c") {
        let tree = dir.parent()?;
        if !["texmf-dist", "texmf", "texmf-local"]
            .iter()
            .any(|name| tree.ends_with(name))
        {
            return None;
        }
        let base = tree.parent()?;
        if base.ends_with("share") {
            base.parent()?
        } else {
            base
        }
    } else {
        dir
    };
    [
        "texmf-dist/web2c",
        "texmf/web2c",
        "share/texmf-dist/web2c",
        "share/texmf/web2c",
    ]
    .iter()
    .any(|sub| root.join(sub).join(CNF_NAME).is_file())
    .then(|| root.to_owned())
}

fn from_bin(dir: &Path) -> Option<PathBuf> {
    let bin = if dir.ends_with("bin") {
        dir
    } else {
        dir.parent()?
    };
    if !bin.ends_with("bin") {
        return None;
    }
    let root = bin.parent()?;
    tree_root(root).or_else(|| root.join(CNF_NAME).is_file().then(|| root.to_owned()))
}

fn installation_from_bin(bin: &Path) -> Option<(PathBuf, PathBuf)> {
    bin.to_str()?;
    Some((from_bin(bin)?, bin.to_owned()))
}

/// Return an isolated [`Builder`] for the current executable's TeX tree or one on `PATH`.
///
/// Look for `kpsewhich` or `tex` beside the current executable first, then
/// in each absolute `PATH` directory in order. A single executable suffices
/// if its installation has a recognized `texmf.cnf` location. Returns `None`
/// if no compatible installation is found.
/// No program is run. [`Builder::build`] reads the configuration and reports
/// I/O or UTF-8 errors. The builder ignores inherited variable overrides.
///
/// ```no_run
/// if let Some(builder) = cpathsea::resolve_tex_environment() {
///     let tex = builder.program("xelatex").build()?;
///     let article = tex.find_path("article.cls", cpathsea::FileFormat::TeX, true);
/// }
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn resolve_tex_environment() -> Option<Builder> {
    let (root, bin) = env::current_exe()
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .and_then(installation_in_dir)
        .or_else(installation_on_path)?;
    Some(Builder {
        resolved_bin: Some(bin),
        ..Builder::default().standalone().tex_live(root)
    })
}

fn installation_on_path() -> Option<(PathBuf, PathBuf)> {
    let paths = env::var_os("PATH")?;
    env::split_paths(&paths)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| installation_in_dir(&dir))
}

fn installation_in_dir(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let programs = if cfg!(windows) {
        ["kpsewhich.exe", "tex.exe"]
    } else {
        ["kpsewhich", "tex"]
    };
    programs.iter().find_map(|program| {
        let exe = dir.join(program);
        let metadata = exe.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
        installation_from_bin(dir).or_else(|| {
            let target = std::fs::canonicalize(exe).ok()?;
            installation_from_bin(target.parent()?)
        })
    })
}

fn config_dir(entry: &str) -> &str {
    if entry == CNF_NAME {
        return ".";
    }
    entry
        .strip_suffix(CNF_NAME)
        .filter(|prefix| prefix.ends_with('/'))
        .map_or(entry, |prefix| {
            if prefix == "/" || prefix.ends_with(":/") {
                prefix
            } else {
                prefix.trim_end_matches('/')
            }
        })
}

fn joined_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> io::Result<String> {
    let mut result = String::new();
    for path in paths {
        if !result.is_empty() {
            result.push(ENV_SEP);
        }
        if path.as_os_str().is_empty() {
            result.push('.');
        } else {
            result.push_str(&path_string(path)?);
        }
    }
    Ok(result)
}

fn installation_paths(
    cpse: &mut CPathSea,
    root: &Path,
    exe_dir: Option<&Path>,
) -> io::Result<String> {
    let mut defaults = Vec::new();

    let bin = root.join("bin");
    let location = if let Some(dir) =
        exe_dir.filter(|dir| *dir == bin || dir.parent() == Some(bin.as_path()))
    {
        dir.to_owned()
    } else if cfg!(windows) {
        bin.join("windows")
    } else {
        std::fs::read_dir(&bin)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .find(|dir| dir.join("kpsewhich").is_file())
            .unwrap_or_else(|| bin.clone())
    };
    for (key, path) in [
        ("SELFAUTOLOC", location.as_path()),
        ("SELFAUTODIR", &bin),
        ("SELFAUTOPARENT", root),
        ("SELFAUTOGRANDPARENT", root.parent().unwrap_or(root)),
    ] {
        cpse.variables.insert(key.into(), path_string(path)?);
    }
    for base in [location.as_path(), bin.as_path(), root] {
        if base == root {
            if let Some(parent) = root.parent() {
                defaults.push(parent.join("texmf-local/web2c"));
            }
        }
        defaults.push(base.to_owned());
        for prefix in ["share", ""] {
            for tree in ["texmf-local", "texmf-dist", "texmf"] {
                defaults.push(base.join(prefix).join(tree).join("web2c"));
            }
        }
    }
    joined_paths(defaults.iter().map(PathBuf::as_path))
}

fn find_configs(
    cpse: &mut CPathSea,
    config: Option<&str>,
    defaults: &str,
    base: Option<&Path>,
    files: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let dirs = crate::expand::default_expand(cpse, config.unwrap_or_default(), defaults);
    let expanded = crate::expand::brace_expand(cpse, &dirs);
    #[cfg(windows)]
    let expanded = expanded.replace('\\', "/");
    for entry in crate::path_search::PathElement::new(&expanded, false) {
        let dir = config_dir(entry);
        let resolved;
        let dir = if let Some(base) = base.filter(|_| Path::new(dir).is_relative()) {
            resolved = path_string(&base.join(dir))?;
            &resolved
        } else {
            dir
        };
        if base.is_some_and(|base| Path::new(dir) == base)
            && files[0].file_name().is_some_and(|name| name == CNF_NAME)
        {
            continue;
        }
        if !cpse.cnf_path.is_empty() {
            cpse.cnf_path.push(ENV_SEP);
        }
        cpse.cnf_path.push_str(dir);
        let mut add = |dir: &Path| {
            let file = dir.join(CNF_NAME);
            if file.is_file()
                && (base.is_none()
                    || !files.iter().any(|old| {
                        old == &file || same_file::is_same_file(old, &file).unwrap_or(false)
                    }))
            {
                files.push(file);
            }
        };
        if dir.contains("//") {
            for directory in crate::elt_dirs::element_dirs(cpse, dir) {
                add(&directory);
            }
        } else {
            add(Path::new(dir));
        }
    }
    Ok(())
}

fn load_first(
    cpse: &mut CPathSea,
    first: PathBuf,
    installation: Option<PathBuf>,
) -> io::Result<()> {
    load_files(cpse, std::slice::from_ref(&first))?;
    let mut files = vec![first];
    let base = std::path::absolute(&files[0])?;
    let base = base.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "missing configuration directory",
        )
    })?;
    cpse.cnf_path = path_string(base)?;
    let mut root = installation
        .as_deref()
        .map(std::path::absolute)
        .transpose()?
        .or_else(|| tree_root(base));
    let mut defaults = match root.as_deref() {
        Some(dir) => installation_paths(cpse, dir, None)?,
        None => String::new(),
    };
    if installation.is_none() {
        if let Some(value) =
            crate::var_value(cpse, "TEXMFROOT").filter(|value| !value.contains('$'))
        {
            let dir = base.join(value);
            if root.as_ref() != Some(&dir) {
                defaults = installation_paths(cpse, &dir, None)?;
                root = Some(dir);
            }
        }
    }
    if let Some(dir) = &root {
        cpse.variables.insert("TEXMFROOT".into(), path_string(dir)?);
    }
    let config = crate::cnf_get(cpse, "TEXMFCNF");
    find_configs(cpse, config.as_deref(), &defaults, Some(base), &mut files)?;
    if root.is_none() {
        if let Some(dir) = files[1..]
            .iter()
            .filter_map(|file| file.parent())
            .find_map(tree_root)
        {
            installation_paths(cpse, &dir, None)?;
        }
    }
    load_files(cpse, &files[1..])?;
    cpse.config_files = files;
    Ok(())
}

impl Builder {
    /// Set the program qualifier used for variables such as `TEXINPUTS.latex`.
    pub fn program(mut self, name: impl Into<String>) -> Self {
        self.program = Some(name.into());
        self
    }
    /// Select an installation root instead of inferring it from the executable or `PATH`.
    ///
    /// Pass the directory containing `bin` and `texmf-dist`, with or without a
    /// year component. The installation's configuration determines `TEXMFLOCAL`
    /// and `TEXMFDBS`. Inherited `TEXMFCNF` does not select a different tree,
    /// but other variables can still override its settings. Combine with
    /// [`Self::standalone`] for isolation. Unlike [`Self::first_cnf_file`],
    /// this does not require a configuration file to exist.
    pub fn tex_live(mut self, root: impl Into<PathBuf>) -> Self {
        self.installation = Some(root.into());
        self.resolved_bin = None;
        self
    }
    /// Read this UTF-8 file first, then follow its `TEXMFCNF` once.
    ///
    /// Relative entries are resolved against the first file's directory. Earlier
    /// files take precedence. Without `TEXMFCNF`, use the selected TeX tree's
    /// defaults, or only this file if no tree can be inferred. This bypasses
    /// installation discovery and cannot be combined with [`Self::config_file`].
    /// Use [`Self::standalone`] to ignore all inherited variable overrides too.
    pub fn first_cnf_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.first_cnf_file = Some(file.into());
        self
    }
    /// Add a required file to an exact list, highest priority first. Do not follow `TEXMFCNF`.
    pub fn config_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.files.push(file.into());
        self
    }
    /// Add a database root and fallback recursive search tree for unconfigured formats.
    /// This does not discover `texmf.cnf`. Use [`Self::tex_live`] for a full
    /// installation. `TEXMFDBS` and format-specific variables can override the roots.
    pub fn search_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.roots.push(root.into());
        self
    }
    /// Set an instance-local environment override, even in standalone mode.
    pub fn variable(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }
    /// Disable automatic installation discovery and inherited variable overrides.
    /// Explicit [`Self::tex_live`], [`Self::config_file`], [`Self::first_cnf_file`]
    /// and [`Self::variable`] settings still apply. Tilde expansion can still
    /// consult the current user's home directory when `HOME` is not supplied.
    pub fn standalone(mut self) -> Self {
        self.standalone = true;
        self
    }
    /// Enable logging for the selected operations.
    pub fn debug(mut self, flags: crate::types::DebugKinds) -> Self {
        self.debug = flags;
        self
    }
    /// Build large `ls-R` indexes in parallel when compiled with the `parallel` feature.
    /// Each lookup still visits path elements lazily in order. Independent lookups
    /// may share a single instance concurrently regardless of this setting.
    pub fn parallel(mut self, enabled: bool) -> Self {
        self.parallel = enabled;
        self
    }
    /// Set `MAKETEX_MODE` for existing bitmap font lookups.
    pub fn bitmap_mode(self, mode: impl Into<String>) -> Self {
        self.variable("MAKETEX_MODE", mode)
    }
    /// Select a final fallback font for bitmap searches.
    pub fn fallback_font(mut self, name: impl Into<String>) -> Self {
        self.fallback_font = Some(name.into());
        self
    }
    /// Supply default bitmap resolutions in DPI; zeroes and duplicates are ignored.
    pub fn fallback_resolutions(mut self, sizes: impl IntoIterator<Item = u32>) -> Self {
        self.fallback_resolutions = sizes.into_iter().filter(|size| *size > 0).collect();
        self.fallback_resolutions.sort_unstable();
        self.fallback_resolutions.dedup();
        self
    }
    /// Load configuration and prepare an instance. Indexes are initialized on demand.
    ///
    /// # Errors
    /// Returns an error for incompatible file selections, unreadable required files,
    /// or invalid UTF-8. An empty automatic search is not an error.
    pub fn build(self) -> io::Result<CPathSea> {
        if self.first_cnf_file.is_some() && !self.files.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "first_cnf_file and config_file are mutually exclusive",
            ));
        }
        let mut cpse = CPathSea::empty();
        cpse.debug = self.debug;
        cpse.program_name = self
            .program
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "cpathsea".into());
        cpse.parallel = self.parallel && cfg!(feature = "parallel");
        if !self.standalone {
            cpse.variables
                .extend(env::vars_os().filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                }));
        }
        #[cfg(windows)]
        if !self.standalone {
            if let Some(home) = crate::home_dir(None) {
                cpse.variables.entry("HOME".into()).or_insert(home);
            }
        }
        if self.first_cnf_file.is_some() {
            cpse.variables.retain(|key, _| {
                let base = key.split(['.', '_']).next().unwrap_or(key);
                ![
                    "TEXMFCNF",
                    "TEXMFROOT",
                    "SELFAUTOLOC",
                    "SELFAUTODIR",
                    "SELFAUTOPARENT",
                    "SELFAUTOGRANDPARENT",
                ]
                .iter()
                .any(|name| base.eq_ignore_ascii_case(name))
            });
        }
        cpse.variables
            .insert("progname".into(), cpse.program_name.clone());
        let explicit = self.installation.is_some();
        let configured = self.variables.contains_key("TEXMFCNF");
        cpse.variables.extend(self.variables);
        cpse.variables
            .entry("MAKETEX_MODE".into())
            .or_insert_with(|| "/".into());
        cpse.variables
            .entry("MAKETEX_BASE_DPI".into())
            .or_insert_with(|| "600".into());
        cpse.fallback_font = self.fallback_font;
        cpse.fallback_resolutions = crate::tex_glyph::sizes(&cpse, self.fallback_resolutions);
        if let Some(first) = self.first_cnf_file {
            load_first(&mut cpse, first, self.installation)?;
        } else {
            let exe = (!self.standalone)
                .then(|| env::current_exe().ok())
                .flatten();
            let exe_dir = exe.as_deref().and_then(Path::parent);
            let config = if self.files.is_empty() && (!explicit || configured) {
                cpse.env("TEXMFCNF").map(str::to_owned)
            } else {
                None
            };
            #[cfg(windows)]
            let config = config.map(|value| value.replace('\\', "/"));
            let portable = !explicit
                && self.files.is_empty()
                && config.is_none()
                && cpse.env("TEXMFROOT").is_none()
                && exe_dir
                    .is_some_and(|dir| dir.join(CNF_NAME).is_file() && from_bin(dir).is_none());
            let mut resolved_bin = self.resolved_bin;
            let root = self.installation.or_else(|| {
                if !self.files.is_empty() {
                    return self
                        .files
                        .iter()
                        .filter_map(|file| file.parent())
                        .find_map(tree_root);
                }
                if let Some(root) = cpse.env("TEXMFROOT") {
                    return Some(PathBuf::from(root));
                }
                if let Some(value) = config.as_deref() {
                    let expanded = crate::expand::brace_expand(&cpse, value);
                    if let Some(root) = crate::path_search::PathElement::new(&expanded, false)
                        .map(config_dir)
                        .find_map(|dir| tree_root(Path::new(dir)))
                    {
                        return Some(root);
                    }
                    if !value.contains("$SELFAUTO")
                        && !value.contains("${SELFAUTO")
                        && !crate::path_search::PathElement::new(value, true).any(str::is_empty)
                    {
                        return None;
                    }
                }
                if self.standalone || portable {
                    return None;
                }
                if let Some(root) = exe_dir.and_then(from_bin) {
                    return Some(root);
                }
                let (root, bin) = installation_on_path()?;
                resolved_bin = Some(bin);
                Some(root)
            });
            if explicit || !self.files.is_empty() {
                if let Some(root) = &root {
                    cpse.variables
                        .insert("TEXMFROOT".into(), path_string(root)?);
                }
            }
            let defaults = if let Some(root) = &root {
                installation_paths(&mut cpse, root, resolved_bin.as_deref().or(exe_dir))?
            } else {
                if let Some(dir) = exe_dir {
                    cpse.variables
                        .insert("SELFAUTOLOC".into(), path_string(dir)?);
                }
                if portable {
                    path_string(exe_dir.unwrap())?
                } else {
                    String::new()
                }
            };
            let mut files = self.files;
            if files.is_empty() {
                find_configs(&mut cpse, config.as_deref(), &defaults, None, &mut files)?;
            } else {
                cpse.cnf_path = joined_paths(files.iter().filter_map(|file| file.parent()))?;
            }
            load_files(&mut cpse, &files)?;
            cpse.config_files = files;
        }
        cpse.roots = self
            .roots
            .iter()
            .map(|root| path_string(root))
            .collect::<io::Result<_>>()?;
        Ok(cpse)
    }
}
