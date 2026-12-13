/* variable.rs: general expansion.

This file is a Rust rewrite of the https://tug.org/kpathsea/.

Copyright 2025-2026 Wenjian Chern.

Original C implementation:
  Copyright 1993, 1994, 1995, 1996, 2008, 2009, 2011, 2012, 2016 Karl Berry.
  Copyright 1997, 1999, 2001, 2002, 2005 Olaf Weber.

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

use crate::expand::expand;
use crate::types::DebugKinds;
use crate::{is_var_begin_delimiter, is_var_char, is_var_end_delimiter, is_var_start, CPathSea};
use std::borrow::Cow;

pub(crate) fn environment<'a>(cpse: &'a CPathSea, var: &str, dotted: bool) -> Option<Cow<'a, str>> {
    let program = &cpse.program_name;
    let first = if dotted {
        cpse.env(&format!("{var}.{program}"))
    } else {
        None
    };
    let result = first
        .or_else(|| cpse.env(&format!("{var}_{program}")))
        .or_else(|| cpse.env(var))?;
    #[cfg(windows)]
    if result.contains('\\') {
        return Some(Cow::Owned(result.replace('\\', "/")));
    }
    Some(Cow::Borrowed(result))
}

impl CPathSea {
    /// Resolve a bare variable name (no `$`) and expand the selected value.
    ///
    /// Nonempty instance/environment values are tried in order: `NAME.program`,
    /// `NAME_program`, `NAME`, then [`Self::cnf_get`]. Returns `None` if absent.
    /// [`Self::expand`] resolves references and a leading `~`, but not braces,
    /// empty path elements or recursive directories. Use [`Self::init_format`]
    /// for the actual search list of a format.
    pub fn var_value(&self, var: &str) -> Option<String> {
        var_value(self, var)
    }

    /// Substitute `$NAME` and `${NAME}` recursively in text, not a bare key.
    ///
    /// References try `NAME_program`, then `NAME`, then [`Self::cnf_get`]. Unlike
    /// [`Self::var_value`], they do not try a dotted environment override first.
    /// A leading `~` in a substituted value is expanded, but one in the input
    /// itself is left for [`Self::expand`]. Unresolved references (including
    /// cycles) retain `$NAME` but drop `${NAME}`.
    ///
    /// ```
    /// let tex = cpathsea::CPathSea::builder().standalone().variable("ROOT", "tree").build()?;
    /// assert_eq!(tex.var_value("MISSING"), None);
    /// assert_eq!(tex.var_expand("$ROOT/$MISSING/${MISSING}"), "tree/$MISSING/");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn var_expand(&self, text: &str) -> String {
        var_expand(self, text)
    }
}

/// Look up a bare key with overrides and expand its value. See [`CPathSea::var_value`].
pub fn var_value(cpse: &CPathSea, var: &str) -> Option<String> {
    let result = environment(cpse, var, true)
        .or_else(|| cpse.cnf_get(var).map(Cow::Borrowed))
        .map(|value| {
            if value.contains('$') {
                expand(cpse, &value).into_owned()
            } else {
                cpse.tilde_expand(value).into_owned()
            }
        });
    if cpse.debug.contains(DebugKinds::VARS) {
        log::debug!("variable {var} = {result:?}");
    }
    result
}

/// Substitute references in text, preserving unknown `$NAME` but not `${NAME}`.
/// See [`CPathSea::var_expand`] for precedence and examples.
pub fn var_expand(cpse: &CPathSea, s: &str) -> String {
    expand_inner(cpse, s, &mut Vec::new())
}

fn expand_inner(cpse: &CPathSea, s: &str, stack: &mut Vec<String>) -> String {
    if !s.contains('$') {
        return s.to_owned();
    }
    let mut expansion = String::with_capacity(s.len());
    let mut resolve = |var: &str, output: &mut String| {
        if stack.len() >= 128 || stack.iter().any(|entry| entry == var) {
            return false;
        }
        let Some(value) =
            environment(cpse, var, false).or_else(|| cpse.cnf_get(var).map(Cow::Borrowed))
        else {
            return false;
        };
        if cpse.debug.contains(DebugKinds::VARS) {
            log::debug!("expanding {var} = {value}");
        }
        let nested = if value.contains('$') {
            stack.push(var.to_owned());
            let expanded = expand_inner(cpse, &value, stack);
            stack.pop();
            Cow::Owned(expanded)
        } else {
            value
        };
        output.push_str(&crate::expand::tilde_expand(cpse, nested));
        true
    };
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if is_var_start(c) {
            match chars.next() {
                // case 1: $VAR
                Some(next_c) if is_var_char(next_c) => {
                    // collect name constituents, then expand
                    let mut var = String::new();
                    var.push(next_c);
                    while let Some(&c) = chars.peek() {
                        if is_var_char(c) {
                            chars.next();
                            var.push(c);
                        } else {
                            break;
                        }
                    }

                    // if no expansion, include the literal `$VAR` construct,
                    // so filenames containing dollar sign can be read.
                    if !resolve(&var, &mut expansion) {
                        expansion.push(c); // $
                        expansion.push_str(&var);
                    }
                }
                // case 2: ${VAR}
                Some(next_c) if is_var_begin_delimiter(next_c) => {
                    let mut var = String::new();
                    loop {
                        if let Some(c) = chars.next() {
                            if is_var_end_delimiter(c) {
                                // we do not put ${VAR} back to expansion
                                resolve(&var, &mut expansion);
                                break;
                            } else {
                                var.push(c);
                            }
                        } else {
                            log::warn!(
                                target: "cpathsea::variable expand",
                                "No matching }} for ${{ in the path element {:?}", s
                            );
                            break;
                        }
                    }
                }
                Some(next_c) => {
                    expansion.push(c);
                    expansion.push(next_c);
                    log::warn!(
                        target: "cpathsea::variable expand",
                        "Unrecognized variable construct '{}{}' in the path element {:?}",
                        c, next_c, s
                    );
                }
                // case 5: EOF
                None => {
                    expansion.push(c);
                    log::warn!(
                        target: "cpathsea::variable expand",
                        "'$' is the last character of the path element {:?}", s
                    );
                }
            }
        } else {
            expansion.push(c);
        }
    }

    expansion
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, thread};

    use super::*;

    #[test]
    fn test_var_expand() {
        let cpse = Arc::new(
            CPathSea::builder()
                .standalone()
                .variable("OOF", "foo value")
                .variable("DOLLAR", "$")
                .variable("REC", "$REC")
                .variable("REC_A", "$REC_B")
                .variable("REC_B", "$REC_C")
                .variable("REC_C", "$REC_D")
                .variable("REC_D", "$REC_A")
                .build()
                .unwrap(),
        );
        let handle = |cpse: &CPathSea| {
            assert_eq!(&var_expand(cpse, "a"), "a");
            assert_eq!(&var_expand(cpse, "$FOO"), "$FOO");
            assert_eq!(&var_expand(cpse, "${FOO}"), "");
            assert_eq!(&var_expand(cpse, "a$FOO"), "a$FOO");
            assert_eq!(&var_expand(cpse, "a${FOO}"), "a");
            assert_eq!(&var_expand(cpse, "$FOO a"), "$FOO a");
            assert_eq!(&var_expand(cpse, "${FOO} a"), " a");
            assert_eq!(&var_expand(cpse, "a$FOO b"), "a$FOO b");
            assert_eq!(&var_expand(cpse, "a${FOO} b"), "a b");

            assert_eq!(&var_expand(cpse, "OOF"), "OOF");
            assert_eq!(&var_expand(cpse, "a$OOF"), "afoo value");
            assert_eq!(&var_expand(cpse, "a${OOF}b"), "afoo valueb");
            assert_eq!(&var_expand(cpse, "a${}b"), "ab");
            assert_eq!(&var_expand(cpse, "$DOLLAR a"), "$ a");
            assert_eq!(&var_expand(cpse, "${DOLLAR}DOLLAR a"), "$DOLLAR a");

            assert_eq!(&var_expand(cpse, "$$"), "$$");
            assert_eq!(&var_expand(cpse, "a${oops"), "a"); // warn!

            assert_eq!(&var_expand(cpse, "$REC"), "$REC"); // error! ref itself
            assert_eq!(&var_expand(cpse, "$REC_A"), "$REC_A"); // error! ref itself
            assert_eq!(&var_expand(cpse, "$REC_B"), "$REC_B"); // error! ref itself
        };

        handle(&cpse.clone());

        let mut handles = vec![];
        for _ in 0..20 {
            let cpse = cpse.clone();
            handles.push(thread::spawn(move || handle(&cpse)));
        }

        for handle in handles {
            handle.join().unwrap();
        }
    }
}
