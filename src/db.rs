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

use compact_str::CompactString;
use foldhash::{HashMap, HashSet};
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

#[derive(Debug)]
/// Ordered `(directory, filename)` records from `ls-R`, including repeated names.
/// Reading a record does not check whether the file still exists. Obtain the
/// active index with [`CPathSea::path_db`].
pub struct DbPaths {
    entries: Vec<(Arc<String>, String)>,
    child_directories: HashMap<Arc<String>, HashSet<String>>,
    shards: Vec<NameIndex>,
}

#[derive(Debug, Default)]
struct NameIndex {
    index: HashMap<CompactString, usize>,
    duplicates: HashMap<usize, Vec<usize>>,
}

impl NameIndex {
    fn insert(&mut self, id: usize, name: CompactString) {
        let first = *self.index.entry(name).or_insert(id);
        if first != id {
            self.duplicates.entry(first).or_default().push(id);
        }
    }
}

impl Default for DbPaths {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            child_directories: HashMap::default(),
            shards: vec![NameIndex::default()],
        }
    }
}

fn shard_for(name: &str, count: usize) -> usize {
    use std::hash::BuildHasher;
    if count == 1 {
        return 0;
    }
    foldhash::fast::FixedState::default().hash_one(name) as usize % count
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
        add_record(&mut self.entries, &mut self.shards, dir, filename);
    }
    fn lookup(&self, name: &str) -> impl Iterator<Item = (&str, &str)> {
        let name = key(name, cfg!(windows));
        let shard = &self.shards[shard_for(&name, self.shards.len())];
        shard
            .index
            .get(name.as_ref())
            .into_iter()
            .flat_map(move |first| {
                std::iter::once(first).chain(shard.duplicates.get(first).into_iter().flatten())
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

    /// Borrow indexed file basenames in database order, without checking the filesystem.
    /// Directory entries identified by a corresponding `ls-R` directory section are
    /// excluded. Each file record yields one name, including duplicates. For example,
    /// if both `latex/base/article.cls` and `latex-dev/base/article.cls` are indexed,
    /// the iterator yields `article.cls` twice.
    ///
    /// [`CPathSea::path_db`] may load `ls-R` on first access. Iterating over the
    /// loaded index performs no disk I/O.
    pub fn file_names(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter_map(|entry| self.file_name(entry))
    }

    fn file_name<'a>(&self, (dir, filename): &'a (Arc<String>, String)) -> Option<&'a str> {
        (!self
            .child_directories
            .get(dir)
            .is_some_and(|children| children.contains(filename)))
        .then_some(filename.as_str())
    }

    #[cfg(feature = "parallel")]
    /// Indexed parallel counterpart of [`Self::iter`], independent of the search switch.
    pub fn par_iter(&self) -> impl IndexedParallelIterator<Item = (&String, &String)> {
        self.entries
            .par_iter()
            .map(|(dir, file)| (dir.as_ref(), file))
    }

    #[cfg(feature = "parallel")]
    /// Parallel counterpart of [`Self::file_names`], independent of the search switch.
    /// Collecting into a `Vec` preserves database order, including duplicates.
    pub fn par_file_names(&self) -> impl ParallelIterator<Item = &str> {
        self.entries
            .par_iter()
            .filter_map(|entry| self.file_name(entry))
    }
}

fn add_record(
    entries: &mut Vec<(Arc<String>, String)>,
    shards: &mut [NameIndex],
    dir: Arc<String>,
    filename: &str,
) {
    let name = key(filename, cfg!(windows));
    let shard = shard_for(&name, shards.len());
    shards[shard].insert(entries.len(), name.as_ref().into());
    entries.push((dir, filename.to_owned()));
}

