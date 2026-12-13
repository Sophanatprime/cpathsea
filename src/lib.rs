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

pub mod cnf;
mod config;
pub mod cpathsea;
pub mod db;
mod elt_dirs;
pub mod expand;
pub(crate) mod filename;
mod fontmap;
pub mod kpsewhich;
pub mod path_search;
pub mod security;
pub mod tex_file;
pub mod tex_glyph;
pub mod types;
pub mod variable;

pub use cnf::{cnf_get, cnf_line_env_program_name};
pub use config::Builder;
pub use cpathsea::CPathSea;
pub use expand::{brace_expand, default_expand, expand, path_expand, tilde_expand};
pub use path_search::{is_absolute_p, readable_file, PathElement, PathSearcher};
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
