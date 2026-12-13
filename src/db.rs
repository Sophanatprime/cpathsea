/* db.rs: an external database to avoid filesystem lookups.

This file is a Rust rewrite of the https://tug.org/kpathsea/.

Copyright 2025-2026 Wenjian Chern.

Original C implementation:
  Copyright 1994, 1995, 1996, 1997, 2008, 2009, 2011, 2012, 2014, 2016,
            2017 Karl Berry.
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
along with this library; if not, see <http://www.gnu.org/licenses/>.  */

use foldhash::HashMap;
use std::fs;
use std::sync::Arc;

use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

#[cfg(feature = "parallel")]
use rayon::prelude::*;

use same_file::is_same_file;

use crate::elt_dirs::element_dirs;
use crate::filename::key;
use crate::path_search::is_absolute_p;
use crate::path_search::PathComponent;
use crate::path_search::PathComponents;
use crate::path_search::PathElement;
use crate::tex_file::init_format;
use crate::types::*;
use crate::CPathSea;

/// Conventional filename of a TeX directory index.
pub const DB_NAME: &str = "ls-R";
/// Lowercase spelling accepted in addition to [`DB_NAME`].
pub const DB_NAME_LC: &str = "ls-r";
/// Index filenames in probe order. The same physical file is loaded only once.
pub const DB_NAMES: &[&str] = &[DB_NAME, DB_NAME_LC];
/// Filename of the optional alias table alongside an index.
pub const ALIAS_NAME: &str = "aliases";

#[derive(Debug, Default)]
/// Ordered `(directory, filename)` records from `ls-R`, including repeated names.
/// Reading a record does not check whether the file still exists. Obtain the
/// active index with [`CPathSea::path_db`].
pub struct DbPaths {
    entries: Vec<(Arc<String>, String)>,
    index: HashMap<compact_str::CompactString, usize>,
    duplicates: HashMap<usize, Vec<usize>>,
}
impl DbPaths {
    /// Create an empty index independent of any search context.
    pub fn new() -> Self {
        Self::default()
    }
    /// Count records, not unique filenames.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether the index has no records.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Append a directory and basename without consulting the filesystem.
    pub fn insert(&mut self, dir: impl AsRef<str>, filename: impl AsRef<str>) {
        self.add(Arc::new(dir.as_ref().to_owned()), filename.as_ref());
    }
    fn add(&mut self, dir: Arc<String>, filename: &str) {
        let id = self.entries.len();
        let first = *self
            .index
            .entry(key(filename, cfg!(windows)).as_ref().into())
            .or_insert(id);
        if first != id {
            self.duplicates.entry(first).or_default().push(id);
        }
        self.entries.push((dir, filename.to_owned()));
    }
    fn lookup(&self, name: &str) -> impl Iterator<Item = (&str, &str)> {
        self.index
            .get(key(name, cfg!(windows)).as_ref())
            .into_iter()
            .flat_map(|first| {
                std::iter::once(first).chain(self.duplicates.get(first).into_iter().flatten())
            })
            .map(|&id| {
                let (dir, file) = &self.entries[id];
                (dir.as_str(), file.as_str())
            })
    }
    /// Borrow `(directory, filename)` pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.entries.iter().map(|(dir, file)| (dir.as_ref(), file))
    }
    #[cfg(feature = "parallel")]
    /// Indexed parallel counterpart of [`Self::iter`], independent of the search switch.
    pub fn par_iter(&self) -> impl IndexedParallelIterator<Item = (&String, &String)> {
        self.entries
            .par_iter()
            .map(|(dir, file)| (dir.as_ref(), file))
    }
}

#[derive(Debug, Default)]
/// Ordered filename aliases from `aliases`, distinct from bitmap font maps.
/// Multiple real names may correspond to the same alias.
pub struct DbAliases(Vec<(String, String)>);
impl DbAliases {
    /// Create an empty alias table.
    pub fn new() -> Self {
        DbAliases::default()
    }

    /// Count all mappings, including duplicate aliases.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no mappings.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Append `(alias, real)`. The on-disk file uses the opposite column order.
    pub fn insert(&mut self, alias: String, real: String) {
        self.0.push((alias, real));
    }

    /// First real name matching `alias` exactly, without resolving further aliases.
    pub fn get_real_name(&self, alias: impl AsRef<str>) -> Option<&String> {
        self.0
            .iter()
            .find_map(|(name, real)| (alias.as_ref() == name).then_some(real))
    }
    /// All exact matches for an alias in insertion order, without deduplication.
    pub fn get_real_names<'db>(&'db self, alias: &'db str) -> impl Iterator<Item = &'db str> {
        self.0
            .iter()
            .filter_map(move |(name, real)| (alias == name).then_some(real.as_str()))
    }

