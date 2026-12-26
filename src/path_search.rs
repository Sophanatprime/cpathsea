/* path_search.rs: path search.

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

use crate::expand::expand_braces;
use crate::filename::{equal, key};
use std::path::{Path, PathBuf};

use either::Either;
use std::borrow::Cow;

use crate::is_dir_sep;
use crate::is_env_sep as is_cpse_sep;
use crate::types::*;
use crate::CPathSea;

/// Whether the name bypasses search directories: it has a filesystem root,
/// or `relative_ok` is true and it starts with `./` or `../` (also `\` on Windows).
/// Unlike [`Path::is_absolute`], a drive-less rooted Windows path qualifies.
pub fn is_absolute_p(path: &str, relative_ok: bool) -> bool {
    let bytes = path.as_bytes();
    let explicit_relative = relative_ok
        && ((bytes.len() >= 2 && bytes[0] == b'.' && is_dir_sep(bytes[1]))
            || (bytes.len() >= 3 && bytes.starts_with(b"..") && is_dir_sep(bytes[2])));
    Path::new(path).has_root() || explicit_relative
}

#[derive(Clone)]
pub(crate) struct PathComponents<'p> {
    path: &'p str,
    index: usize,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PathComponent<'p> {
    Root,
    Sub,
    Normal(&'p str),
}

impl<'p> PathComponents<'p> {
    pub fn new(path: &str) -> PathComponents<'_> {
        PathComponents { path, index: 0 }
    }
}

impl<'p> Iterator for PathComponents<'p> {
    type Item = PathComponent<'p>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.path.len() {
            return None;
        }
        match self.path[self.index..].find(DIR_SEP) {
            Some(idx) => {
                if idx == 0 {
                    self.index += idx + 1;
                    while let Some(b) = self.path.as_bytes().get(self.index) {
                        if *b == DIR_SEP as u8 {
                            self.index += 1;
                        } else {
                            break;
                        }
                    }
                    if self.index == 1 {
                        Some(PathComponent::Root)
                    } else {
                        Some(PathComponent::Sub)
                    }
                } else {
                    let old = self.index;
                    self.index += idx;
                    let res = &self.path[old..self.index];
                    self.index += 1;
                    Some(PathComponent::Normal(res))
                }
            }
            None => {
                let res = &self.path[self.index..];
                self.index = self.path.len() + 1;
                Some(PathComponent::Normal(res))
            }
        }
    }
}

pub(crate) fn is_match(file_dir: &str, path_elt: &str) -> bool {
    matches_components::<false>(PathComponents::new(file_dir), PathComponents::new(path_elt))
}

fn matches_components<'target, 'pattern, const INCLUDE_CHILD: bool>(
    mut target: impl Iterator<Item = PathComponent<'target>> + Clone,
    mut pattern: impl Iterator<Item = PathComponent<'pattern>> + Clone,
) -> bool {
    let mut wildcard = None;
    let mut retry = target.clone();
    loop {
        let expected = pattern.next();
        if expected == Some(PathComponent::Sub) {
            wildcard = Some(pattern.clone());
            retry = target.clone();
            continue;
        }
        match (target.next(), expected) {
            (None, None) => return true,
            (Some(PathComponent::Normal(_)), None)
                if INCLUDE_CHILD && target.clone().next().is_none() =>
            {
                return true;
            }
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
                target = retry.clone();
                pattern = rest.clone();
            }
        }
    }
}

fn slashify(path: &str) -> Cow<'_, str> {
    if cfg!(windows) && path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

fn split_match_root(path: &str) -> (&str, bool, &str) {
    #[cfg(windows)]
    let prefix_len = match Path::new(path).components().next() {
        Some(std::path::Component::Prefix(prefix)) => prefix.as_os_str().len(),
        _ => 0,
    };
    #[cfg(not(windows))]
    let prefix_len = 0;
    let (prefix, rest) = path.split_at(prefix_len);
    (
        prefix,
        Path::new(path).has_root(),
        rest.trim_start_matches('/'),
    )
}

/// Test whether a literal path matches a TeX path list, without filesystem I/O.
///
/// An element can match `target` itself or its direct parent. Nested braces and
/// `//` (zero or more components after a path component) are supported. Empty
/// elements and `!!` flags are ignored. Use `;` between elements (`:` also works
/// outside Windows). Variables and `~` are not expanded.
///
/// This is a lexical test: `.` components are ignored, but `..` and symbolic
/// links are not resolved. Relative paths are not made absolute. Windows accepts
/// both separators and compares without regard to case. This is not a test of
/// filesystem containment or existence.
///
/// ```
/// use cpathsea::path_list_matches;
/// assert!(path_list_matches("/a/b/c", "/a/b"));
/// assert!(path_list_matches("/a/b/c", "/a/{x,b/c}"));
/// assert!(path_list_matches("/a/b/c/d", "/a//c"));
/// assert!(!path_list_matches("/a/b/c/d", "/a/b"));
/// ```
pub fn path_list_matches(target: &str, patterns: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    let target = slashify(target);
    let (target_prefix, target_rooted, target_body) = split_match_root(&target);
    let target_components = PathComponents::new(target_body)
        .filter(|part| !matches!(part, PathComponent::Sub | PathComponent::Normal(".")));
    let matches = |element: &str| {
        let element = element.strip_prefix("!!").unwrap_or(element);
        if element.is_empty() {
            return false;
        }
        let element = slashify(element);
        let (prefix, rooted, body) = split_match_root(&element);
        target_rooted == rooted
            && equal(target_prefix, prefix)
            && matches_components::<true>(
                target_components.clone(),
                PathComponents::new(body).filter(|part| *part != PathComponent::Normal(".")),
            )
    };
    PathElement::new(patterns, false).any(|element| {
        if element
            .bytes()
            .any(|byte| byte == b'{' || crate::is_brace_sep(byte))
        {
            expand_braces(element).iter().any(|item| matches(item))
        } else {
            matches(element)
        }
    })
}

/// Borrow elements of a TeX search list without expanding them. Separators
/// inside braces are retained. Use [`CPathSea::element_dirs`] for directories
/// matched by **one** expanded element.
#[derive(Clone)]
pub struct PathElement<'p> {
    path: &'p str,
    index: usize,
    /// Preserve empty elements, including a trailing one, in nonempty input.
    pub allow_empty: bool,
}

impl PathElement<'_> {
    /// Split on `;` (also `:` outside Windows), respecting nested braces.
    /// The empty string always yields zero elements.
    ///
    /// ```
    /// let parts = cpathsea::PathElement::new("a;{b;c};;", true);
    /// assert!(parts.eq(["a", "{b;c}", "", ""]));
    /// ```
    pub fn new(path: &str, allow_empty: bool) -> PathElement<'_> {
        PathElement {
            path,
            index: 0,
            allow_empty,
        }
    }
}

impl<'p> Iterator for PathElement<'p> {
    type Item = &'p str;
    fn next(&mut self) -> Option<Self::Item> {
        if self.path.is_empty() {
            return None;
        }

        let mut start_pos = self.index;
        if start_pos >= self.path.len() {
            // if start == len && allow_empty, do nothing, else return None
            if start_pos > self.path.len() || !self.allow_empty {
                return None;
            }
        }

        let path_bytes = self.path.as_bytes();
        let mut brace_level = 0;
        // TODO: allow " or \ to escape characters?,
        // that is not allowed in kpathsea, though.
        loop {
            while self.index < path_bytes.len()
                && !(brace_level <= 0 && is_cpse_sep(path_bytes[self.index]))
            {
                let byte = path_bytes[self.index];
                if byte == b'{' {
                    brace_level += 1;
                } else if byte == b'}' {
                    brace_level -= 1;
                }
                self.index += 1;
            }

            if !self.allow_empty && start_pos == self.index {
                self.index += 1;
                start_pos = self.index;
                if start_pos >= self.path.len() {
                    return None;
                }
            } else {
                break;
            }
        }

        // safety: start_pos <= self.index <= self.path.len()
        let res = &self.path[start_pos..self.index];
        self.index += 1;
        Some(res)
    }
}

/// Lazy UTF-8 results for several candidate names, searched together in path order.
/// Prefer [`CPathSea::path_search_list`] for native paths or first-match lookup.
pub struct PathSearcher<'cp, R, T: Iterator<Item = R>> {
    pending: Option<(&'cp CPathSea, &'cp str, T, bool)>,
    results: Option<Box<dyn Iterator<Item = PathBuf> + Send + 'cp>>,
}

impl<'cp, R, T: Iterator<Item = R>> PathSearcher<'cp, R, T> {
    /// Search an expanded path for pre-expanded names without suffix inference.
    /// Work begins on `next()`. The candidate iterator must be replayable.
    /// `must_exist` permits disk retry on index misses, except on `!!` elements.
    pub fn new(
        cpse: &'cp CPathSea,
        path: &'cp str,
        filenames: impl IntoIterator<IntoIter = T, Item = R>,
        must_exist: bool,
    ) -> Self {
        Self {
            pending: Some((cpse, path, filenames.into_iter(), must_exist)),
            results: None,
        }
    }
}

impl<'cp, R, T> Iterator for PathSearcher<'cp, R, T>
where
    R: AsRef<str> + Send + 'cp,
    T: Iterator<Item = R> + Clone + Send + Sync + 'cp,
{
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if let Some((cpse, path, files, must_exist)) = self.pending.take() {
            self.results = Some(Box::new(search(cpse, path, files, must_exist, true)));
        }
        self.results.as_mut()?.find_map(into_output)
    }
}

/// Format a native path for CLI output. Returns `None` for non-UTF-8 paths.
/// On Windows, convert separators to `/` and lowercase an initial drive letter.
pub fn output(path: &Path) -> Option<String> {
    crate::config::path_string(path).ok().map(format_drive)
}

pub(crate) fn into_output(path: PathBuf) -> Option<String> {
    let text = path.into_os_string().into_string().ok()?;
    Some(format_drive(crate::config::normalize_separators(text)))
}

fn format_drive(mut text: String) -> String {
    if cfg!(windows)
        && text.as_bytes().get(1) == Some(&b':')
        && text.as_bytes()[0].is_ascii_alphabetic()
    {
        text[..1].make_ascii_lowercase();
    }
    text
}

/// Open a regular file to test readability and return the original path on success.
/// Does not search, expand a name or apply a filename policy.
pub fn readable_file(file: impl AsRef<Path>) -> Option<PathBuf> {
    let file = file.as_ref();
    if file.is_file() && std::fs::File::open(file).is_ok() {
        Some(file.to_owned())
    } else {
        None
    }
}

fn readable(file: PathBuf, fold: bool) -> Option<PathBuf> {
    if file.is_file() {
        return Some(file);
    }
    if !fold {
        return None;
    }
    let parent = file.parent()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let wanted = key(file.file_name()?.to_str()?, true);
    std::fs::read_dir(parent).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name();
        let actual = name.to_str()?;
        if key(actual, true) != wanted {
            return None;
        }
        let path = entry.path();
        path.is_file().then_some(path)
    })
}

pub(crate) fn lazy<Iter: Iterator>(
    init: impl FnOnce() -> Iter,
) -> impl Iterator<Item = Iter::Item> {
    let mut init = Some(init);
    let mut iter = None;
    std::iter::from_fn(move || {
        if let Some(start) = init.take() {
            iter = Some(start());
        }
        iter.as_mut()?.next()
    })
}

pub(crate) fn or_else_empty<First, Second>(
    first: First,
    fallback: impl FnOnce() -> Second,
) -> impl Iterator<Item = First::Item>
where
    First: Iterator,
    Second: Iterator<Item = First::Item>,
{
    let mut first = first.peekable();
    if first.peek().is_some() {
        Either::Left(first)
    } else {
        Either::Right(fallback())
    }
}

struct Hit {
    path: PathBuf,
    #[cfg(windows)]
    file: Option<std::fs::File>,
}

impl Hit {
    fn plain(path: PathBuf) -> Self {
        Self {
            path,
            #[cfg(windows)]
            file: None,
        }
    }

    fn indexed<const RESTORE_SPELLING: bool>(path: PathBuf) -> Option<Self> {
        #[cfg(windows)]
        if RESTORE_SPELLING {
            if let Some(file) = crate::filename::open_for_spelling(&path) {
                if let Ok(metadata) = file.metadata() {
                    return metadata.is_file().then_some(Self {
                        path,
                        file: Some(file),
                    });
                }
            }
        }
        path.is_file().then(|| Self::plain(path))
    }

    fn into_path<const RESTORE_SPELLING: bool>(self) -> PathBuf {
        #[cfg(windows)]
        if RESTORE_SPELLING {
            return crate::filename::long_path(self.path, self.file);
        }
        self.path
    }
}

fn element_hits<'a>(
    hits: impl Iterator<Item = Hit> + Send + 'a,
    all: bool,
) -> impl Iterator<Item = Hit> + Send + 'a {
    hits.take(if all { usize::MAX } else { 1 })
}

fn search_element<'a, const RESTORE_SPELLING: bool, Names, Name>(
    cpse: &'a CPathSea,
    element: Cow<'a, str>,
    names: Names,
    must_exist: bool,
    casefold: bool,
    all: bool,
) -> impl Iterator<Item = Hit> + Send + 'a
where
    Names: Iterator<Item = Name> + Clone + Send + 'a,
    Name: AsRef<str> + Send + 'a,
{
    let db_only = element.starts_with("!!");
    let elt = match element {
        Cow::Borrowed(text) => Cow::Borrowed(text.strip_prefix("!!").unwrap_or(text)),
        Cow::Owned(mut text) => {
            if db_only {
                text.drain(..2);
            }
            Cow::Owned(text)
        }
    };
    let db = cpse.database();
    let covered = db.covers(&elt);
    let indexed = if covered {
        let pattern = elt.clone();
        Either::Left(
            names
                .clone()
                .flat_map(move |name| db.candidates(pattern.clone(), name))
                .filter_map(Hit::indexed::<RESTORE_SPELLING>),
        )
    } else {
        Either::Right(std::iter::empty())
    };
    let disk_allowed = !db_only && !elt.is_empty() && (!covered || must_exist);
    let disk = move |fold| {
        let names = names.clone();
        let elt = elt.clone();
        cpse.element_dirs(&elt).flat_map(move |dir| {
            if cpse.debug.contains(DebugKinds::EXPAND) {
                log::debug!("directory for {elt}: {}", dir.display());
            }
            names.clone().filter_map(move |name| {
                let file = dir.join(name.as_ref());
                if cpse.debug.contains(DebugKinds::STAT) {
                    log::debug!("testing {}", file.display());
                }
                readable(file, fold).map(Hit::plain)
            })
        })
    };
    let disk = if !disk_allowed {
        Either::Left(std::iter::empty())
    } else {
        Either::Right(or_else_empty(disk(false), move || {
            if casefold {
                Either::Right(disk(true))
            } else {
                Either::Left(std::iter::empty())
            }
        }))
    };
    element_hits(or_else_empty(indexed, || disk), all)
}

/// CLI-style UTF-8 lookup: enumerate existing directories in a brace-expanded list
/// before searching. This resolves `//` and **strips `!!`**, unlike [`search_path`].
/// Expands variables and `~` in `name`, not in `expanded`. `all` selects all
/// distinct hits; `must_exist` permits retrying disk after an index miss.
pub fn search_expanded_path<'a>(
    cpse: &'a CPathSea,
    expanded: &'a str,
    name: &'a str,
    must_exist: bool,
    all: bool,
) -> impl Iterator<Item = String> + Send + 'a {
    lazy(move || {
        let name = crate::expand::expand(cpse, name);
        let casefold = !cfg!(windows) && crate::tex_file::flag(cpse, "texmf_casefold_search");
        if is_absolute_p(&name, true) {
            return Either::Left(readable(name.as_ref().into(), casefold).into_iter());
        }
        if cpse.debug.contains(DebugKinds::SEARCH) {
            log::debug!("search {name} in {expanded}");
        }
        let results = crate::expand::expanded_directories(cpse, expanded).flat_map(move |dir| {
            search_element::<false, _, _>(
                cpse,
                Cow::Owned(dir),
                std::iter::once(name.clone()),
                must_exist,
                casefold,
                all,
            )
        });
        Either::Right(distinct(results, all).map(|hit| hit.path))
    })
    .filter_map(into_output)
}

/// Search a prepared list, retaining `!!` and `//` for the search engine.
/// Returns UTF-8 strings, unlike [`CPathSea::path_search`]. `all` selects all
/// distinct hits instead of the first. `must_exist` never overrides `!!`.
pub fn search_path<'a>(
    cpse: &'a CPathSea,
    path: &'a str,
    name: &'a str,
    must_exist: bool,
    all: bool,
) -> impl Iterator<Item = String> + Send + 'a {
    lazy(move || {
        let name = crate::expand::expand(cpse, name);
        search(cpse, path, std::iter::once(name), must_exist, all)
    })
    .filter_map(into_output)
}

impl CPathSea {
    /// Expand variables and `~` in `name` and find the first hit without adding suffixes.
    /// Pass a list prepared by [`Self::brace_expand`] or [`Self::init_format`],
    /// not [`Self::path_expand`] (which removes `!!`). `must_exist` permits disk
    /// retry after an index miss except on `!!` elements. Without a covering index,
    /// ordinary elements are searched on disk even if `must_exist` is false.
    /// For automatic format paths and suffixes use [`Self::find_path`].
    pub fn path_search(&self, path: &str, name: &str, must_exist: bool) -> Option<PathBuf> {
        let name = crate::expand::expand(self, name);
        search(self, path, std::iter::once(name), must_exist, false).next()
    }

    /// Yield all distinct matches in path order with disk fallback enabled.
    /// Like [`Self::path_search`], this takes an already expanded path list.
    pub fn all_path_search<'a>(
        &'a self,
        path: &'a str,
        name: &'a str,
    ) -> impl Iterator<Item = PathBuf> + 'a {
        lazy(move || {
            search(
                self,
                path,
                std::iter::once(crate::expand::expand(self, name)),
                true,
                true,
            )
        })
    }

    /// Search an expanded path for pre-expanded candidates, without adding suffixes.
    /// Absolute and explicit relative names are tested first. Candidates must be
    /// replayable for successive directories. `all` selects all distinct matches
    /// instead of only the first; `must_exist` permits disk fallback except for `!!`.
    pub fn path_search_list<'a, Name: AsRef<str> + Send + 'a>(
        &'a self,
        path: &'a str,
        names: impl IntoIterator<Item = Name, IntoIter: Clone + Send + Sync + 'a>,
        must_exist: bool,
        all: bool,
    ) -> impl Iterator<Item = PathBuf> + 'a {
        search(self, path, names.into_iter(), must_exist, all)
    }
}

pub(crate) fn search<'a, Names, Name>(
    cpse: &'a CPathSea,
    path: &'a str,
    names: Names,
    must_exist: bool,
    all: bool,
) -> impl Iterator<Item = PathBuf> + Send + 'a
where
    Names: Iterator<Item = Name> + Clone + Send + Sync + 'a,
    Name: AsRef<str> + Send + 'a,
{
    search_files::<false, _, _>(cpse, path, names, must_exist, all)
}

pub(crate) fn search_files<'a, const RESTORE_SPELLING: bool, Names, Name>(
    cpse: &'a CPathSea,
    path: &'a str,
    names: Names,
    must_exist: bool,
    all: bool,
) -> impl Iterator<Item = PathBuf> + Send + 'a
where
    Names: Iterator<Item = Name> + Clone + Send + Sync + 'a,
    Name: AsRef<str> + Send + 'a,
{
    lazy(move || {
        if cpse.debug.contains(DebugKinds::SEARCH) {
            log::debug!("search in {path} (must_exist={must_exist}, all={all})");
        }
        let casefold = !cfg!(windows) && crate::tex_file::flag(cpse, "texmf_casefold_search");
        let absolute = names.clone().filter_map(move |name| {
            let name = name.as_ref();
            if is_absolute_p(name, true) {
                readable(name.into(), casefold).map(Hit::plain)
            } else {
                None
            }
        });
        let relative = lazy(move || {
            let relative = names.filter(|name| !is_absolute_p(name.as_ref(), true));
            if relative.clone().next().is_none() {
                return Either::Left(std::iter::empty());
            }
            let lookup = move |element| {
                search_element::<RESTORE_SPELLING, _, _>(
                    cpse,
                    Cow::Borrowed(element),
                    relative.clone(),
                    must_exist,
                    casefold,
                    all,
                )
            };
            let elements = PathElement::new(path, false);
            let results = elements.map(lookup).flatten();
            Either::Right(results)
        });
        distinct(absolute.chain(relative), all).map(Hit::into_path::<RESTORE_SPELLING>)
    })
}

fn distinct(results: impl Iterator<Item = Hit>, all: bool) -> impl Iterator<Item = Hit> {
    if !all {
        return Either::Left(results.take(1));
    }
    let mut seen = foldhash::HashSet::default();
    Either::Right(results.filter(move |hit| {
        let path = &hit.path;
        #[cfg(windows)]
        let key = path
            .to_str()
            .map(|text| crate::config::normalize_separators(text.to_lowercase()));
        #[cfg(not(windows))]
        let key = path.as_os_str().to_owned();
        seen.insert(key)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_list_matches_exact_paths_and_direct_children() {
        assert!(path_list_matches("/a/b/c.tex", "/a/b/c.tex"));
        assert!(path_list_matches("/a/b/c.tex", "/a/b/"));
        assert!(path_list_matches("/a/b/c", "/a/b"));
        assert!(path_list_matches("/a//b/./c", "/a/b"));
        assert!(path_list_matches("/a", "/"));
        assert!(path_list_matches("a", "."));
        assert!(!path_list_matches("/a/b/c", "/a"));
        assert!(!path_list_matches("/a/bb/c", "/a/b"));
        assert!(!path_list_matches("/a/b", "a/b"));
        assert!(!path_list_matches("a/b", "!!;;"));
        assert!(!path_list_matches("", "."));
    }

    #[test]
    fn empty_alternative_can_form_a_recursive_separator() {
        for target in ["a/c", "a/b/c"] {
            assert!(path_list_matches(target, "a/{b,}/c"));
            assert!(path_list_matches(target, "a/{b/,}c"));
        }
        assert!(path_list_matches("a/x/y/c", "a/{b,}/c"));
        assert!(!path_list_matches("a/x/y/c", "a/{b/,}c"));
    }

    #[test]
    fn path_list_matches_nested_alternatives_and_recursive_components() {
        let patterns = "/other;!!/树/{missing,b/{x,y}//tex,c/yes.cls}";
        assert!(path_list_matches("/树/b/y/tex", patterns));
        assert!(path_list_matches("/树/b/y/deep/tex/article.cls", patterns));
        assert!(path_list_matches("/树/c/yes.cls", patterns));
        assert!(path_list_matches("/a/b/c/d", "/a/b//"));
        assert!(path_list_matches("/a/x/b/y/end", "/a//b//end"));
        assert!(!path_list_matches("/树/b/z/deep/tex/article.cls", patterns));
        assert!(!path_list_matches("/树/b/y/tex/deep/article.cls", patterns));
        assert!(!path_list_matches("/a/b/c", "$ROOT//;~/b//"));
    }

    #[test]
    fn path_list_matches_uses_platform_path_rules() {
        assert_eq!(path_list_matches("/a/Ä/B", "/a/ä"), cfg!(windows));
        #[cfg(windows)]
        {
            assert!(path_list_matches(r"C:\TeX\pkg\x.sty", "c:/tex//"));
            assert!(!path_list_matches("C:/tex/x.sty", "C:tex"));
            assert!(!path_list_matches("C:/tex/x.sty", "D:/tex//"));
            assert!(path_list_matches(
                r"\\server\share\tex\x.sty",
                "//SERVER/share/tex"
            ));
            assert!(!path_list_matches(
                r"\\server\other\tex\x.sty",
                "//server/share/tex"
            ));
        }
        #[cfg(not(windows))]
        assert!(path_list_matches("/tex/x.sty", "/other:/tex"));
    }

    #[test]
    fn element() {
        assert_eq!(PathElement::new("", true).next(), None);
        assert_eq!(PathElement::new("", false).next(), None);

        let mut ele = PathElement::new(r"abcd;ef{gh,\;};ij}};lk{mn};", true);
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r"ef{gh,\;}"));
        assert_eq!(ele.next(), Some(r"ij}}"));
        assert_eq!(ele.next(), Some(r"lk{mn}"));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r"abcd;;lk{m;;n};", true);
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r"lk{m;;n}"));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r";abcd;;lk;;", true);
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r"lk"));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r";", true);
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r";;;", true);
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), Some(r""));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r"abcd;ef{gh,\;};ij}};lk{mn};", false);
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r"ef{gh,\;}"));
        assert_eq!(ele.next(), Some(r"ij}}"));
        assert_eq!(ele.next(), Some(r"lk{mn}"));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r"abcd;;lk{m;;n};", false);
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r"lk{m;;n}"));
        assert_eq!(ele.next(), None);

        let mut ele = PathElement::new(r";abcd;;lk{mn};", false);
        assert_eq!(ele.next(), Some(r"abcd"));
        assert_eq!(ele.next(), Some(r"lk{mn}"));
        assert_eq!(ele.next(), None);

        assert_eq!(PathElement::new(r";", false).next(), None);
        assert_eq!(PathElement::new(r";;;", false).next(), None);
    }

    #[test]
    fn component() {
        let p = r"/usr/texlive//l3kernel/";
        let mut com = PathComponents::new(p);
        assert_eq!(com.next(), Some(PathComponent::Root));
        assert_eq!(com.next(), Some(PathComponent::Normal("usr")));
        assert_eq!(com.next(), Some(PathComponent::Normal("texlive")));
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), Some(PathComponent::Normal("l3kernel")));
        assert_eq!(com.next(), None);

        let p = r"//latex/doc//";
        let mut com = PathComponents::new(p);
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), Some(PathComponent::Normal("latex")));
        assert_eq!(com.next(), Some(PathComponent::Normal("doc")));
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), None);

        let p = r"//latex/doc///";
        let mut com = PathComponents::new(p);
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), Some(PathComponent::Normal("latex")));
        assert_eq!(com.next(), Some(PathComponent::Normal("doc")));
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), None);

        assert_eq!(PathComponents::new("").next(), None);

        let mut com = PathComponents::new("./");
        assert_eq!(com.next(), Some(PathComponent::Normal(".")));
        assert_eq!(com.next(), None);

        let mut com = PathComponents::new("/");
        assert_eq!(com.next(), Some(PathComponent::Root));
        assert_eq!(com.next(), None);

        let mut com = PathComponents::new("//");
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), None);

        let mut com = PathComponents::new("///");
        assert_eq!(com.next(), Some(PathComponent::Sub));
        assert_eq!(com.next(), None);
    }
}
