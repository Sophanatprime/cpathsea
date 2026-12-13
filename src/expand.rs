/* expand.rs: general expansion.

This file is a Rust rewrite of the https://tug.org/kpathsea/.

Copyright 2025-2026 Wenjian Chern.

Original C implementation:
  Copyright 1993, 1994, 1995, 1996, 1997, 2005, 2008, 2009, 2011,
            2012, 2016, 2017 Karl Berry.
  Copyright 1997-2005 Olaf Weber.

This library is free software; you can redistribute it and/or
modify it under the terms of the GNU Lesser General Public
License as published by the Free Software Foundation; either
version 2.1 of the License, or (at your option) any later version.

This library is distributed in the hope that it will be useful,
but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
Lesser General Public License for more details.

You should have received a copy of the GNU Lesser General Public
License along with this library; if not, see <https://www.gnu.org/licenses/>. */

use itertools::Itertools;
use std::borrow::Cow;
use std::path::Path;

use crate::elt_dirs::element_dirs;
use crate::path_search::PathElement;
use crate::types::*;
use crate::variable::var_expand;
use crate::CPathSea;
use crate::{home_dir, is_brace_sep, is_dir_sep, is_env_sep};

impl CPathSea {
    /// Expand variables, then a leading `~`, in **one name**. Does not split
    /// path lists, expand braces or walk directories. May borrow unchanged input.
    ///
    /// ```
    /// let tex = cpathsea::CPathSea::builder().standalone().variable("HOME", "home").build()?;
    /// assert_eq!(tex.var_expand("~/{a,b}"), "~/{a,b}");
    /// assert_eq!(tex.expand("~/{a,b}"), "home/{a,b}");
    /// assert_eq!(tex.brace_expand("~/{a,b}"), "home/a;home/b");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn expand<'s>(&self, name: &'s str) -> Cow<'s, str> {
        expand(self, name)
    }

    /// Expand **only** a leading `~` (also after `!!`) in one name.
    /// Uses the instance's `HOME`, then the current user's home, then `.`.
    /// `~user` warns and uses the current home; it does not look up other users.
    pub fn tilde_expand<'s>(&self, name: impl Into<Cow<'s, str>>) -> Cow<'s, str> {
        tilde_expand(self, name)
    }

    /// Insert `fallback` at **one** empty search-list position: leading, then
    /// trailing, then the first doubled separator. Empty input or a single
    /// separator becomes `fallback`. Does not expand variables or touch disk.
    ///
    /// ```
    /// let tex = cpathsea::CPathSea::builder().standalone().build()?;
    /// assert_eq!(tex.default_expand("a;;b", "x;y"), "a;x;y;b");
    /// assert_eq!(tex.default_expand(";a;", "x"), "x;a;");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn default_expand<'s>(
        &self,
        path: impl Into<Cow<'s, str>>,
        fallback: &str,
    ) -> Cow<'s, str> {
        default_expand(self, path, fallback)
    }

    /// Prepare a search list without testing whether directories exist.
    ///
    /// Substitutes variables, expands nested alternatives and per-element tildes,
    /// then applies `KPSE_DOT`. Returns a `;`-separated list retaining `!!` and
    /// `//` for [`Self::path_search`]. Use [`Self::default_expand`] separately
    /// to supply a fallback, or [`Self::path_expand`] to enumerate directories.
    ///
    /// ```
    /// let tex = cpathsea::CPathSea::builder().standalone().build()?;
    /// assert_eq!(tex.brace_expand("!!{a,b}{1,2}//"), "!!a1//;!!b1//;!!a2//;!!b2//");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn brace_expand(&self, path: &str) -> String {
        brace_expand(self, path)
    }

    /// Enumerate existing directories as a `;`-separated UTF-8 string.
    ///
    /// Runs [`Self::brace_expand`], strips `!!` and traverses `//` on disk.
    /// Missing directories are omitted; no matches yield an empty string.
    /// **Do not** use this to prepare a database-only search: it loses `!!`.
    /// To stop early for one expanded element use [`Self::element_dirs`].
    ///
    /// ```
    /// let tex = cpathsea::CPathSea::builder().standalone().build()?;
    /// assert_eq!(tex.brace_expand("!!./"), "!!./");
    /// assert_eq!(tex.path_expand("!!./"), ".");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn path_expand(&self, path: impl Into<String>) -> String {
        path_expand(self, path)
    }
}