    /// Borrow `(alias, real)` mappings in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.0.iter()
    }

    #[cfg(feature = "parallel")]
    /// Parallel iterator over `(alias, real)` mappings.
    pub fn par_iter(&self) -> rayon::slice::Iter<'_, (String, String)> {
        self.0.par_iter()
    }

    /// Borrow the alias column in mapping order, retaining duplicates.
    pub fn alias_names(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|v| &v.0)
    }

    /// Borrow the real-name column in the same order as [`Self::alias_names`].
    pub fn real_names(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|v| &v.1)
    }
}

#[derive(Debug, Default)]
/// Roots of loaded, nonempty indexes, **not** every directory listed in `ls-R`.
/// See [`CPathSea::db_dir_list`] for the active roots.
pub struct DbDirectories(Vec<String>);

impl DbDirectories {
    /// Create an empty root list.
    pub fn new() -> Self {
        DbDirectories::default()
    }

    /// Count roots in the list.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no roots have been recorded.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Append a root verbatim, without normalization or deduplication.
    pub fn insert(&mut self, dir: String) {
        self.0.push(dir);
    }

    /// Test exact string membership, including trailing separators. This does
    /// not test whether a child directory is covered by the index.
    pub fn contains(&self, dir: impl AsRef<str>) -> bool {
        self.0.iter().any(|item| item == dir.as_ref())
    }

    /// Borrow roots in loading order.
    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.0.iter()
    }

    #[cfg(feature = "parallel")]
    /// Indexed parallel counterpart of [`Self::iter`].
    pub fn par_iter(&self) -> impl IndexedParallelIterator<Item = &String> {
        self.0.par_iter()
    }
}

#[derive(Debug, Default)]
/// Standalone index, roots and alias table. Loading files into this object
/// does not replace the lazily initialized index of the supplied [`CPathSea`].
pub struct Db {
    pub(crate) path_db: DbPaths,       // the hash table for all ls-R's
    pub(crate) alias_db: DbAliases,    // the hash table for the aliases
    pub(crate) db_dirs: DbDirectories, // list of ls-R's
}

impl Db {
    /// Create an empty database without reading files.
    pub fn new() -> Db {
        Db::default()
    }

    /// Read `paths` in order, then `aliases`, skipping invalid or unreadable files.
    /// Use [`Self::add_path_db`] and [`Self::add_alias_db`] to check each result.
    ///
    /// ### Arguments
    /// - `paths`: paths to `ls-R` files.
    /// - `aliases`: paths to `aliases` files.
    pub fn new_with<NP, N, LP, L>(cpse: &CPathSea, paths: N, aliases: L) -> Db
    where
        N: Iterator<Item = NP>,
        NP: AsRef<Path>,
        L: Iterator<Item = LP>,
        LP: AsRef<Path>,
    {
        let mut db = Db::new();
        paths.for_each(|p| {
            path_db_build(cpse, &mut db, p);
        });
        aliases.for_each(|p| {
            alias_db_build(cpse, &mut db, p);
        });
        db
    }

    /// Return the `ls-R` database.
    pub fn db(&self) -> &DbPaths {
        &self.path_db
    }

    /// Return the `aliases` database.
    pub fn alias_db(&self) -> &DbAliases {
        &self.alias_db
    }

    /// Return the directories of `ls-R` files.
    pub fn db_dir_list(&self) -> &DbDirectories {
        &self.db_dirs
    }

    /// Append records from one UTF-8 `ls-R` file. Returns `true` if it added entries.
    pub fn add_path_db(&mut self, cpse: &CPathSea, path: impl AsRef<Path>) -> bool {
        path_db_build(cpse, self, path)
    }

    /// Append mappings from a UTF-8 `aliases` file. A readable empty file succeeds.
    pub fn add_alias_db(&mut self, cpse: &CPathSea, alias: impl AsRef<Path>) -> bool {
        alias_db_build(cpse, self, alias)
    }

    /// First matching real filename. See [`DbAliases::get_real_name`].
    pub fn get_real_name(&self, alias: impl AsRef<str>) -> Option<&String> {
        self.alias_db().get_real_name(alias)
    }

    /// All matching real filenames. See [`DbAliases::get_real_names`].
    pub fn get_real_names<'db>(&'db self, alias: &'db str) -> impl Iterator<Item = &'db str> {
        self.alias_db().get_real_names(alias)
    }
}

// if `dirname` contains any element beginning with a `.` (that is more than just `./`),
// return `true`. This is to allow "hidden" directories -- ones that don't get searched.
fn ignore_dir_p(dirname: &str) -> bool {
    for comp in Path::new(dirname).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(n) => {
                if n.as_encoded_bytes().starts_with(".".as_bytes()) {
                    return true;
                }
            }
            Component::ParentDir => return true, // `..`, not allowed
            Component::Prefix(_) => {}
            Component::RootDir => {}
        }
    }
    false
}

