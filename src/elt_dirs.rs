/* elt_dirs.rs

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

use crate::CPathSea;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub(crate) fn element_dirs(_cpse: &CPathSea, elt: &str) -> impl Iterator<Item = PathBuf> + Send {
    let offset = if cfg!(windows) && elt.starts_with("//") {
        2
    } else {
        0
    };
    let (root, rest) = match elt[offset..].find("//") {
        Some(pos) => (
            &elt[..offset + pos + 1],
            Some(elt[offset + pos + 2..].trim_start_matches('/')),
        ),
        None => (elt, None),
    };
    descend(PathBuf::from(root), rest)
}

fn descend(root: PathBuf, rest: Option<&str>) -> Box<dyn Iterator<Item = PathBuf> + Send> {
    let Some(root) = crate::filename::resolve_directory(root) else {
        return Box::new(std::iter::empty());
    };
    let Some(rest) = rest else {
        return Box::new(std::iter::once(root));
    };
    let dirs = WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| {
            entry.file_type().is_dir()
                && (entry.depth() == 0 || !entry.file_name().as_encoded_bytes().starts_with(b"."))
        })
        .filter_map(Result::ok)
        .map(|entry| entry.into_path());
    if rest.is_empty() {
        return Box::new(dirs);
    }
    let (literal, next) = match rest.split_once("//") {
        Some((literal, next)) => (literal, Some(next.trim_start_matches('/'))),
        None => (rest, None),
    };
    let literal = Path::new(literal).to_owned();
    let next = next.map(str::to_owned);
    Box::new(dirs.flat_map(move |dir| descend(dir.join(&literal), next.as_deref())))
}
