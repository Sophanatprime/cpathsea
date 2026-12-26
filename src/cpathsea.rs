/* cpathsea.rs: CPathSea struct.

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

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use crate::db::{Db, DbAliases, DbDirectories, DbPaths};
use crate::types::*;
use parking_lot::RwLock;
use std::path::PathBuf;

/// A thread-safe, instance-local TeX file search context.
///
/// Configuration is read at construction. Format paths, filename databases and
/// font maps are cached on demand. Share the instance by reference or via
/// [`std::sync::Arc`]; changing settings requires exclusive access.
///
/// ```no_run
/// use cpathsea::{CPathSea, FileFormat};
/// # fn main() -> std::io::Result<()> {
/// let tex = CPathSea::builder()
///     .program("latex")
///     .first_cnf_file("/opt/tex/texmf.cnf")
///     .build()?;
/// for file in tex.config_files() {
///     println!("loaded {}", file.display());
/// }
/// if let Some(path) = tex.find_path("article.cls", FileFormat::TeX, true) {
///     println!("{}", path.display());
/// }
/// # Ok(())
/// # }
/// ```
pub struct CPathSea {
    pub(crate) record_input: Option<RecordInput>, // for --recorder
    pub(crate) cnf: Cnf,
    pub(crate) variables: HashMap<String, String>,
    pub(crate) config_files: Vec<PathBuf>,
    pub(crate) cnf_path: String,
    pub(crate) roots: Vec<String>,
    pub(crate) parallel: bool,
    pub(crate) program_prefix: Option<String>,
    pub(crate) fallback_font: Option<String>,
    pub(crate) fallback_resolutions: Vec<u32>,
    pub(crate) suffixes: foldhash::HashMap<(usize, bool), Vec<String>>,
    pub(crate) paths: [OnceLock<String>; FileFormat::counts()],

    db: OnceLock<Db>,
    pub(crate) font_map: OnceLock<crate::fontmap::FontMap>,

    pub(crate) debug: DebugKinds,

    pub(crate) program_name: String,
    directories: RwLock<foldhash::HashMap<String, Option<PathBuf>>>,
    recursive_dirs: RwLock<foldhash::HashMap<String, Arc<[PathBuf]>>>,
}

impl Default for CPathSea {
    fn default() -> Self {
        Self::new()
    }
}
impl CPathSea {
    pub(crate) fn empty() -> Self {
        CPathSea {
            record_input: None,
            cnf: Cnf::default(),
            variables: HashMap::new(),
            config_files: Vec::new(),
            cnf_path: String::new(),
            roots: Vec::new(),
            parallel: false,
            program_prefix: None,
            fallback_font: None,
            fallback_resolutions: Vec::new(),
            suffixes: foldhash::HashMap::default(),
            paths: std::array::from_fn(|_| OnceLock::new()),
            db: OnceLock::new(),
            font_map: OnceLock::new(),
            debug: DebugKinds::default(),
            program_name: String::new(),
            directories: RwLock::default(),
            recursive_dirs: RwLock::default(),
        }
    }

    /// Iterate over existing directories matched by one expanded path element.
    /// `//` descends recursively; pass neither a path list nor a leading `!!`.
    /// Completed directory expansions are reused until [`Self::reset_search`].
    /// Stopping a recursive traversal early never publishes a partial list.
    pub fn element_dirs(&self, element: &str) -> impl Iterator<Item = PathBuf> + Send + '_ {
        if element.contains("//") {
            return either::Either::Left(self.recursive_element_dirs(element));
        }
        let cached = self.directories.read().get(element).cloned();
        let directory = cached.unwrap_or_else(|| {
            let dir = std::path::Path::new(element)
                .is_dir()
                .then(|| PathBuf::from(element));
            self.directories
                .write()
                .insert(element.to_owned(), dir.clone());
            dir
        });
        either::Either::Right(directory.into_iter())
    }

    fn recursive_element_dirs(&self, element: &str) -> impl Iterator<Item = PathBuf> + Send + '_ {
        if let Some(dirs) = self.recursive_dirs.read().get(element).cloned() {
            return either::Either::Left((0..dirs.len()).map(move |index| dirs[index].clone()));
        }
        let mut walk = crate::elt_dirs::element_dirs(self, element);
        let mut pending = Some((element.to_owned(), Vec::new()));
        either::Either::Right(std::iter::from_fn(move || {
            let (_, dirs) = pending.as_mut()?;
            if let Some(dir) = walk.next() {
                dirs.push(dir.clone());
                return Some(dir);
            }
            let (key, dirs) = pending.take()?;
            self.recursive_dirs
                .write()
                .entry(key)
                .or_insert_with(|| dirs.into());
            None
        }))
    }

    /// Start a configuration that reads process environment and attempts to find
    /// a TeX tree for the current executable or on `PATH`.
    ///
    /// An explicit `TEXMFCNF` selects configuration files; `TEXMFROOT` selects
    /// the installation root. Otherwise, a supported tree beside the executable
    /// is preferred over trees found on `PATH`. No external program is run.
    /// Missing configuration is not an error: the resulting context has only
    /// the current directory and explicitly supplied roots unless its paths are
    /// otherwise configured. The `ls-R` index is read lazily on first lookup.
    ///
    /// To propagate configuration errors instead of falling back to an empty
    /// context, call [`Self::builder`] and then [`crate::Builder::build`]. Choose
    /// [`crate::Builder::tex_live`] to pin a root,
    /// [`crate::Builder::first_cnf_file`] to pin the bootstrap file, or
    /// [`crate::Builder::standalone`] to disable discovery and environment
    /// overrides. See `BUILDER.md` for a comparison of the modes.
    pub fn builder() -> crate::Builder {
        crate::Builder::default()
    }

    /// Discover configuration for program `cpathsea`. On a read error log a warning
    /// and use an empty standalone instance. Use [`Self::builder`] to propagate errors.
    pub fn new() -> CPathSea {
        Self::new_with_program("cpathsea")
    }
    /// Load a required first configuration file and follow its `TEXMFCNF` once.
    ///
    /// Equivalent to `CPathSea::builder().first_cnf_file(file).build()`.
    /// Unlike [`Self::new`], this never silently falls back to another installation.
    ///
    /// # Errors
    /// Returns the configuration or UTF-8 error reported by [`crate::Builder::build`].
    pub fn from_first_cnf_file(file: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::builder().first_cnf_file(file).build()
    }

    /// Like [`Self::new`], but select the given program qualifier before loading configuration.
    pub fn new_with_program(program: impl Into<String>) -> CPathSea {
        let program = program.into();
        Self::builder()
            .program(&program)
            .build()
            .unwrap_or_else(|err| {
                log::warn!("Unable to load configuration: {err}");
                Self::builder()
                    .program(program)
                    .standalone()
                    .build()
                    .expect("empty configuration")
            })
    }

    /// Invalidate cached directories, format paths, filename indexes and font maps.
    /// This does not reload configuration files or the process environment.
    pub fn reset_search(&mut self) {
        self.directories.get_mut().clear();
        self.recursive_dirs.get_mut().clear();
        self.db.take();
        self.font_map.take();
        for path in &mut self.paths {
            path.take();
        }
    }

    /// Whether parallel index construction is compiled in and enabled for this instance.
    pub fn parallel_enabled(&self) -> bool {
        self.parallel
    }
    pub(crate) fn env(&self, key: &str) -> Option<&str> {
        let value = self.variables.get(key);
        #[cfg(windows)]
        let value = value.or_else(|| {
            self.variables
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value)
        });
        value.map(String::as_str).filter(|value| !value.is_empty())
    }

    /// Configure bitmap resolution, mode and optional fallback font, then reset searches.
    /// `prefix` selects program-specific `FONTS`, `HEADERS` and `SIZES` variables.
    /// This never invokes a font generator.
    pub fn init_prog(
        &mut self,
        prefix: &str,
        dpi: u32,
        mode: Option<&str>,
        fallback: Option<&str>,
    ) {
        self.program_prefix = Some(prefix.to_owned());
        self.variables
            .insert("MAKETEX_BASE_DPI".into(), dpi.to_string());
        self.variables
            .insert("MAKETEX_MODE".into(), mode.unwrap_or("/").to_owned());
        self.fallback_font = fallback.map(str::to_owned);
        self.fallback_resolutions = crate::tex_glyph::sizes(self, Vec::new());
        self.reset_search();
    }

    /// Actual configuration files in load order. For a given key, earlier files win.
    /// An empty slice means no files were loaded.
    pub fn config_files(&self) -> &[PathBuf] {
        &self.config_files
    }

    /// Program qualifier used for configuration and variable lookup.
    pub fn program_name(&self) -> &str {
        &self.program_name
    }

    /// Change the program qualifier and invalidate program-dependent paths and font maps.
    /// An empty name is ignored. Configuration files and the filename index are retained.
    pub fn reset_program_name(&mut self, program: impl Into<String>) {
        let program = program.into();
        if !program.is_empty() && program != self.program_name {
            self.variables.insert("progname".into(), program.clone());
            self.program_name = program;
            self.font_map.take();
            for (index, path) in self.paths.iter_mut().enumerate() {
                if index != FileFormat::Cnf as usize && index != FileFormat::Db as usize {
                    path.take();
                }
            }
        }
    }

    /// Override a variable on this instance and invalidate search caches.
    /// Changing `TEXMFCNF` here does not reload configuration; construct a new instance instead.
    pub fn set_variable(&mut self, key: impl Into<String>, value: impl ToString) {
        self.variables.insert(key.into(), value.to_string());
        self.reset_search();
    }

    /// Check whether `TEX_HUSH` suppresses `topic`, accounting for `all` and `none`.
    pub fn tex_hush(&self, topic: &str) -> bool {
        match self.var_value("TEX_HUSH").as_deref() {
            Some("all") => true,
            None | Some("none") => false,
            Some(value) => {
                crate::path_search::PathElement::new(value, false).any(|part| part == topic)
            }
        }
    }

    /// Open the first [`Self::find_raw_path`] match for reading with disk fallback enabled.
    /// No filename policy is applied automatically; use [`crate::FileSecurity`] if needed.
    ///
    /// # Errors
    /// Returns [`std::io::ErrorKind::NotFound`] on a miss, or the file open error.
    pub fn open_file(&self, name: &str, format: FileFormat) -> std::io::Result<std::fs::File> {
        let path = self.find_raw_path(name, format, true).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{format:?} file not found: {name}"),
            )
        })?;
        std::fs::File::open(path)
    }

    /// Borrow the merged configuration by exact key, before variable expansion
    /// and overrides. `get("TEXINPUTS")` does not try `TEXINPUTS.<program>`;
    /// [`Self::cnf_get`] does. Use [`Self::var_value`] for effective values.
    pub fn cnf_hash(&self) -> &Cnf {
        &self.cnf
    }
    pub(crate) fn database(&self) -> &Db {
        self.db.get_or_init(|| crate::db::init_db(self))
    }

    /// Return the filename index, loading configured `ls-R` files on first access.
    pub fn path_db(&self) -> &DbPaths {
        &self.database().path_db
    }

    /// Return database aliases, initializing the filename database if needed.
    pub fn alias_db(&self) -> &DbAliases {
        &self.database().alias_db
    }

    /// Return roots of successfully loaded, nonempty indexes. This may be a
    /// subset of [`Self::format_paths`] for [`FileFormat::Db`].
    pub fn db_dir_list(&self) -> &DbDirectories {
        &self.database().db_dirs
    }

    /// Like [`Self::find_path`], but format the first hit with
    /// [`crate::kpsewhich::output`]. A non-UTF-8 first path yields `None`.
    pub fn find_file(&self, name: &str, format: FileFormat, must_exist: bool) -> Option<String> {
        self.find_path(name, format, must_exist)
            .and_then(crate::path_search::into_output)
    }

    /// Find the first file using format-specific suffixes and search paths.
    /// Unlike [`Self::path_search`], this chooses the path from `format` and
    /// can append a suffix. Use [`Self::find_paths`] for multiple hits.
    /// `must_exist` permits a disk retry after a database miss, except under `!!`.
    /// No missing file is generated. On Windows this restores long names and case;
    /// use [`Self::find_raw_path`] if you only need a path for file I/O.
    pub fn find_path(&self, name: &str, format: FileFormat, must_exist: bool) -> Option<PathBuf> {
        self.find_paths(name, format, must_exist, false).next()
    }

    /// Find the first match for [`std::fs::File::open`] or other file operations.
    ///
    /// Uses the same format paths, suffixes and `must_exist` rules as [`Self::find_path`].
    /// On Windows this skips restoring long names and case, so the path may retain
    /// a short name or the spelling from the query or index. On other platforms
    /// the two methods are identical. Use [`Self::open_file`] to open the file directly.
    pub fn find_raw_path(
        &self,
        name: &str,
        format: FileFormat,
        must_exist: bool,
    ) -> Option<PathBuf> {
        self.find_raw_paths(name, format, must_exist, false).next()
    }

    /// UTF-8 counterpart of [`Self::find_paths`]. Non-UTF-8 results are skipped.
    pub fn find_file_generic<'a>(
        &'a self,
        name: &'a str,
        format: FileFormat,
        must_exist: bool,
        all: bool,
    ) -> impl Iterator<Item = String> + Send + 'a {
        self.find_paths(name, format, must_exist, all)
            .filter_map(crate::path_search::into_output)
    }

    /// Iterate over native paths in search order. Lookup starts on the first `next()`.
    /// On Windows, each hit is resolved to its on-disk spelling when possible,
    /// preserving relative components without caching the result.
    /// With `all` false, yield at most one path; otherwise suppress repeated matches.
    /// `must_exist` allows disk fallback after an index miss but never overrides `!!`.
    pub fn find_paths<'a>(
        &'a self,
        name: &'a str,
        format: FileFormat,
        must_exist: bool,
        all: bool,
    ) -> impl Iterator<Item = PathBuf> + Send + 'a {
        crate::tex_file::find::<{ cfg!(windows) }>(self, name, format, must_exist, all)
    }

    /// Like [`Self::find_paths`], but skip Windows long-name and case restoration
    /// as in [`Self::find_raw_path`]. Lookup starts on the first `next()`.
    /// With `all` false, yield at most one hit; otherwise yield distinct matches
    /// in search order. `must_exist` permits disk retry except under `!!`.
    pub fn find_raw_paths<'a>(
        &'a self,
        name: &'a str,
        format: FileFormat,
        must_exist: bool,
        all: bool,
    ) -> impl Iterator<Item = PathBuf> + Send + 'a {
        crate::tex_file::find::<false>(self, name, format, must_exist, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_lookup_iterators_does_not_initialize_search() {
        let cpse = CPathSea::empty();
        let _paths = cpse.find_paths("plain.tex", FileFormat::TeX, false, true);
        let _raw = cpse.find_raw_paths("plain", FileFormat::TeX, true, true);
        let _files = cpse.find_file_generic("plain", FileFormat::TeX, true, true);
        let _explicit = cpse.all_path_search(".", "plain.tex");
        assert!(cpse.paths[FileFormat::TeX as usize].get().is_none());
        assert!(cpse.db.get().is_none());
    }

    #[test]
    fn instance_is_send_and_sync() {
        fn require_send_sync<T: Send + Sync>() {}
        require_send_sync::<CPathSea>();
        require_send_sync::<&CPathSea>();
    }
}