/// Expand variables and a leading `~` in one name. See [`CPathSea::expand`].
pub fn expand<'s>(cpse: &CPathSea, s: &'s str) -> Cow<'s, str> {
    if s.contains('$') {
        tilde_expand(cpse, var_expand(cpse, s))
    } else {
        tilde_expand(cpse, s)
    }
}

fn brace_expand_1(_cpse: &CPathSea, path: &str) -> Vec<String> {
    fn parse(text: &str, index: &mut usize, depth: usize) -> Option<Vec<String>> {
        if depth > 128 {
            return None;
        }
        let mut result = Vec::new();
        let mut partial = vec![String::new()];
        let bytes = text.as_bytes();
        let mut start = *index;
        while *index < bytes.len() {
            let byte = bytes[*index];
            if bytes[*index..].starts_with(b"${") {
                *index += text[*index..].find('}')? + 1;
                continue;
            }
            if byte == b'{' || byte == b'}' || is_brace_sep(byte) {
                for prefix in &mut partial {
                    prefix.push_str(&text[start..*index]);
                }
                *index += 1;
                if byte == b'{' {
                    let choices = parse(text, index, depth + 1)?;
                    let mut product = Vec::new();
                    for choice in choices {
                        for prefix in &partial {
                            product.push(format!("{prefix}{choice}"));
                        }
                    }
                    partial = product;
                } else {
                    result.append(&mut partial);
                    if byte == b'}' {
                        return (depth > 0).then_some(result);
                    }
                    partial.push(String::new());
                }
                start = *index;
            } else {
                *index += 1;
            }
        }
        for prefix in &mut partial {
            prefix.push_str(&text[start..]);
        }
        result.extend(partial);
        (depth == 0).then_some(result)
    }
    parse(path, &mut 0, 0).unwrap_or_else(|| vec![path.to_owned()])
}

/// Expand a search list **without** enumerating directories. See [`CPathSea::brace_expand`].
pub fn brace_expand(cpse: &CPathSea, path: &str) -> String {
    fn append(cpse: &CPathSea, path: &str, output: &mut String, depth: usize) {
        for elt in PathElement::new(path, true) {
            for item in brace_expand_1(cpse, elt) {
                let expanded = expand(cpse, &item);
                if expanded != item && depth < 64 {
                    append(cpse, &expanded, output, depth + 1);
                } else {
                    output.push_str(&expanded);
                    output.push(ENV_SEP);
                }
            }
        }
    }
    let mut paths = String::new();
    append(cpse, &var_expand(cpse, path), &mut paths, 0);
    paths.pop();
    dot_expand(cpse, paths)
}

/// Expand a leading `~` without variable substitution. See [`CPathSea::tilde_expand`].
pub fn tilde_expand<'s>(cpse: &CPathSea, name: impl Into<Cow<'s, str>>) -> Cow<'s, str> {
    let name = name.into();
    let name_bytes = name.as_bytes();
    let is_not_check = name.starts_with("!!");
    let (prefix, mut start) = if is_not_check { ("!!", 2) } else { ("", 0) };

    // USE_GETPWNAM ? `~user`?
    if name_bytes[start..].first() != Some(&b'~') {
        name
    } else {
        let home = cpse
            .env("HOME")
            .map(str::to_owned)
            .or_else(|| home_dir(None))
            .unwrap_or(String::from("."));
        let mut home = home.as_str();

        // find user name, we don't have password, just ignore the user name.
        start += 1;
        let step = name_bytes[start..]
            .iter()
            .position(|b| is_dir_sep(*b))
            .unwrap_or(name_bytes[start..].len());
        if step != 0 {
            log::warn!(
                target: "cpathsea:expand tilde",
                "Username '{}' has been ignored, current username is used",
                &name[start..start+step]
            );
            start += step;
        }

        if home.len() >= 2 && is_dir_sep(home.as_bytes()[0]) && is_dir_sep(home.as_bytes()[1]) {
            home = &home[1..];
        }

        if let Some(last) = home.as_bytes().last() {
            if is_dir_sep(*last) && name_bytes.get(start).is_some_and(|byte| is_dir_sep(*byte)) {
                start += 1;
            }
        }

        format!("{}{}{}", prefix, home, &name[start..])
            .replace("\\", "/")
            .into()
    }
}