/// Build a `ls-R` database, return `true` if is succeed and non-empty.
fn path_db_build(cpse: &CPathSea, table: &mut Db, db_filename: impl AsRef<Path>) -> bool {
    let mut dir_count = 0usize;
    let mut file_count = 0usize;
    let mut ignore_dir_count = 0usize;

    // db_filename="path/ls-R", top_dir="path/"
    let db_filename = db_filename.as_ref();
    let parent = db_filename
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let Ok(mut top_dir) = crate::config::path_string(parent) else {
        return false;
    };
    if !top_dir.ends_with('/') {
        top_dir.push('/');
    }
    let Ok(text) = fs::read_to_string(db_filename)
        .inspect_err(|err| log::warn!("{}: {err}", db_filename.display()))
    else {
        return false;
    };
    let mut curr_dir = None;
    let estimate = text.len() / 22;
    table.path_db.entries.reserve(estimate);
    table.path_db.index.reserve(estimate);
    for line in text.trim_start_matches('\u{feff}').lines() {
        if line.ends_with(':') && is_absolute_p(line, true) {
            let dir = &line[..line.len() - 1];
            if ignore_dir_p(dir) {
                curr_dir = None;
                ignore_dir_count += 1;
                continue;
            }
            let mut path = if let Some(relative) = dir.strip_prefix("./") {
                format!("{top_dir}{relative}")
            } else {
                dir.to_owned()
            };
            if !path.ends_with('/') {
                path.push('/');
            }
            curr_dir = Some(Arc::new(path));
            dir_count += 1;
        } else if !matches!(line, "" | "." | "..") {
            if let Some(dir) = &curr_dir {
                table.path_db.add(Arc::clone(dir), line);
                file_count += 1;
            }
        }
    }

    let ok = if file_count == 0 {
        log::warn!(
            target: "cpathsea::db build",
            "No usable entries in ls-R '{}'. See the manual for how to generate ls-R",
            db_filename.display()
        );
        false
    } else {
        table.db_dirs.insert(top_dir);
        true
    };

    if cpse.debug.contains(DebugKinds::HASH) {
        log::debug!(
            target: "cpathsea::db build",
            "'{}': {} entries in {} directories ({} hidden)",
            db_filename.display(), file_count, dir_count, ignore_dir_count
        );
        log::trace!(
            target: "cpathsea::db build",
            // TODO: we need print all entries??
            "ls-R table: len={}", table.path_db.len()
        );
    }
    ok
}

/// Build an `aliases` database, return `true` if is succeed (may be empty).
fn alias_db_build(cpse: &CPathSea, table: &mut Db, alias_filename: impl AsRef<Path>) -> bool {
    let alias_filename = alias_filename.as_ref();
    let Ok(text) = fs::read_to_string(alias_filename)
        .inspect_err(|err| log::warn!("{}: {err}", alias_filename.display()))
    else {
        return false;
    };
    let lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line));
    let mut count = 0usize;
    for (lineno, line) in lines {
        // comments or empty
        if line.is_empty() || line.starts_with('%') || line.starts_with('#') {
            continue;
        }

        // each line should have two fields: real_name alias_name
        let mut iter = line
            .trim_ascii_start()
            .splitn(2, |c: char| c.is_ascii_whitespace());
        let real = iter.next().unwrap_or_default();
        let alias = iter.next().unwrap_or_default().trim_ascii();
        if real.is_empty() || alias.is_empty() {
            log::warn!(
                target: "cpathsea::db build",
                "'{}:{}' Invalid alias line: {:?}",
                alias_filename.display(), lineno, line
            );
        } else {
            table.alias_db.insert(alias.into(), real.into());
            count += 1;
        }
    }

    if cpse.debug.contains(DebugKinds::HASH) {
        log::debug!(
            target: "cpathsea::db build",
            "'{}': {} aliases)",
            alias_filename.display(), count
        );
        log::trace!(
            target: "cpathsea::db build",
            // TODO: we need print all entries??
            "alias table: len={}", table.alias_db.len()
        );
    }

    true
}

// used tex-make, we do not implement tex-make, nor do this.
// db_insert(cpse: &CPathSea, passed_fname) {}

pub(crate) fn init_db(cpse: &CPathSea) -> Db {
    let path = init_format(cpse, FileFormat::Db);
    let mut db = Db::new();
    let mut loaded: Vec<PathBuf> = Vec::new();
    for dir in PathElement::new(path, false)
        .flat_map(|elt| element_dirs(cpse, elt.trim_start_matches("!!")))
    {
        for name in DB_NAMES {
            let file = dir.join(name);
            if file.is_file()
                && !loaded
                    .iter()
                    .any(|old| is_same_file(old, &file).unwrap_or(false))
            {
                db.add_path_db(cpse, &file);
                loaded.push(file);
            }
        }
        let aliases = dir.join(ALIAS_NAME);
        if aliases.is_file() {
            db.add_alias_db(cpse, aliases);
        }
    }
    db
}

