/* tex_file.rs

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

use crate::types::*;
use crate::CPathSea;
use itertools::Itertools;

use crate::{
    expand::{brace_expand, default_expand, expand},
    path_search::search_files,
    variable::{environment, var_value},
};
use std::path::PathBuf;

pub(crate) struct Spec {
    pub(crate) variables: &'static str,
    pub(crate) suffixes: &'static str,
    pub(crate) alternate: &'static str,
    only: bool,
}
pub(crate) fn spec(format: FileFormat) -> Spec {
    use FileFormat::*;
    let (variables, suffixes, alternate, only) = match format {
        Gf => ("GFFONTS GLYPHFONTS TEXFONTS", "gf", "", true),
        Pk => ("PKFONTS TEXPKS GLYPHFONTS TEXFONTS", "pk", "", true),
        AnyGlyph => ("GLYPHFONTS TEXFONTS", "gf pk", "", true),
        Tfm => ("TFMFONTS TEXFONTS", ".tfm", "", true),
        Afm => ("AFMFONTS TEXFONTS", ".afm", "", false),
        Base => ("MFBASES TEXMFINI", ".base", "", false),
        Bib => ("BIBINPUTS TEXBIB", ".bib", "", true),
        Bst => ("BSTINPUTS", ".bst", "", false),
        Cnf => ("TEXMFCNF", ".cnf", "", false),
        Db => ("TEXMFDBS", "ls-R ls-r", "", false),
        Fmt => ("TEXFORMATS TEXMFINI", ".fmt", "", false),
        FontMap => ("TEXFONTMAPS TEXFONTS", ".map", "", false),
        Mem => ("MPMEMS TEXMFINI", ".mem", "", false),
        Mf => ("MFINPUTS", ".mf", "", false),
        Mft => ("MFTINPUTS", ".mft", "", false),
        MfPool => ("MFPOOL TEXMFINI", ".pool", "", false),
        Mp => ("MPINPUTS", ".mp", "", false),
        MpPool => ("MPPOOL TEXMFINI", ".pool", "", false),
        MpSupport => ("MPSUPPORT", "", "", false),
        Ocp => ("OCPINPUTS", ".ocp", "", true),
        Ofm => ("OFMFONTS TEXFONTS", ".ofm .tfm", "", true),
        Opl => ("OPLFONTS TEXFONTS", ".opl", ".pl", true),
        Otp => ("OTPINPUTS", ".otp", "", true),
        Ovf => ("OVFFONTS TEXFONTS", ".ovf .vf", "", true),
        Ovp => ("OVPFONTS TEXFONTS", ".ovp", ".vpl", true),
        Pict => ("TEXPICTS TEXINPUTS", "", ".eps .epsi", false),
        TeX => (
            "TEXINPUTS",
            ".tex",
            ".sty .cls .fd .aux .bbl .def .clo .ldf",
            false,
        ),
        TeXDoc => ("TEXDOCS", "", "", false),
        TeXPool => ("TEXPOOL TEXMFINI", ".pool", "", false),
        TeXSource => ("TEXSOURCES", "", ".dtx .ins", false),
        TeXPsHeader => ("TEXPSHEADERS PSHEADERS", "", ".pro", false),
        TroffFont => ("TRFONTS", "", "", false),
        Type1 => (
            "T1FONTS T1INPUTS TEXFONTS TEXPSHEADERS PSHEADERS",
            ".pfa .pfb",
            "",
            false,
        ),
        Vf => ("VFFONTS TEXFONTS", ".vf", "", true),
        DvipsConfig => ("TEXCONFIG", "", "", false),
        Ist => ("TEXINDEXSTYLE INDEXSTYLE", ".ist", "", false),
        TrueType => ("TTFONTS TEXFONTS", ".ttf .ttc .TTF .TTC .dfont", "", false),
        Type42 => ("T42FONTS TEXFONTS", ".t42 .T42", "", false),
        Web2C => ("WEB2C", "", "", false),
        ProgramText | ProgramBinary => ("", "", "", false),
        MiscFonts => ("MISCFONTS TEXFONTS", "", "", false),
        Web => ("WEBINPUTS", ".web", ".ch", false),
        Cweb => ("CWEBINPUTS", ".w .web", ".ch", false),
        Enc => ("ENCFONTS TEXFONTS", ".enc", "", true),
        Cmap => ("CMAPFONTS TEXFONTS", "", "", false),
        Sfd => ("SFDFONTS TEXFONTS", ".sfd", "", true),
        OpenType => ("OPENTYPEFONTS TEXFONTS", ".otf .OTF", "", true),
        PdftexConfig => ("PDFTEXCONFIG", "", "", false),
        Lig => ("LIGFONTS TEXFONTS", ".lig", "", true),
        TexmfScripts => ("TEXMFSCRIPTS", "", "", false),
        Lua => (
            "LUAINPUTS",
            ".lua .luatex .luc .luctex .texlua .texluc .tlu",
            "",
            true,
        ),
        Fea => ("FONTFEATURES", ".fea", "", true),
        Cid => ("FONTCIDMAPS", ".cid .cidmap", "", true),
        MlBib => ("MLBIBINPUTS BIBINPUTS TEXBIB", ".mlbib .bib", "", true),
        MlBst => ("MLBSTINPUTS BSTINPUTS", ".mlbst .bst", "", true),
        Clua => ("CLUAINPUTS", ".dll .so", "", true),
        Ris => ("RISINPUTS", ".ris", "", true),
        BltXml => ("BLTXMLINPUTS", ".bltxml", "", true),
        Woff => ("WOFFFONTS", ".woff2 .woff", "", true),
    };
    Spec {
        variables,
        suffixes,
        alternate,
        only,
    }
}

impl CPathSea {
    /// Borrow the cached search list for a format, initializing it on first use.
    ///
    /// Combines defaults, configuration and overrides, then expands braces.
    /// Unlike [`Self::path_expand`], this does not enumerate directories. `//`
    /// remains intact; `!!` is removed for [`FileFormat::Db`]. [`FileFormat::Cnf`]
    /// gives the configuration search list, not the files actually read (see
    /// [`Self::config_files`]). Use [`Self::format_paths`] to iterate the list.
    pub fn init_format(&self, format: FileFormat) -> &str {
        init_format(self, format)
    }

    /// Iterate nonempty elements of [`Self::init_format`] in search order.
    /// Borrows the cached list without collecting or testing directories.
    pub fn format_paths(&self, format: FileFormat) -> crate::PathElement<'_> {
        format_paths(self, format)
    }

    /// Return the space-separated variable **names** for a format, not their
    /// values or directories. This does not initialize the format path.
    pub fn init_format_return_varlist(&self, format: FileFormat) -> String {
        init_format_return_varlist(self, format)
    }
}

/// Return variable names in lookup order. See [`CPathSea::init_format_return_varlist`].
pub fn init_format_return_varlist(cpse: &CPathSea, format: FileFormat) -> String {
    let mut variables = spec(format).variables.to_owned();
    if variables.is_empty() {
        variables = format!("{}INPUTS", cpse.program_name.to_ascii_uppercase());
    }
    variables
}

/// Borrow a format's search list, not its variable names. See [`CPathSea::init_format`].
pub fn init_format(cpse: &CPathSea, format: FileFormat) -> &str {
    if format == FileFormat::Cnf {
        return &cpse.cnf_path;
    }
    cpse.paths[format as usize].get_or_init(|| {
        let variables = spec(format).variables;
        let program_inputs;
        let variables = if variables.is_empty() {
            program_inputs = init_format_return_varlist(cpse, format);
            program_inputs.as_str()
        } else {
            variables
        };
        let vars = variables.split_ascii_whitespace();
        let config = vars.clone().find_map(|key| cpse.cnf_get(key));
        let env = vars.clone().find_map(|key| environment(cpse, key, true));
        let mut sep_buf = [0; 4];
        let sep = ENV_SEP.encode_utf8(&mut sep_buf);
        let mut path = if format == FileFormat::Db {
            cpse.roots.join(sep)
        } else if !cpse.roots.is_empty() {
            cpse.roots.iter().map(|root| format!("{root}//")).join(sep)
        } else if cpse.cnf_hash().contains_key("TEXMF") && format == FileFormat::Woff {
            ".;$TEXMF/fonts/woff//".into()
        } else if matches!(format, FileFormat::ProgramText | FileFormat::ProgramBinary)
            && cpse.cnf_hash().contains_key("TEXMF")
        {
            ".;$TEXMF/$progname//".into()
        } else {
            ".".into()
        };
        let prefix = || {
            cpse.program_prefix
                .as_deref()
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|| std::borrow::Cow::Owned(cpse.program_name.to_ascii_uppercase()))
        };
        let program_path = match format {
            FileFormat::Pk | FileFormat::Gf | FileFormat::AnyGlyph | FileFormat::Tfm => {
                cpse.env(&format!("{}FONTS", prefix()))
            }
            FileFormat::TeXPsHeader => cpse.env(&format!("{}HEADERS", prefix())),
            _ => None,
        };
        for value in [config, env.as_deref(), program_path].into_iter().flatten() {
            path = default_expand(cpse, value, &path).into_owned();
        }
        let path = crate::config::normalize_separators(path);
        let expanded = crate::config::normalize_separators(brace_expand(cpse, &path));
        if cpse.debug.contains(DebugKinds::PATHS) {
            log::debug!("{format:?} path: {expanded}");
        }
        if format == FileFormat::Db && expanded.contains("!!") {
            expanded.replace("!!", "")
        } else {
            expanded
        }
    })
}

/// Iterate borrowed search elements for a format. See [`CPathSea::format_paths`].
pub fn format_paths(cpse: &CPathSea, format: FileFormat) -> crate::path_search::PathElement<'_> {
    crate::path_search::PathElement::new(init_format(cpse, format), false)
}

pub(crate) fn flag(cpse: &CPathSea, key: &str) -> bool {
    var_value(cpse, key).is_some_and(|value| {
        matches!(
            value.as_bytes().first(),
            Some(b'1' | b'y' | b'Y' | b't' | b'T')
        )
    })
}

pub(crate) fn find<'a, const RESTORE_SPELLING: bool>(
    cpse: &'a CPathSea,
    name: &'a str,
    format: FileFormat,
    must_exist: bool,
    all: bool,
) -> impl Iterator<Item = PathBuf> + Send + 'a {
    use std::borrow::Cow;
    crate::path_search::lazy(move || {
        let path = init_format(cpse, format);
        let spec = spec(format);
        let name = expand(cpse, name);
        #[cfg(windows)]
        let name = if name.contains('\\') {
            Cow::Owned(name.replace('\\', "/"))
        } else {
            name
        };
        let suffixes = cpse.suffixes(format, false);
        let known = suffixes
            .clone()
            .chain(cpse.suffixes(format, true))
            .any(|suffix| {
                name.get(name.len().saturating_sub(suffix.len())..)
                    .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
            });
        let mapped = matches!(
            format,
            FileFormat::Tfm | FileFormat::Ofm | FileFormat::Gf | FileFormat::Pk
        );
        if known && !mapped {
            let retry = must_exist.then(|| name.clone());
            let mut hits = search_files::<RESTORE_SPELLING, _, _>(
                cpse,
                path,
                std::iter::once(name),
                false,
                all,
            )
            .peekable();
            if let Some(name) = retry {
                if hits.peek().is_none() {
                    hits = search_files::<RESTORE_SPELLING, _, _>(
                        cpse,
                        path,
                        std::iter::once(name),
                        true,
                        all,
                    )
                    .peekable();
                }
            }
            return either::Either::Left(hits);
        }
        let as_is = known || !spec.only;
        let first = as_is
            && !known
            && name
                .rsplit('/')
                .next()
                .is_some_and(|base| base.contains('.'))
            && !flag(cpse, "try_std_extension_first");
        let base = name.clone();
        let suffixed = (!known)
            .then_some(suffixes)
            .into_iter()
            .flatten()
            .map(move |suffix| Cow::Owned(format!("{base}{suffix}")));
        let targets = first
            .then(|| name.clone())
            .into_iter()
            .chain(suffixed.clone())
            .chain((as_is && !first).then(|| name.clone()));
        let initial = targets.flat_map(move |target| {
            let aliases = mapped.then(|| {
                cpse.font_map
                    .get_or_init(|| crate::fontmap::FontMap::load(cpse))
                    .aliases(&target)
            });
            std::iter::once(target).chain(aliases.into_iter().flatten().map(Cow::Owned))
        });
        let hits = search_files::<RESTORE_SPELLING, _, _>(cpse, path, initial, false, all);
        either::Either::Right(Box::new(crate::path_search::or_else_empty(
            hits,
            move || {
                must_exist
                    .then(|| {
                        let retry = if as_is {
                            either::Either::Left(std::iter::once(name))
                        } else {
                            either::Either::Right(suffixed)
                        };
                        search_files::<RESTORE_SPELLING, _, _>(cpse, path, retry, true, all)
                    })
                    .into_iter()
                    .flatten()
            },
        )))
    })
}

impl CPathSea {
    /// Replace the primary or alternate suffix list for one format on this instance.
    /// Include any leading dots. Primary suffixes are tried in order; alternate
    /// suffixes are recognized on input but never appended.
    pub fn set_suffixes(
        &mut self,
        format: FileFormat,
        alternate: bool,
        suffixes: impl IntoIterator<Item = impl Into<String>>,
    ) {
        self.suffixes.insert(
            (format as usize, alternate),
            suffixes.into_iter().map(Into::into).collect(),
        );
    }

    /// Iterate over the active primary or alternate suffixes in their configured order.
    pub fn suffixes(
        &self,
        format: FileFormat,
        alternate: bool,
    ) -> impl Iterator<Item = &str> + Clone {
        if let Some(custom) = self.suffixes.get(&(format as usize, alternate)) {
            either::Either::Left(custom.iter().map(String::as_str))
        } else {
            let info = spec(format);
            either::Either::Right(
                if alternate {
                    info.alternate
                } else {
                    info.suffixes
                }
                .split_ascii_whitespace(),
            )
        }
    }
}
