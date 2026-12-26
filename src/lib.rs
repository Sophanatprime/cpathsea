/* lib.rs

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

//! TeX file lookup, configuration and path expansion with an instance-local [`CPathSea`].
//!
//! Start with [`CPathSea::builder`]. Choose [`Builder::tex_live`] for an installation,
//! [`Builder::first_cnf_file`] for a bootstrap file, or [`Builder::search_root`]
//! with [`Builder::standalone`] for a directory tree without a TeX installation.
//!
//! | Task | Method | Input and result |
//! | --- | --- | --- |
//! | Inspect configuration | [`CPathSea::cnf_get`] | Bare key → unexpanded configuration, ignoring overrides |
//! | Resolve a setting | [`CPathSea::var_value`] | Bare key → effective value, or `None` |
//! | Substitute variables | [`CPathSea::var_expand`] | Text containing `$NAME` or `${NAME}` → text |
//! | Expand one name | [`CPathSea::expand`] | Variables, then leading `~` |
//! | Prepare a search list | [`CPathSea::brace_expand`] | Alternatives expanded; `!!` and `//` preserved |
//! | List existing directories | [`CPathSea::path_expand`] | Walk the filesystem, resolving `//` |
//! | Search an explicit list | [`CPathSea::path_search`] | Expanded list and name, no suffix inference |
//! | Search by format | [`CPathSea::find_path`] | Name and [`FileFormat`] → first native path |
//! | Inspect indexed files and directories | [`db::DbPaths::iter`] | Borrow [`db::EntryRef`] records without checking the filesystem |
//!
//! ```
//! use cpathsea::{CPathSea, FileFormat};
//! let tex = CPathSea::builder().standalone().program("latex")
//!     .variable("ROOT", "tree").variable("TEXINPUTS", "!!$ROOT/{base,extra}//").build()?;
//! assert_eq!(tex.cnf_get("TEXINPUTS"), None);
//! assert_eq!(tex.var_value("TEXINPUTS").as_deref(), Some("!!tree/{base,extra}//"));
//! assert_eq!(tex.init_format(FileFormat::TeX), "!!tree/base//;!!tree/extra//");
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! `parallel` enables optional parallel index construction (opt in per instance via
//! [`Builder::parallel`]) and is compiled by default. Unicode filenames are
//! passed to the filesystem without Unicode normalization.

#![warn(missing_docs)]

/// Configuration file keys, raw values and command-line assignments.
pub mod cnf;
mod config;
/// Search context and UTF-8 result iterator. [`CPathSea`] is also exported at the crate root.
pub mod cpathsea;
/// Ordered filename indexes (`ls-R`), database roots and filename aliases.
pub mod db;
mod elt_dirs;
/// Expansion stages for names, search lists and existing directories.
pub mod expand;
pub(crate) mod filename;
mod fontmap;
/// Format names, inference and help text shared by command-line clients.
pub mod kpsewhich;
/// Path-list parsing and explicit searches without format-specific suffixes.
pub mod path_search;
/// Input and output filename policies. Searches do not apply these automatically.
pub mod security;
/// Format-specific search paths, variable names and suffix handling.
pub mod tex_file;
/// Lookup of existing PK and GF bitmap fonts, including resolution fallbacks.
pub mod tex_glyph;
/// File formats, diagnostics and shared data types.
pub mod types;
/// Effective variable values and recursive substitution in arbitrary text.
pub mod variable;

pub use cnf::{cnf_get, cnf_line_env_program_name};
pub use config::{resolve_tex_environment, Builder};
pub use cpathsea::CPathSea;
pub use expand::{brace_expand, default_expand, expand, path_expand, tilde_expand};
pub use path_search::{is_absolute_p, path_list_matches, readable_file, PathElement, PathSearcher};
pub use security::{FileSecurity, SecurityType};
pub use tex_file::{format_paths, init_format, init_format_return_varlist};
pub use tex_glyph::{bitmap_tolerance, magstep_fix, GlyphFile, GlyphSource};
pub use types::{Error, FileFormat};
pub use variable::{var_expand, var_value};

#[inline]
pub(crate) fn home_dir(user: Option<&str>) -> Option<String> {
    let _ = user;
    // TODO: use homedir::home?
    std::env::home_dir().and_then(|path| path.into_os_string().into_string().ok())
}

#[inline]
#[cfg(windows)]
fn is_brace_sep(c: u8) -> bool {
    c == b';' || c == b','
}

#[inline]
#[cfg(not(windows))]
fn is_brace_sep(c: u8) -> bool {
    c == b';' || c == b',' || c == b':'
}

#[inline]
#[cfg(windows)]
fn is_dir_sep(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

#[inline]
#[cfg(not(windows))]
fn is_dir_sep(c: u8) -> bool {
    c == b'/'
}

#[inline]
#[cfg(windows)]
fn is_env_sep(c: u8) -> bool {
    c == b';'
}

#[inline]
#[cfg(not(windows))]
fn is_env_sep(c: u8) -> bool {
    c == b';' || c == b':'
}

#[inline]
fn is_var_start(c: char) -> bool {
    c == '$'
}

#[inline]
fn is_var_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

#[inline]
fn is_var_begin_delimiter(c: char) -> bool {
    c == '{'
}

#[inline]
fn is_var_end_delimiter(c: char) -> bool {
    c == '}'
}
