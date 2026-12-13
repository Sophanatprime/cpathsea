/* cnf.rs: read config files.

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

use std::fs;
use std::{io, path::PathBuf};

use either::Either;
use std::collections::HashMap;

use crate::types::*;
use crate::CPathSea;
use crate::{is_env_sep, is_var_begin_delimiter, is_var_end_delimiter, is_var_start};

/// Standard configuration filename searched for in each `TEXMFCNF` directory.
pub static CNF_NAME: &str = "texmf.cnf";

#[inline]
fn remove_comments(line: &str) -> &str {
    let mut line = line.trim_ascii_end();
    while let Some(back_step) = line
        .as_bytes()
        .iter()
        .rev()
        .position(|&c| c == b'%' || c == b'#')
    {
        line = line[..line.len() - back_step - 1].trim_ascii_end();
    }
    line
}

fn do_line(
    hash_or_env: Either<&mut Cnf, (&str, &mut HashMap<String, String>)>,
    line: &str,
) -> Result<(), Error> {
    let raw_line = line;
    let mut line = line.trim_ascii_start();
    if line.is_empty() || line.starts_with('%') || line.starts_with('#') {
        return Ok(());
    }

    line = remove_comments(line);

    let var = line
        .as_bytes()
        .iter()
        .position(|&c| c.is_ascii_whitespace() || c == b'=' || c == b'.')
        .map(|idx| &line[..idx])
        .unwrap_or(line);
    if var.is_empty() {
        return Err(Error::CnfLine(format!(
            "No cnf variable name in '{}'",
            raw_line
        )));
    }

    line = line[var.len()..].trim_ascii_start();
    let prog = if line.starts_with('.') {
        line = line[1..].trim_ascii_start();
        let prog = line
            .as_bytes()
            .iter()
            .position(|&c| c.is_ascii_whitespace() || c == b'=')
            .map(|idx| &line[..idx])
            .unwrap_or(line);
        if prog.is_empty() {
            return Err(Error::CnfLine(format!(
                "Empty program name qualifier in '{}'",
                raw_line
            )));
        } else {
            let illegal = prog.as_bytes().iter().find(|&&c| {
                c.is_ascii()
                    && (is_var_begin_delimiter(c as char)
                        || is_var_end_delimiter(c as char)
                        || is_var_start(c as char)
                        || is_env_sep(c))
            });
            if let Some(&c) = illegal {
                return Err(Error::CnfLine(format!(
                    "Unlikely character {} in program name in '{}'",
                    char::from(c),
                    raw_line
                )));
            }
        }
        line = line[prog.len()..].trim_ascii_start();
        Some(prog)
    } else {
        None
    };

    if line.starts_with('=') {
        line = line[1..].trim_ascii_start();
    }
    if line.is_empty() {
        return Err(Error::CnfLine(format!("No cnf value in '{}'", raw_line)));
    }

    #[cfg(windows)]
    let value = line.to_owned();
    #[cfg(not(windows))]
    let value = line.replace(';', ":");

    match hash_or_env {
        Either::Right((program_name, variables)) => {
            let qualifier = prog.unwrap_or(program_name);
            if !qualifier.is_empty() {
                variables.insert(format!("{var}_{qualifier}"), value.clone());
            }
            variables.insert(var.to_owned(), value);
        }
        Either::Left(cnf_hash) => {
            let key = if let Some(prog) = prog {
                format!("{}.{}", var, prog)
            } else {
                var.to_string()
            };
            log::trace!(
                target: "cpathsea::cnf line",
                "Insert cnf_hash entry '{}' = '{}'", key, value
            );
            cnf_hash.insert(key, value);
        }
    }

    Ok(())
}

/// Apply one `--cnf-line` assignment as an instance override. See [`CPathSea::apply_cnf_line`].
pub fn cnf_line_env_program_name(cpse: &mut CPathSea, line: &str) {
    match do_line(
        Either::Right((&cpse.program_name, &mut cpse.variables)),
        line,
    ) {
        Ok(()) => cpse.reset_search(),
        Err(error) => log::warn!("{error}"),
    }
}

fn read_cnf(
    cpse: &CPathSea,
    cnf_hash: &mut Cnf,
    cnf_file: &str,
    mut lines: impl Iterator<Item = (usize, String)>,
) {
    let _ = cpse;

    while let Some((lineno, mut line)) = lines.next() {
        line.truncate(line.trim_ascii_end().len());

        // concatenate consecutive lines that end with `\`
        // we allow comments after `\`, whereas kpathsea do not
        let mut acc_lineno = lineno;
        loop {
            let try_line = remove_comments(&line);
            if try_line.ends_with('\\') {
                line.truncate(try_line.len() - 1);
                if let Some((next_lineno, next_line)) = lines.next() {
                    acc_lineno = next_lineno;
                    let next_line = remove_comments(&next_line);
                    if next_line.is_empty() {
                        break;
                    } else {
                        line.push_str(next_line);
                    }
                } else {
                    log::warn!(
                        target: "cpathsea::cnf read",
                        "'{}:{}' Last line of file ends with '\\'", cnf_file, acc_lineno
                    );
                    break;
                }
            } else {
                break;
            }
        }

        match do_line(Either::Left(cnf_hash), &line) {
            Err(Error::CnfLine(e)) => log::warn!(
                target: "cpathsea::cnf read",
                "'{}:{}' File raise a error '{}'",
                cnf_file,
                if lineno == acc_lineno {
                    format!("{}", lineno)
                } else {
                    format!("{}-{}", lineno, acc_lineno)
                },
                e
            ),
            Err(e) => log::warn!(
                target: "cpathsea:: UNCAUGHT ERROR! Might be a bug",
                "{:?}", e
            ),
            Ok(_) => {}
        }
    }
}

pub(crate) fn load_files(cpse: &mut CPathSea, files: &[PathBuf]) -> io::Result<()> {
    for file in files {
        if cpse.debug.contains(DebugKinds::FOPEN) {
            log::debug!("reading {}", file.display());
        }
        let text = fs::read_to_string(file).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", file.display()))
        })?;
        let filename = crate::config::path_string(file)?;
        if let Some(writer) = &cpse.record_input {
            writer.write_str(&filename);
        }
        let mut local = Cnf::default();
        read_cnf(
            cpse,
            &mut local,
            &filename,
            text.trim_start_matches('\u{feff}')
                .lines()
                .enumerate()
                .map(|(idx, line)| (idx + 1, line.to_owned())),
        );
        for (key, value) in local.drain() {
            cpse.cnf.entry(key).or_insert(value);
        }
    }
    Ok(())
}

/// Owned version of [`CPathSea::cnf_get`]. For environment overrides and expansion
/// use [`crate::var_value`] instead.
pub fn cnf_get(cpse: &CPathSea, var: &str) -> Option<String> {
    cpse.cnf_get(var).map(str::to_owned)
}

impl CPathSea {
    /// Borrow a configuration value without substituting variables or `~`.
    ///
    /// Pass a bare key such as `TEXINPUTS`. Looks up `TEXINPUTS.<program>` first,
    /// then `TEXINPUTS`. Neither environment values nor [`Self::set_variable`]
    /// affect this result. Use [`Self::cnf_hash`] for an exact key without fallback,
    /// or [`Self::var_value`] for the effective value. No files are reread.
    pub fn cnf_get(&self, var: &str) -> Option<&str> {
        let qualified = format!("{var}.{}", self.program_name);
        self.cnf
            .get(&qualified)
            .or_else(|| self.cnf.get(var))
            .map(String::as_str)
    }

    /// Apply a `texmf.cnf`-style assignment to the instance, not to the raw configuration.
    ///
    /// `NAME[.program] = value` sets both `NAME` and `NAME_program`, using the current
    /// program if omitted. Success resets search caches; malformed lines are logged
    /// and ignored. Prefer [`Self::set_variable`] to set just one key directly.
    pub fn apply_cnf_line(&mut self, line: &str) {
        cnf_line_env_program_name(self, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_do_line() {
        let mut cpse = CPathSea::new_with_program("cpathsea");
        let cnf_hash = &mut Cnf::default();

        assert!(do_line(Either::Left(cnf_hash), "FOO1 = foo value % foo ").is_ok());
        assert!(do_line(Either::Left(cnf_hash), "FOO1.cpathsea = cpathsea foo% ").is_ok());
        assert!(do_line(Either::Left(cnf_hash), "FOO-2 = foo 2 value").is_ok());
        assert!(do_line(Either::Left(cnf_hash), "FOO-3 foo 3 value").is_ok());
        assert!(do_line(
            Either::Left(cnf_hash),
            "FOO-3.cpathsea cpathsea 3 # comment "
        )
        .is_ok());
        assert!(do_line(Either::Left(cnf_hash), "FOO-4.cpathsea cpathsea 4 ").is_ok());
        assert!(do_line(Either::Left(cnf_hash), "FOO 5 = \\a").is_ok()); // be careful
        assert!(do_line(
            Either::Right((&cpse.program_name, &mut cpse.variables)),
            "FOO_VAR = ENV VAR"
        )
        .is_ok());
        assert!(do_line(
            Either::Right((&cpse.program_name, &mut cpse.variables)),
            "FOO_VAR.kpathsea = ENV KPSE VAR"
        )
        .is_ok());

        assert!(do_line(Either::Left(cnf_hash), "ERR").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR.").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR= ").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR=%").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR.==").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR.$=a error").is_err());
        assert!(do_line(Either::Left(cnf_hash), "ERR.${a}=").is_err());

        assert_eq!(cnf_hash.len(), 7);

        macro_rules! assert_cnf_value {
            (env: $left:expr, $right:expr) => {
                assert_eq!(cpse.env($left), Some($right));
            };
            ($left:expr, $right:expr $(,)?) => {
                assert_eq!(cnf_hash.get($left), Some(&String::from($right)));
            };
        }
        assert_cnf_value!("FOO1", "foo value");
        assert_cnf_value!("FOO1.cpathsea", "cpathsea foo");
        assert_cnf_value!("FOO-2", "foo 2 value");
        assert_cnf_value!("FOO-3", "foo 3 value");
        assert_cnf_value!("FOO-3.cpathsea", "cpathsea 3");
        assert_cnf_value!("FOO-4.cpathsea", "cpathsea 4");
        assert_cnf_value!("FOO", "5 = \\a"); // !!
        assert_cnf_value!(env: "FOO_VAR", "ENV KPSE VAR"); // has been replaced!
        assert_cnf_value!(env: "FOO_VAR_cpathsea", "ENV VAR");
        assert_cnf_value!(env: "FOO_VAR_kpathsea", "ENV KPSE VAR");
    }

    #[test]
    fn test_read_cnf() {
        let cpse = &CPathSea::builder().standalone().build().unwrap();
        let cnf_hash = &mut Cnf::default();
        let lines = "
FOO1 = foo value % foo
FOO1.cpathsea = cpathsea foo%
FOO-2 = foo 2 value
FOO-3 foo 3 value
FOO-3.cpathsea cpathsea 3 # comment
FOO-4.cpathsea cpathsea 4\x20
FOO 5 = \\a
FOO_E\\ % warning
RR

FOO6 = 0,\\ % comment is allowed
1,\\
2,
FOO7 = 0,\\
1,\\
2,\\

FOO8 = 0,\\
1,\\
2,\\";

        read_cnf(
            cpse,
            cnf_hash,
            "<Not a file>",
            lines.lines().map(str::to_owned).enumerate(),
        );
        assert_eq!(cnf_hash.len(), 10);
        macro_rules! assert_cnf_value {
            ($left:expr, $right:expr $(,)?) => {
                assert_eq!(cnf_hash.get($left), Some(&String::from($right)));
            };
        }
        assert_cnf_value!("FOO1", "foo value");
        assert_cnf_value!("FOO1.cpathsea", "cpathsea foo");
        assert_cnf_value!("FOO-2", "foo 2 value");
        assert_cnf_value!("FOO-3", "foo 3 value");
        assert_cnf_value!("FOO-3.cpathsea", "cpathsea 3");
        assert_cnf_value!("FOO-4.cpathsea", "cpathsea 4");
        assert_cnf_value!("FOO", "5 = \\a"); // !!
        assert_cnf_value!("FOO6", "0,1,2,");
        assert_cnf_value!("FOO7", "0,1,2,");
        assert_cnf_value!("FOO8", "0,1,2,");
    }
}