fn add_directory_entry(directories: &mut HashMap<Arc<String>, HashSet<String>>, path: &str) {
    let path = path.strip_suffix('/').unwrap_or(path);
    let Some(separator) = path.rfind('/') else {
        return;
    };
    let parent = Arc::new(path[..=separator].to_owned());
    let name = &path[separator + 1..];
    if !name.is_empty() {
        directories
            .entry(parent)
            .or_default()
            .insert(name.to_owned());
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

fn parse_records(
    text: &str,
    top_dir: &str,
    mut emit_directory: impl FnMut(&str),
    mut emit: impl FnMut(Arc<String>, &str),
) -> (usize, usize) {
    let mut dir_count = 0usize;
    let mut ignore_dir_count = 0usize;
    let mut curr_dir = None;
    for line in text.lines() {
        if line.ends_with(':') && is_absolute_p(line, true) {
            let dir = &line[..line.len() - 1];
            let mut path = if let Some(relative) = dir.strip_prefix("./") {
                format!("{top_dir}{relative}")
            } else {
                dir.to_owned()
            };
            if !path.ends_with('/') {
                path.push('/');
            }
            emit_directory(&path);
            if ignore_dir_p(dir) {
                curr_dir = None;
                ignore_dir_count += 1;
                continue;
            }
            curr_dir = Some(Arc::new(path));
            dir_count += 1;
        } else if !matches!(line, "" | "." | "..") {
            if let Some(dir) = &curr_dir {
                emit(Arc::clone(dir), line);
            }
        }
    }

    (dir_count, ignore_dir_count)
}

#[cfg(feature = "parallel")]
const BLOCK: usize = 128 * 1024;

#[cfg(feature = "parallel")]
fn directory_blocks(mut text: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    while text.len() > BLOCK {
        let Some(next) = text.as_bytes()[BLOCK..]
            .iter()
            .position(|&byte| byte == b'\n')
        else {
            break;
        };
        let mut offset = BLOCK + next + 1;
        for line in text[offset..].split_inclusive('\n') {
            let header = line
                .strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line);
            if header.ends_with(':') && is_absolute_p(header, true) {
                break;
            }
            offset += line.len();
        }
        if offset == text.len() {
            break;
        }
        blocks.push(&text[..offset]);
        text = &text[offset..];
    }
    blocks.push(text);
    blocks
}

impl DbPaths {
    fn load(&mut self, text: &str, top_dir: &str, _parallel: bool) -> (usize, usize) {
        let estimate = text.len() / 22;
        self.entries.reserve(estimate);
        #[cfg(feature = "parallel")]
        if _parallel && text.len() > BLOCK {
            let blocks = directory_blocks(text);
            if blocks.len() > 1 && rayon::current_num_threads() > 1 {
                return self.load_parallel(blocks, top_dir);
            }
        }
        let per_shard = estimate / self.shards.len();
        for shard in &mut self.shards {
            shard.index.reserve(per_shard);
        }
        let (entries, shards, child_directories) = (
            &mut self.entries,
            &mut self.shards,
            &mut self.child_directories,
        );
        parse_records(
            text,
            top_dir,
            |path| add_directory_entry(child_directories, path),
            |dir, name| add_record(entries, shards, dir, name),
        )
    }

    #[cfg(feature = "parallel")]
    fn load_parallel(&mut self, blocks: Vec<&str>, top_dir: &str) -> (usize, usize) {
        const SHARDS: usize = 16;
        if self.shards.len() == 1 {
            let old = self.shards.pop().unwrap();
            self.shards.resize_with(SHARDS, NameIndex::default);
            for (name, first) in old.index {
                self.shards[shard_for(&name, SHARDS)]
                    .index
                    .insert(name, first);
            }
            for (first, rest) in old.duplicates {
                let name = key(&self.entries[first].1, cfg!(windows));
                self.shards[shard_for(&name, SHARDS)]
                    .duplicates
                    .insert(first, rest);
            }
        }
        let chunks: Vec<_> = blocks
            .into_par_iter()
            .map(|block| {
                let estimate = block
                    .as_bytes()
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count()
                    + 1;
                let mut rows = Vec::with_capacity(estimate);
                let mut buckets: [Vec<_>; SHARDS] =
                    std::array::from_fn(|_| Vec::with_capacity(estimate / SHARDS));
                let mut directories = HashMap::default();
                let stats = parse_records(
                    block,
                    top_dir,
                    |path| add_directory_entry(&mut directories, path),
                    |dir, filename| {
                        let name = key(filename, cfg!(windows));
                        buckets[shard_for(&name, SHARDS)].push(rows.len());
                        rows.push((dir, filename.to_owned()));
                    },
                );
                (rows, buckets, stats, directories)
            })
            .collect();
        let mut counts = (0, 0);
        let mut parts = Vec::with_capacity(chunks.len());
        for (mut rows, buckets, (dirs, ignored), directories) in chunks {
            counts.0 += dirs;
            counts.1 += ignored;
            parts.push((self.entries.len(), buckets));
            self.entries.append(&mut rows);
            for (parent, children) in directories {
                self.child_directories
                    .entry(parent)
                    .or_default()
                    .extend(children);
            }
        }
        self.shards
            .par_iter_mut()
            .enumerate()
            .for_each(|(index, shard)| {
                let size: usize = parts.iter().map(|(_, buckets)| buckets[index].len()).sum();
                shard.index.reserve(size);
                for (base, buckets) in &parts {
                    for offset in &buckets[index] {
                        let id = base + offset;
                        let name = key(&self.entries[id].1, cfg!(windows));
                        shard.insert(id, name.as_ref().into());
                    }
                }
            });
        counts
    }
}

fn path_db_build(cpse: &CPathSea, table: &mut Db, db_filename: impl AsRef<Path>) -> bool {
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
    let before = table.path_db.len();
    let (dir_count, ignore_dir_count) = table.path_db.load(
        text.trim_start_matches('\u{feff}'),
        &top_dir,
        cpse.parallel_enabled(),
    );
    let file_count = table.path_db.len() - before;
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
    fn file_name_iterators_borrow_database_basenames_in_order() {
        let mut paths = DbPaths::new();
        paths.insert("missing/first", "article.cls");
        paths.insert("missing/second", "unicode-字体.sty");
        paths.insert("missing/third", "article.cls");

        let expected = ["article.cls", "unicode-字体.sty", "article.cls"];
        assert!(paths.file_names().eq(expected));
        #[cfg(feature = "parallel")]
        assert_eq!(paths.par_file_names().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn file_name_iterators_skip_directory_records_without_disk_access() {
        let mut paths = DbPaths::new();
        let (directories, ignored) = paths.load(
            "./:\nsubdir\nfile.tex\n.hidden\n./subdir:\nchild.tex\n./other:\nsubdir\n./.hidden:\nsecret.tex\n",
            "root/",
            false,
        );

        assert_eq!((directories, ignored), (3, 1));
        assert_eq!(paths.len(), 5);
        let expected = ["file.tex", "child.tex", "subdir"];
        assert!(paths.file_names().eq(expected));
        #[cfg(feature = "parallel")]
        assert_eq!(paths.par_file_names().collect::<Vec<_>>(), expected);
        assert_eq!(paths.lookup("subdir").count(), 2);
    }

    #[cfg(feature = "parallel")]
    fn assert_same_paths(serial: &DbPaths, parallel: &DbPaths) {
        assert_eq!(serial.len(), parallel.len());
        for (id, (expected, actual)) in serial.iter().zip(parallel.iter()).enumerate() {
            assert_eq!(actual, expected, "record {id}");
        }
        assert_eq!(serial.child_directories, parallel.child_directories);
        assert!(serial.file_names().eq(parallel.file_names()));
        let [reference] = serial.shards.as_slice() else {
            panic!("expected serial index")
        };
        assert_eq!(
            parallel
                .shards
                .iter()
                .map(|shard| shard.index.len())
                .sum::<usize>(),
            reference.index.len()
        );
        assert_eq!(
            parallel
                .shards
                .iter()
                .map(|shard| shard.duplicates.len())
                .sum::<usize>(),
            reference.duplicates.len()
        );
        for (name, first) in &reference.index {
            let shard = &parallel.shards[shard_for(name, parallel.shards.len())];
            assert_eq!(
                shard.index.get(name),
                Some(first),
                "first occurrence of {name}"
            );
            assert_eq!(
                shard.duplicates.get(first),
                reference.duplicates.get(first),
                "duplicates of {name}"
            );
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn full_index_matches_serial_database() {
        let large = Path::new("tests/ls-R-large");
        if !large.try_exists().unwrap() {
            return;
        }
        let load = |parallel| {
            let tex = CPathSea::builder()
                .standalone()
                .parallel(parallel)
                .build()
                .unwrap();
            let mut db = Db::new();
            assert!(db.add_path_db(&tex, "tests/fixtures/ls-R"));
            assert!(db.add_path_db(&tex, large));
            assert!(db.add_alias_db(&tex, "tests/fixtures/aliases"));
            db
        };
        let serial = load(false);
        assert!(serial.db().len() > 240_000);
        for threads in [1, 2, 4] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let parallel = pool.install(|| load(true));
            assert_eq!(parallel.db().shards.len() > 1, threads > 1);
            assert_same_paths(serial.db(), parallel.db());
            let names = pool.install(|| parallel.db().par_file_names().collect::<Vec<_>>());
            assert!(serial.db().file_names().eq(names), "{threads} threads");
            assert_eq!(serial.alias_db().0, parallel.alias_db().0);
            assert_eq!(serial.db_dir_list().0, parallel.db_dir_list().0);
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn parallel_blocks_preserve_records_and_duplicate_order() {
        let mut large = String::from("./first:\r\nMixed.TEX\r\n");
        for name in ["./.hidden", "./目录", "./last"] {
            large.push_str(&"名字.tex\r\n".repeat(BLOCK / 8));
            large.push_str(&format!("{name}:\r\nMixed.TEX\r\n"));
        }
        large.push_str("no-final-newline.tex");
        let small = "./small:\nMixed.TEX\nMixed.TEX\n";
        let mut serial = DbPaths::new();
        let mut parallel = DbPaths::new();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        for (text, root) in [
            (small, "before/"),
            (large.as_str(), "one/"),
            (large.as_str(), "two/"),
            (small, "after/"),
        ] {
            let expected = serial.load(text, root, false);
            let actual = pool.install(|| parallel.load(text, root, true));
            assert_eq!(actual, expected);
            assert_same_paths(&serial, &parallel);
            for name in [
                "Mixed.TEX",
                "mixed.tex",
                "名字.tex",
                "no-final-newline.tex",
                "absent",
            ] {
                assert!(
                    serial.lookup(name).eq(parallel.lookup(name)),
                    "{root}: {name}"
                );
            }
        }
        assert!(parallel.shards.len() > 1);
        assert_eq!(parallel.lookup("Mixed.TEX").count(), 10);
        assert!(parallel.iter().all(|(dir, _)| !dir.contains(".hidden")));
    }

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
