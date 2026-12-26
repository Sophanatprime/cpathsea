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
use hashbrown::HashTable;
use std::fs;
use std::hash::BuildHasher;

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
/// Ordered file and directory records from `ls-R`, including repeated names.
/// Reading a record does not check whether the file still exists. Obtain the
/// active index with [`CPathSea::path_db`].
pub struct DbPaths {
    directories: Vec<Box<str>>,
    entries: Vec<DbEntry>,
    shards: Vec<NameIndex>,
}

#[derive(Debug, PartialEq, Eq)]
struct DbEntry {
    filename: CompactString,
    directory: u32,
    is_directory: bool,
}

impl DbEntry {
    fn new(directory: u32, filename: &str) -> Self {
        Self {
            filename: filename.into(),
            directory,
            is_directory: false,
        }
    }
}

/// A borrowed record. Its accessors take constant time and do not access the
/// filesystem. Reading the basename or type skips the directory table lookup.
/// Equality compares the parent directory, basename and directory flag.
#[derive(Clone, Copy)]
pub struct EntryRef<'a> {
    paths: &'a DbPaths,
    entry: &'a DbEntry,
}

impl<'a> EntryRef<'a> {
    /// Parent directory as indexed, normally with a trailing `/`.
    #[inline]
    pub fn directory(self) -> &'a str {
        &self.paths.directories[self.entry.directory as usize]
    }

    /// Original basename of the file or directory, without its parent path.
    #[inline]
    pub fn basename(self) -> &'a str {
        &self.entry.filename
    }

    /// Whether the full path has a directory section in `ls-R`, without checking disk.
    #[inline]
    pub fn is_dir(self) -> bool {
        self.entry.is_directory
    }

    /// The basename for a file, or `None` for a directory.
    #[inline]
    pub fn file_basename(self) -> Option<&'a str> {
        (!self.is_dir()).then_some(self.basename())
    }
}

impl std::fmt::Debug for EntryRef<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EntryRef")
            .field("directory", &self.directory())
            .field("basename", &self.basename())
            .field("is_dir", &self.is_dir())
            .finish()
    }
}

impl PartialEq for EntryRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.is_dir() == other.is_dir()
            && self.basename() == other.basename()
            && self.directory() == other.directory()
    }
}

impl Eq for EntryRef<'_> {}

fn directory_id(index: usize) -> u32 {
    u32::try_from(index).expect("too many ls-R directory sections")
}

#[derive(Debug, Default)]
struct NameIndex {
    index: HashTable<usize>,
    duplicates: HashMap<usize, Vec<usize>>,
}

impl NameIndex {
    fn reserve(&mut self, additional: usize, entries: &[DbEntry]) {
        self.index
            .reserve(additional, |&id| name_hash(&entries[id].filename));
    }

    fn find(&self, entries: &[DbEntry], hash: u64, name: &str) -> Option<&usize> {
        self.index
            .find(hash, |&id| equal(&entries[id].filename, name))
    }

    fn insert(&mut self, entries: &[DbEntry], id: usize, hash: u64) {
        let name = &entries[id].filename;
        let first = *self
            .index
            .entry(
                hash,
                |&other| equal(&entries[other].filename, name),
                |&other| name_hash(&entries[other].filename),
            )
            .or_insert(id)
            .get();
        if first != id {
            self.duplicates.entry(first).or_default().push(id);
        }
    }
}

impl Default for DbPaths {
    fn default() -> Self {
        Self {
            directories: Vec::new(),
            entries: Vec::new(),
            shards: vec![NameIndex::default()],
        }
    }
}

fn name_hash(name: &str) -> u64 {
    foldhash::fast::FixedState::default().hash_one(key(name, cfg!(windows)).as_ref())
}