/// Insert a fallback at one empty path element. See [`CPathSea::default_expand`].
pub fn default_expand<'s>(
    cpse: &CPathSea,
    path: impl Into<Cow<'s, str>>,
    fallback: &str,
) -> Cow<'s, str> {
    let _ = cpse;
    let path: Cow<'_, str> = path.into();

    if path.is_empty() {
        fallback.to_string().into()
    } else if is_env_sep(path.as_bytes()[0]) {
        if path.len() == 1 {
            fallback.to_string().into()
        } else {
            format!("{fallback}{path}").into()
        }
    } else if is_env_sep(path.as_bytes()[path.len() - 1]) {
        format!("{path}{fallback}").into()
    } else {
        let pos = std::iter::zip(path.as_bytes(), &path.as_bytes()[1..])
            .position(|(&l, &r)| is_env_sep(l) && is_env_sep(r));
        if let Some(pos) = pos {
            let mut path = path.into_owned();
            path.insert_str(pos + 1, fallback);
            path.into()
        } else {
            path
        }
    }
}

/// Apply just the `KPSE_DOT` step of [`brace_expand`]. If set, replace a
/// leading `.` component or prefix other relative entries; skip empty entries
/// and leave absolute and `!!` entries alone. Does not resolve `//`.
pub fn dot_expand(cpse: &CPathSea, s: String) -> String {
    let Some(kpse_dot) = cpse.env("KPSE_DOT") else {
        return s;
    };
    let mut ret = String::new();

    for elt in PathElement::new(&s, false) {
        let elt_bytes = elt.as_bytes();
        if elt_bytes.is_empty() {
            continue;
        }
        if Path::new(elt).is_absolute() || elt.starts_with("!!") {
            ret.push_str(elt);
        } else if elt == "." {
            ret.push_str(kpse_dot);
        } else if elt_bytes.len() > 1 && elt_bytes[0] == b'.' && is_dir_sep(elt_bytes[1]) {
            ret.push_str(kpse_dot);
            ret.push_str(&elt[1..]);
        } else {
            ret.push_str(kpse_dot);
            ret.push(DIR_SEP);
            ret.push_str(elt);
        }
        ret.push(ENV_SEP);
    }
    ret.pop();
    ret
}

/// Walk the filesystem after brace expansion, discarding `!!` and resolving `//`.
/// See [`CPathSea::path_expand`]; use [`brace_expand`] to retain search semantics.
pub fn path_expand(cpse: &CPathSea, path: impl Into<String>) -> String {
    let path = path.into();
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    let expanded = brace_expand(cpse, &path);
    let joined = expanded_directories(cpse, &expanded).join(&ENV_SEP.to_string());
    joined
}

