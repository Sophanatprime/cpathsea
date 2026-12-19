/* security.rs: file security.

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

#![allow(non_upper_case_globals)]

use bitflags::bitflags;

bitflags! {
/// Security type flags for controlling file access permissions.
///
/// These flags can be combined to configure different security restrictions
/// when handling file operations.
    #[derive(Debug, PartialEq, Eq, Clone, Copy)]
    pub struct SecurityType: u8 {
        /// Allow any files.
        const UnRestricted = 0;
        /// Disallow hidden files (e.g., Unix-style `.gitignore`).
        const DisallowHidden = 0b000001;
        /// Restrict access to subdirectories of the current working directory
        /// (e.g., allows `./foo.txt` but blocks `./../foo.txt`).
        const Subdirectories = 0b000010;
        /// Absolute filename must refer to a file in (or in a subdirectory of) either
        /// the `TEXMF_OUTPUT_DIRECTORY` or the `TEXMFOUTPUT` variable.
        const Outputs = 0b000100;
        /// Extended mode for allowing additional directories.
        /// The values of `TEXMFVAR` and `TEXMFSYSVAR` are also checked for absolute filenames.
        const ExtendedVariables = 0b001000;
        /// Block executables and libraries.
        /// This includes executable files, dynamic libraries (`.so`/`.dll`), and static libraries (`.a`/`.lib`)
        const DisallowExecutables = 0b010000;
        /// Perform a disk access to verify.
        const CheckDisk = 0b100000;

        /// Perform a `UnRestricted` security.
        const Any = 0;
        /// Perform a `DisallowHidden` and `DisallowExecutables` security.
        const Restricted = 0b010001;
        /// Perform a security with all restrictions except `CheckDisk`.
        const Paranoid = 0b011111;
        /// Perform a `UnRestricted` security. Equals to `SecurityType::Any`.
        const Yes = SecurityType::UnRestricted.bits();
        /// Perform a `DisallowHidden` and `DisallowExecutables` security. Equals to `SecurityType::Restricted`.
        const No = SecurityType::Restricted.bits();
    }
}

impl Default for SecurityType {
    fn default() -> Self {
        SecurityType::Paranoid
    }
}

/// Explicit filename policy checks for [`CPathSea`]. Import this trait for
/// `in_name_ok` and `out_name_ok`. Checks do not open a file for the caller,
/// resolve symlinks or provide a sandbox. [`CPathSea::open_file`] does not
/// run them automatically.
pub trait FileSecurity {
    /// Check output against explicit flags instead of `openout_any`.
    fn out_name_ok_with_security(&self, fname: &str, security: SecurityType) -> bool;
    /// Check `openout_any`, logging rejection. See [`CPathSea::out_name_ok_silent`].
    fn out_name_ok(&self, fname: &str) -> bool;
    /// Check input against explicit flags instead of `openin_any`.
    fn in_name_ok_with_security(&self, fname: &str, security: SecurityType) -> bool;
    /// Check `openin_any`, logging rejection. See [`CPathSea::in_name_ok_silent`].
    fn in_name_ok(&self, fname: &str) -> bool;
}

use crate::{expand::expand, variable::var_value, CPathSea};
use std::path::{Component, Path};

fn mode(cpse: &CPathSea, variable: &str, default: SecurityType) -> SecurityType {
    match var_value(cpse, variable)
        .as_deref()
        .and_then(|value| value.as_bytes().first())
    {
        Some(b'a' | b'y' | b'1') => SecurityType::Any,
        Some(b'r' | b'n' | b'0') => SecurityType::Restricted,
        Some(_) => SecurityType::Paranoid - SecurityType::ExtendedVariables,
        None => default,
    }
}

fn check(cpse: &CPathSea, name: &str, security: SecurityType, output: bool) -> bool {
    if name.is_empty() || name.contains('\0') {
        return false;
    }
    if security.is_empty() {
        return true;
    }
    let expanded = expand(cpse, name);
    let path = Path::new(expanded.as_ref());
    if path.file_name().is_none() {
        return false;
    }
    if security.contains(SecurityType::Subdirectories)
        && path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return false;
    }
    let extended = security.contains(SecurityType::ExtendedVariables);
    if security.contains(SecurityType::DisallowHidden)
        && !(extended && path.is_absolute())
        && path.components()
            .any(|part| matches!(
                part,
                Component::Normal(value) if value.as_encoded_bytes().starts_with(b".") && value != ".tex")
            )
    {
        return false;
    }
    if output && security.contains(SecurityType::DisallowExecutables) {
        let basename = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .trim_end_matches(['.', ' ', '\t']);
        let suffix = Path::new(basename)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(
            suffix.as_str(),
            "exe" | "dll" | "com" | "bat" | "cmd" | "so" | "a" | "lib" | "dylib"
        ) || cpse.env("PATHEXT").is_some_and(|list| {
            list.split(';').any(|extension| {
                extension
                    .trim_start_matches('.')
                    .eq_ignore_ascii_case(&suffix)
            })
        }) {
            return false;
        }
    }
    if security.contains(SecurityType::Outputs)
        && (path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))))
    {
        if !path.is_absolute() {
            return false;
        }
        let allowed = [
            "TEXMF_OUTPUT_DIRECTORY",
            "TEXMFOUTPUT",
            "TEXMFVAR",
            "TEXMFSYSVAR",
        ];
        if !allowed
            .iter()
            .take(if extended { 4 } else { 2 })
            .filter_map(|key| {
                if *key == "TEXMF_OUTPUT_DIRECTORY" {
                    cpse.env(key).map(str::to_owned)
                } else {
                    var_value(cpse, key)
                }
            })
            .any(|root| Path::new(&root).is_absolute() && path.starts_with(root))
        {
            return false;
        }
    }
    if security.contains(SecurityType::CheckDisk) {
        if output {
            return path
                .parent()
                .is_some_and(|dir| dir.as_os_str().is_empty() || dir.is_dir())
                && !path.is_dir();
        }
        return path.is_file() && std::fs::File::open(path).is_ok();
    }
    true
}

impl CPathSea {
    fn name_allowed(&self, name: &str, output: bool, extended: bool, silent: bool) -> bool {
        let mut policy = if output {
            mode(
                self,
                "openout_any",
                SecurityType::Paranoid - SecurityType::ExtendedVariables,
            )
        } else {
            mode(self, "openin_any", SecurityType::Any)
        };
        if extended && policy.contains(SecurityType::Outputs) {
            policy.insert(SecurityType::ExtendedVariables);
        }
        let accepted = check(self, name, policy, output);
        if !silent && !accepted {
            log::warn!("{}: file name not allowed: {name}", self.program_name());
        }
        accepted
    }

    /// Check the input name policy without logging a rejection.
    pub fn in_name_ok_silent(&self, name: &str) -> bool {
        self.name_allowed(name, false, false, true)
    }

    /// Check the output name policy without logging a rejection.
    pub fn out_name_ok_silent(&self, name: &str) -> bool {
        self.name_allowed(name, true, false, true)
    }

    /// Check input policy with the additional `TEXMFVAR` and `TEXMFSYSVAR` roots.
    pub fn in_name_ok_extended(&self, name: &str) -> bool {
        self.name_allowed(name, false, true, false)
    }

    /// Check output policy with the additional `TEXMFVAR` and `TEXMFSYSVAR` roots.
    pub fn out_name_ok_extended(&self, name: &str) -> bool {
        self.name_allowed(name, true, true, false)
    }

    /// Like [`Self::in_name_ok_extended`], without logging a rejection.
    pub fn in_name_ok_silent_extended(&self, name: &str) -> bool {
        self.name_allowed(name, false, true, true)
    }

    /// Like [`Self::out_name_ok_extended`], without logging a rejection.
    pub fn out_name_ok_silent_extended(&self, name: &str) -> bool {
        self.name_allowed(name, true, true, true)
    }
}

impl FileSecurity for CPathSea {
    fn in_name_ok_with_security(&self, name: &str, security: SecurityType) -> bool {
        check(self, name, security, false)
    }
    fn out_name_ok_with_security(&self, name: &str, security: SecurityType) -> bool {
        check(self, name, security, true)
    }
    fn in_name_ok(&self, name: &str) -> bool {
        self.name_allowed(name, false, false, false)
    }
    fn out_name_ok(&self, name: &str) -> bool {
        self.name_allowed(name, true, false, false)
    }
}

/// Reproduce CLI name checks, **not** the library's [`FileSecurity`] policy.
/// Input names (`output = false`) always pass. For output, `extended` also
/// allows the variable trees where applicable. Windows uses CLI extension rules.
pub fn kpsewhich_name_ok(cpse: &CPathSea, name: &str, output: bool, extended: bool) -> bool {
    if !output {
        return true;
    }
    let mut policy = mode(
        cpse,
        "openout_any",
        SecurityType::Paranoid - SecurityType::ExtendedVariables,
    );
    if cfg!(windows) {
        policy.remove(SecurityType::DisallowHidden | SecurityType::DisallowExecutables);
        if policy.contains(SecurityType::Outputs) {
            let base = name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .trim_end_matches(['.', ' ', '\t']);
            if let Some((_, extension)) = base.rsplit_once('.') {
                let forbidden = cpse.env("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD");
                if extension.eq_ignore_ascii_case("dll")
                    || forbidden
                        .split(';')
                        .any(|item| item.trim_start_matches('.').eq_ignore_ascii_case(extension))
                {
                    return false;
                }
            }
        }
    } else {
        policy.remove(SecurityType::DisallowExecutables);
    }
    if extended && policy.contains(SecurityType::Outputs) {
        policy.insert(SecurityType::ExtendedVariables);
    }
    check(cpse, name, policy, output)
}