fn shard_for(hash: u64, count: usize) -> usize {
    debug_assert!(count.is_power_of_two());
    (hash >> 32) as usize & (count - 1)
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
    /// Append a file record without consulting the filesystem.
    pub fn insert(&mut self, dir: impl AsRef<str>, filename: impl AsRef<str>) {
        let dir = dir.as_ref();
        if self.directories.last().map(Box::as_ref) != Some(dir) {
            self.directories.push(dir.into());
        }
        let directory = directory_id(self.directories.len() - 1);
        add_record(
            &mut self.entries,
            &mut self.shards,
            directory,
            filename.as_ref(),
        );
    }
    fn record<'a>(&'a self, entry: &'a DbEntry) -> EntryRef<'a> {
        EntryRef { paths: self, entry }
    }
    fn lookup(&self, name: &str) -> impl Iterator<Item = EntryRef<'_>> {
        let hash = name_hash(name);
        let shard = &self.shards[shard_for(hash, self.shards.len())];
        shard
            .find(&self.entries, hash, name)
            .into_iter()
            .flat_map(move |first| {
                std::iter::once(first).chain(shard.duplicates.get(first).into_iter().flatten())
            })
            .map(|&id| self.record(&self.entries[id]))
    }
    /// Borrow all records in database order, including directories and duplicates.
    /// [`CPathSea::path_db`] may load `ls-R` on first access. Iteration does no I/O.
    /// To list only file basenames, use [`EntryRef::file_basename`]:
    ///
    /// ```
    /// use cpathsea::db::{DbPaths, EntryRef};
    /// let mut db = DbPaths::new();
    /// db.insert("latex/base/", "article.cls");
    /// db.insert("latex-dev/base/", "article.cls");
    /// let names = db.iter().filter_map(EntryRef::file_basename);
    /// assert!(names.eq(["article.cls", "article.cls"]));
    /// ```
    #[inline]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = EntryRef<'_>> + DoubleEndedIterator {
        self.entries.iter().map(|entry| self.record(entry))
    }

    #[cfg(feature = "parallel")]
    /// Indexed parallel counterpart of [`Self::iter`], independent of the search switch.
    /// Collecting into a `Vec` preserves database order. Use `enumerate` before
    /// `filter_map` if you need the original index of each file.
    #[inline]
    pub fn par_iter(&self) -> impl IndexedParallelIterator<Item = EntryRef<'_>> {
        self.entries.par_iter().map(|entry| self.record(entry))
    }
}