pub(crate) fn expanded_directories<'a>(
    cpse: &'a CPathSea,
    expanded: &'a str,
) -> impl Iterator<Item = String> + 'a {
    PathElement::new(expanded, false)
        .flat_map(|elt| element_dirs(cpse, elt.trim_start_matches("!!")))
        .filter_map(|dir| crate::path_search::output(&dir))
        .map(|mut dir| {
            if dir.ends_with('/') && dir.len() > 1 && !dir.ends_with(":/") {
                dir.pop();
            }
            dir
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_brace_expand() {
        let s = "ab/{cd,ef/{gh,${ij}}/kl}/mn";
        assert_eq!(
            &brace_expand_1(&CPathSea::default(), s),
            &["ab/cd/mn", "ab/ef/gh/kl/mn", "ab/ef/${ij}/kl/mn",]
        );
        let s = "ab/{cd,ef/{gh,${ij},}/kl,}/mn";
        assert_eq!(
            &brace_expand_1(&CPathSea::default(), s),
            &[
                "ab/cd/mn",
                "ab/ef/gh/kl/mn",
                "ab/ef/${ij}/kl/mn",
                "ab/ef//kl/mn",
                "ab//mn"
            ]
        );
    }

    #[test]
    fn test_tilde_expand() {
        let cpse = &CPathSea::default();
        let home = &home_dir(None)
            .unwrap_or(String::from("."))
            .replace("\\", "/");

        assert_eq!(&tilde_expand(cpse, ""), "");
        assert_eq!(&tilde_expand(cpse, "none"), "none");
        assert_eq!(&tilde_expand(cpse, "~root"), home);
        assert_eq!(&tilde_expand(cpse, "~root/"), &format!("{home}/"));
        assert_eq!(&tilde_expand(cpse, "~"), home);
        assert_eq!(&tilde_expand(cpse, "~/"), &format!("{home}/"));
        assert_eq!(&tilde_expand(cpse, "foo~bar"), "foo~bar");

        assert_eq!(&tilde_expand(cpse, "!!"), "!!");
        assert_eq!(&tilde_expand(cpse, "!!none"), "!!none");
        assert_eq!(&tilde_expand(cpse, "!!~root"), &format!("!!{home}"));
        assert_eq!(&tilde_expand(cpse, "!!~root/"), &format!("!!{home}/"));
        assert_eq!(&tilde_expand(cpse, "!!~"), &format!("!!{home}"));
        assert_eq!(&tilde_expand(cpse, "!!~/"), &format!("!!{home}/"));
        assert_eq!(&tilde_expand(cpse, "!!foo~bar"), "!!foo~bar");
    }

    #[test]
    fn test_default_expand() {
        let cpse = &CPathSea::default();
        let default_path = "default";

        assert_eq!(&default_expand(cpse, "", default_path), default_path);
        assert_eq!(&default_expand(cpse, "none", default_path), "none");

        assert_eq!(&default_expand(cpse, ";", default_path), default_path);
        #[cfg(not(windows))]
        assert_eq!(&default_expand(cpse, ":", default_path), default_path);

        assert_eq!(
            &default_expand(cpse, ";first", default_path),
            &format!("{default_path};first")
        );
        #[cfg(not(windows))]
        assert_eq!(
            &default_expand(cpse, ":first", default_path),
            &format!("{default_path}:first")
        );

        assert_eq!(
            &default_expand(cpse, ";first;", default_path),
            &format!("{default_path};first;")
        );
        #[cfg(not(windows))]
        assert_eq!(
            &default_expand(cpse, ":first:", default_path),
            &format!("{default_path}:first:")
        );

        assert_eq!(
            &default_expand(cpse, "last;", default_path),
            &format!("last;{default_path}")
        );
        #[cfg(not(windows))]
        assert_eq!(
            &default_expand(cpse, "last:", default_path),
            &format!("last:{default_path}")
        );

        assert_eq!(
            &default_expand(cpse, "middle;;middle", default_path),
            &format!("middle;{default_path};middle")
        );
        #[cfg(not(windows))]
        assert_eq!(
            &default_expand(cpse, "middle::middle", default_path),
            &format!("middle:{default_path}:middle")
        );

        assert_eq!(
            &default_expand(cpse, "{middle;;middle}", default_path),
            &format!("{{middle;{default_path};middle}}")
        );
        #[cfg(not(windows))]
        assert_eq!(
            &default_expand(cpse, "{middle::middle}", default_path),
            &format!("{{middle:{default_path}:middle}}")
        );
    }
}