fn equal(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return cfg!(windows) && left.eq_ignore_ascii_case(right);
    }
    key(left, cfg!(windows)) == key(right, cfg!(windows))
}

fn is_match(file_dir: &str, path_elt: &str) -> bool {
    let mut files = PathComponents::new(file_dir);
    let mut pattern = PathComponents::new(path_elt);
    let mut wildcard = None;
    let mut retry = files.clone();
    loop {
        let expected = pattern.next();
        if expected == Some(PathComponent::Sub) {
            wildcard = Some(pattern.clone());
            retry = files.clone();
            continue;
        }
        let actual = files.next();
        match (actual, expected) {
            (None, None) => return true,
            (Some(PathComponent::Root), Some(PathComponent::Root)) => continue,
            (Some(PathComponent::Normal(left)), Some(PathComponent::Normal(right)))
                if equal(left, right) =>
            {
                continue
            }
            _ => {
                let Some(rest) = &wildcard else { return false };
                if retry.next().is_none() {
                    return false;
                }
                files = retry.clone();
                pattern = rest.clone();
            }
        }
    }
}

impl Db {
    pub(crate) fn covers(&self, elt: &str) -> bool {
        self.db_dirs.iter().any(|root| {
            let root = root.trim_end_matches('/');
            elt.get(..root.len())
                .is_some_and(|prefix| equal(prefix, root))
                && matches!(elt.as_bytes().get(root.len()), None | Some(b'/'))
        })
    }

    pub(crate) fn candidates<'a>(
        &'a self,
        elt: impl Into<std::borrow::Cow<'a, str>>,
        name: impl AsRef<str> + 'a,
    ) -> impl Iterator<Item = PathBuf> + 'a {
        let elt = elt.into();
        let (pattern, base) = match name.as_ref().rsplit_once('/') {
            Some((dir, base)) => {
                let separator = if elt.ends_with('/') { "" } else { "/" };
                (
                    std::borrow::Cow::Owned(format!("{elt}{separator}{dir}")),
                    base,
                )
            }
            None => (elt, name.as_ref()),
        };
        let offset = name.as_ref().len() - base.len();
        let direct = self.path_db.lookup(base);
        let aliases = self
            .alias_db
            .iter()
            .filter(move |(alias, _)| alias == &name.as_ref()[offset..])
            .flat_map(|(_, real)| self.path_db.lookup(real));
        direct.chain(aliases).filter_map(move |(dir, actual)| {
            if !is_match(dir, &pattern) {
                return None;
            }
            Some(Path::new(dir).join(actual))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_db() {
        let mut cpse = CPathSea::builder().standalone().build().unwrap();
        cpse.debug |= DebugKinds::HASH;

        let mut db = Db::new();
        assert!(path_db_build(&cpse, &mut db, "tests/fixtures/ls-R"));
        assert_eq!(db.path_db.len(), 21);
        assert!(alias_db_build(&cpse, &mut db, "tests/fixtures/aliases"));
        assert_eq!(db.alias_db.len(), 2);

        assert_eq!(
            db.alias_db.get_real_name("an-alias-name"),
            Some(&"a-real-name".to_string())
        );
        assert_eq!(
            db.alias_db.get_real_name("another-alias"),
            Some(&"another-name".to_string())
        );
    }

    #[test]
    fn test_match() {
        assert!(is_match("a/b/c", "a//"));
        assert!(is_match("a/b/c", "a//c/"));
        assert!(is_match("a/b/c", "a//b//c"));
        assert!(is_match("a/b/c", "//c/"));
        assert!(!is_match("a/b/c", "a/"));
        assert!(!is_match("a/b/c", "b/c/"));
        assert!(is_match("a/b/c", "//b/c/"));
        assert!(!is_match("a/b/c", "b/c/d"));
        assert!(!is_match("a/b/c", "a/b/c/d"));
    }

    #[test]
    fn test_search_db() {
        let cpse = CPathSea::builder().standalone().build().unwrap();
        let mut db = Db::new();
        assert!(db.add_path_db(&cpse, "tests/fixtures/ls-R"));
        assert!(db.covers("tests/fixtures//"));
        let candidate = db.candidates("tests/fixtures//", "aliases").next().unwrap();
        assert_eq!(candidate, Path::new("tests/fixtures/tests/aliases"));
        assert!(!candidate.is_file());
        assert!(!db.covers("elsewhere//"));
        assert!(!is_match("root/aa/bb/c", "root//a//c"));
        assert!(is_match("root/aa/bb/c", "root//aa//c"));
    }
}