fn add_record(
    entries: &mut Vec<DbEntry>,
    shards: &mut [NameIndex],
    directory: u32,
    filename: &str,
) {
    let hash = name_hash(filename);
    let shard = shard_for(hash, shards.len());
    let id = entries.len();
    entries.push(DbEntry::new(directory, filename));
    shards[shard].insert(entries, id, hash);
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
        db.path_db.mark_directories();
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
        let before = self.path_db.directories.len();
        let added = path_db_build(cpse, self, path);
        if self.path_db.directories.len() != before {
            self.path_db.mark_directories();
        }
        added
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
    directories: &mut Vec<Box<str>>,
    mut emit: impl FnMut(u32, &str),
) -> (usize, usize) {
    let mut dir_count = 0usize;
    let mut ignore_dir_count = 0usize;
    let mut curr_dir = None;
    for line in text.lines() {
        if line.ends_with(':') && is_absolute_p(line, true) {
            let dir = &line[..line.len() - 1];
            let (prefix, suffix) = dir
                .strip_prefix("./")
                .map_or(("", dir), |relative| (top_dir, relative));
            let trailing_slash = !dir.ends_with('/');
            let mut path =
                String::with_capacity(prefix.len() + suffix.len() + usize::from(trailing_slash));
            path.push_str(prefix);
            path.push_str(suffix);
            if trailing_slash {
                path.push('/');
            }
            let id = directory_id(directories.len());
            directories.push(path.into_boxed_str());
            if ignore_dir_p(dir) {
                curr_dir = None;
                ignore_dir_count += 1;
                continue;
            }
            curr_dir = Some(id);
            dir_count += 1;
        } else if !matches!(line, "" | "." | "..") {
            if let Some(dir) = curr_dir {
                emit(dir, line);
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
    fn mark_directories(&mut self) {
        let mut children: HashMap<&str, HashSet<&str>> = HashMap::default();
        for path in &self.directories {
            let path = path.strip_suffix('/').unwrap_or(path);
            if let Some(separator) = path.rfind('/') {
                let (parent, name) = path.split_at(separator + 1);
                children.entry(parent).or_default().insert(name);
            }
        }
        for group in self
            .entries
            .chunk_by_mut(|left, right| left.directory == right.directory)
        {
            let parent = &self.directories[group[0].directory as usize];
            if let Some(names) = children.get(parent.as_ref()) {
                for entry in group {
                    entry.is_directory = names.contains(entry.filename.as_str());
                }
            }
        }
    }

    fn load_records(&mut self, text: &str, top_dir: &str, _parallel: bool) -> (usize, usize) {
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
            shard.reserve(per_shard, &self.entries);
        }
        parse_records(text, top_dir, &mut self.directories, |dir, name| {
            add_record(&mut self.entries, &mut self.shards, dir, name)
        })
    }

    #[cfg(feature = "parallel")]
    fn load_parallel(&mut self, blocks: Vec<&str>, top_dir: &str) -> (usize, usize) {
        const SHARDS: usize = 16;
        if self.shards.len() == 1 {
            let old = self.shards.pop().unwrap();
            self.shards.resize_with(SHARDS, NameIndex::default);
            for first in old.index {
                let hash = name_hash(&self.entries[first].filename);
                self.shards[shard_for(hash, SHARDS)].insert(&self.entries, first, hash);
            }
            for (first, rest) in old.duplicates {
                let hash = name_hash(&self.entries[first].filename);
                self.shards[shard_for(hash, SHARDS)]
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
                let mut directories = Vec::new();
                let stats = parse_records(block, top_dir, &mut directories, |dir, filename| {
                    let hash = name_hash(filename);
                    buckets[shard_for(hash, SHARDS)].push((rows.len(), hash));
                    rows.push(DbEntry::new(dir, filename));
                });
                (rows, buckets, stats, directories)
            })
            .collect();
        let mut counts = (0, 0);
        let mut parts = Vec::with_capacity(chunks.len());
        for (mut rows, buckets, (dirs, ignored), mut directories) in chunks {
            counts.0 += dirs;
            counts.1 += ignored;
            parts.push((self.entries.len(), buckets));
            if !self.directories.is_empty() {
                let base = directory_id(self.directories.len());
                for entry in &mut rows {
                    entry.directory = entry
                        .directory
                        .checked_add(base)
                        .expect("too many ls-R directory sections");
                }
            }
            self.directories.append(&mut directories);
            self.entries.append(&mut rows);
        }
        self.shards
            .par_iter_mut()
            .enumerate()
            .for_each(|(index, shard)| {
                let size: usize = parts.iter().map(|(_, buckets)| buckets[index].len()).sum();
                shard.reserve(size, &self.entries);
                for (base, buckets) in &parts {
                    for &(offset, hash) in &buckets[index] {
                        shard.insert(&self.entries, base + offset, hash);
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
    let (dir_count, ignore_dir_count) = table.path_db.load_records(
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
                path_db_build(cpse, &mut db, &file);
                loaded.push(file);
            }
        }
        let aliases = dir.join(ALIAS_NAME);
        if aliases.is_file() {
            db.add_alias_db(cpse, aliases);
        }
    }
    db.path_db.mark_directories();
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
        direct.chain(aliases).filter_map(move |entry| {
            let dir = entry.directory();
            if !is_match(dir, &pattern) {
                return None;
            }
            Some(Path::new(dir).join(entry.basename()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_growth_preserves_folded_keys_and_original_spelling() {
        let mut paths = DbPaths::new();
        paths.insert("first/", "İ-Σ.ΤΕΧ");
        paths.insert("second/", "i\u{307}-σ.τεχ");
        paths.insert("third/", "K.cls");
        for number in 0..2048 {
            paths.insert("other/", format!("file-{number}.tex"));
        }
        paths.insert("last/", "İ-Σ.ΤΕΧ");
        paths.shards[0].reserve(8192, &paths.entries);
        for query in [
            "İ-Σ.ΤΕΧ",
            "i\u{307}-σ.τεχ",
            "K.cls",
            "k.cls",
            "file-42.tex",
            "absent",
        ] {
            let expected = paths
                .iter()
                .filter(|entry| key(entry.basename(), cfg!(windows)) == key(query, cfg!(windows)));
            assert!(paths.lookup(query).eq(expected), "{query}");
        }
    }

    #[test]
    fn index_compares_names_even_when_hashes_match() {
        let entries = [
            DbEntry::new(0, "foo"),
            DbEntry::new(0, "bar"),
            DbEntry::new(1, "foo"),
        ];
        let mut index = NameIndex::default();
        index.reserve(entries.len(), &entries);
        for id in 0..entries.len() {
            index.insert(&entries, id, 17);
        }
        assert_eq!(index.find(&entries, 17, "foo"), Some(&0));
        assert_eq!(index.find(&entries, 17, "bar"), Some(&1));
        assert_eq!(index.find(&entries, 17, "absent"), None);
        assert_eq!(index.duplicates[&0], [2]);
    }

    #[test]
    fn compact_records_share_a_directory_and_keep_long_names() {
        if cfg!(target_pointer_width = "64") {
            assert_eq!(std::mem::size_of::<DbEntry>(), 32);
        }
        let mut paths = DbPaths::new();
        let long = "超过内联容量的文件名-article.cls";
        paths.insert("root/", "article.cls");
        paths.insert("root/", long);
        assert_eq!(paths.directories.len(), 1);
        assert!(!paths.entries[0].filename.is_heap_allocated());
        let entry = paths.lookup(long).next().unwrap();
        assert_eq!(entry.directory(), "root/");
        assert_eq!(entry.file_basename(), Some(long));
    }

    #[test]
    fn directory_headers_can_be_empty_or_in_a_different_index() {
        let mut paths = DbPaths::new();
        paths.load_records("./:\nempty\nsub\nplain\n./empty:\n", "root/", false);
        paths.mark_directories();
        assert!(paths
            .iter()
            .filter_map(EntryRef::file_basename)
            .eq(["sub", "plain"]));
        paths.load_records("./:\nempty\n", "root/sub/", false);
        paths.mark_directories();
        assert!(paths
            .iter()
            .filter_map(EntryRef::file_basename)
            .eq(["plain", "empty"]));
        assert!(paths.lookup("sub").next().unwrap().is_dir());
    }

    #[test]
    fn entries_borrow_database_basenames_in_order() {
        let mut paths = DbPaths::new();
        paths.insert("missing/first", "article.cls");
        paths.insert("missing/second", "unicode-字体.sty");
        paths.insert("missing/third", "article.cls");

        let expected = ["article.cls", "unicode-字体.sty", "article.cls"];
        assert_eq!(paths.iter().len(), expected.len());
        assert_eq!(
            paths.iter().next_back().unwrap().directory(),
            "missing/third"
        );
        assert!(paths
            .iter()
            .filter_map(EntryRef::file_basename)
            .eq(expected));
        #[cfg(feature = "parallel")]
        assert_eq!(
            paths
                .par_iter()
                .filter_map(EntryRef::file_basename)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn entries_distinguish_same_named_files_and_directories_without_disk_access() {
        let mut paths = DbPaths::new();
        let (directories, ignored) = paths.load_records(
            "./:\nsubdir\nfile.tex\n.hidden\n./subdir:\nchild.tex\n./other:\nsubdir\n./.hidden:\nsecret.tex\n",
            "root/",
            false,
        );

        paths.mark_directories();
        assert_eq!((directories, ignored), (3, 1));
        assert_eq!(paths.len(), 5);
        let expected = ["file.tex", "child.tex", "subdir"];
        assert!(paths
            .iter()
            .filter_map(EntryRef::file_basename)
            .eq(expected));
        assert!(paths
            .iter()
            .map(|entry| (entry.directory(), entry.basename(), entry.is_dir()))
            .eq([
                ("root/", "subdir", true),
                ("root/", "file.tex", false),
                ("root/", ".hidden", true),
                ("root/subdir/", "child.tex", false),
                ("root/other/", "subdir", false),
            ]));
        #[cfg(feature = "parallel")]
        assert!(paths.iter().eq(paths.par_iter().collect::<Vec<_>>()));
        assert_eq!(paths.lookup("subdir").count(), 2);
    }

    #[cfg(feature = "parallel")]
    fn assert_same_paths(serial: &DbPaths, parallel: &DbPaths) {
        assert_eq!(serial.len(), parallel.len());
        for (id, (expected, actual)) in serial.iter().zip(parallel.iter()).enumerate() {
            assert_eq!(actual, expected, "record {id}");
        }
        assert_eq!(serial.directories, parallel.directories);
        assert_eq!(serial.entries, parallel.entries);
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
        for first in &reference.index {
            let name = &serial.entries[*first].filename;
            let hash = name_hash(name);
            let shard = &parallel.shards[shard_for(hash, parallel.shards.len())];
            assert_eq!(
                shard.find(&parallel.entries, hash, name),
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
            let names = pool.install(|| {
                parallel
                    .db()
                    .par_iter()
                    .filter_map(EntryRef::file_basename)
                    .collect::<Vec<_>>()
            });
            assert!(
                serial
                    .db()
                    .iter()
                    .filter_map(EntryRef::file_basename)
                    .eq(names),
                "{threads} threads"
            );
            assert_eq!(serial.alias_db().0, parallel.alias_db().0);
            assert_eq!(serial.db_dir_list().0, parallel.db_dir_list().0);
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn parallel_blocks_preserve_records_and_duplicate_order() {
        let mut large =
            String::from("./:\r\nfirst\r\n.hidden\r\n目录\r\nlast\r\n./first:\r\nMixed.TEX\r\n");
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
            let expected = serial.load_records(text, root, false);
            let actual = pool.install(|| parallel.load_records(text, root, true));
            serial.mark_directories();
            parallel.mark_directories();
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
        assert_eq!(parallel.iter().filter(|entry| entry.is_dir()).count(), 8);
        assert_eq!(parallel.lookup("Mixed.TEX").count(), 10);
        assert!(parallel
            .iter()
            .all(|entry| !entry.directory().contains(".hidden")));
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
