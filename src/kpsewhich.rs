/* kpsewhich.rs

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

use crate::{tex_file::spec, types::FileFormat, variable::environment, CPathSea};
use FileFormat::*;

pub use crate::path_search::{output, search_expanded_path};
pub use crate::security::kpsewhich_name_ok;

/// Built-in `(format, label, abbreviation)` entries in CLI matching order.
/// An empty abbreviation means the format has no short name in this table.
pub const FORMATS: &[(FileFormat, &str, &str)] = &[
    (Gf, "gf", ""),
    (Pk, "pk", ""),
    (AnyGlyph, "bitmap font", "bitmapfont"),
    (Tfm, "tfm", ""),
    (Afm, "afm", ""),
    (Base, "base", ""),
    (Bib, "bib", ""),
    (Bst, "bst", ""),
    (Cnf, "cnf", ""),
    (Db, "ls-R", ""),
    (Fmt, "fmt", ""),
    (FontMap, "map", ""),
    (Mem, "mem", ""),
    (Mf, "mf", ""),
    (MfPool, "mfpool", ""),
    (Mft, "mft", ""),
    (Mp, "mp", ""),
    (MpPool, "mppool", ""),
    (MpSupport, "MetaPost support", "mpsupport"),
    (Ocp, "ocp", ""),
    (Ofm, "ofm", ""),
    (Opl, "opl", ""),
    (Otp, "otp", ""),
    (Ovf, "ovf", ""),
    (Ovp, "ovp", ""),
    (Pict, "graphic/figure", ""),
    (TeX, "tex", ""),
    (TeXDoc, "TeX system documentation", "doc"),
    (TeXPool, "texpool", ""),
    (TeXSource, "TeX system sources", "source"),
    (TeXPsHeader, "PostScript header", "psheader"),
    (TroffFont, "Troff fonts", "trofffont"),
    (Type1, "type1 fonts", "type1"),
    (Vf, "vf", ""),
    (DvipsConfig, "dvips config", "dvipsconfig"),
    (Ist, "ist", ""),
    (TrueType, "truetype fonts", "truetype"),
    (Type42, "type42 fonts", "type42"),
    (Web2C, "web2c files", "web2c"),
    (ProgramText, "other text files", "othertext"),
    (ProgramBinary, "other binary files", "otherbin"),
    (MiscFonts, "misc fonts", "miscfont"),
    (Web, "web", ""),
    (Cweb, "cweb", ""),
    (Enc, "enc files", "enc"),
    (Cmap, "cmap files", "cmap"),
    (Sfd, "subfont definition files", "sfd"),
    (OpenType, "opentype fonts", "opentype"),
    (PdftexConfig, "pdftex config", "pdftexconfig"),
    (Lig, "lig files", "lig"),
    (TexmfScripts, "texmfscripts", ""),
    (Lua, "lua", ""),
    (Fea, "font feature files", "fea"),
    (Cid, "cid maps", "cidmap"),
    (MlBib, "mlbib", ""),
    (MlBst, "mlbst", ""),
    (Clua, "clua", ""),
    (Ris, "ris", ""),
    (BltXml, "bltxml", ""),
    (Woff, "woff", ""),
];

/// Match an exact, case-sensitive CLI abbreviation (including `pfb`, `otf`, `ttf`).
/// Use [`find_format`] for labels, suffixes and filenames.
pub fn format_abbr(name: &str) -> Option<FileFormat> {
    match name {
        "pfb" => Some(Type1),
        "otf" => Some(OpenType),
        "ttf" => Some(TrueType),
        _ => FORMATS
            .iter()
            .find_map(|&(format, _, abbr)| (!abbr.is_empty() && name == abbr).then_some(format)),
    }
}

/// Infer a built-in format without inspecting a file. With `filename = true`,
/// match the end of a filename; otherwise match a whole label, abbreviation
/// or suffix. Special names such as `texmf.cnf` take precedence in both modes.
/// Instance-specific suffix overrides are not consulted.
pub fn find_format(name: &str, filename: bool) -> Option<FileFormat> {
    let same = |left: &str, right: &str| {
        if cfg!(windows) {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    };
    for (special, format) in [
        ("config.ps", DvipsConfig),
        ("fmtutil.cnf", Web2C),
        ("glyphlist.txt", FontMap),
        ("mktex.cnf", Web2C),
        ("pdfglyphlist.txt", FontMap),
        ("pdftex.cfg", PdftexConfig),
        ("texglyphlist.txt", FontMap),
        ("texmf.cnf", Cnf),
        ("updmap.cfg", Web2C),
        ("XDvi", ProgramText),
    ] {
        if same(name, special) {
            return Some(format);
        }
    }
    if !filename {
        if let Some(format) = format_abbr(name) {
            return Some(format);
        }
    }
    FORMATS.iter().find_map(|&(format, label, _)| {
        let info = spec(format);
        let matches = (!filename && same(name, label))
            || info
                .suffixes
                .split_ascii_whitespace()
                .chain(info.alternate.split_ascii_whitespace())
                .any(|suffix| {
                    if filename {
                        name.get(name.len().saturating_sub(suffix.len())..)
                            .is_some_and(|tail| same(tail, suffix))
                    } else {
                        same(name, suffix)
                    }
                });
        matches.then_some(format)
    })
}

/// Render `--help-formats` for this instance, including raw paths and their sources.
/// To obtain an expanded search list use [`CPathSea::init_format`].
pub fn help_formats(cpse: &CPathSea) -> String {
    use std::fmt::Write;
    let mut result = String::new();
    for &(format, label, abbr) in FORMATS {
        let info = spec(format);
        result.push_str(label);
        if !abbr.is_empty() {
            write!(result, " ({abbr})").unwrap();
        }
        result.push(':');
        if format != AnyGlyph && !info.suffixes.is_empty() {
            write!(result, " {}", info.suffixes).unwrap();
        }
        if !info.alternate.is_empty() {
            write!(result, "  {}", info.alternate).unwrap();
        }
        let variables = cpse.init_format_return_varlist(format);
        writeln!(result, "  [variables: {variables}]").unwrap();
        let mut keys = variables.split_ascii_whitespace();
        let (source, raw) =
            if let Some(value) = keys.clone().find_map(|key| environment(cpse, key, true)) {
                ("environment", value)
            } else if let Some(value) = keys.find_map(|key| cpse.cnf_get(key)) {
                (
                    if format == Cnf {
                        "compile-time paths.h"
                    } else {
                        "texmf.cnf"
                    },
                    value.into(),
                )
            } else if matches!(format, ProgramText | ProgramBinary) {
                (
                    "compile-time paths.h",
                    format!(".;$TEXMF/{}//", cpse.program_name).into(),
                )
            } else {
                ("default", cpse.init_format(format).into())
            };
        writeln!(result, "  [original path (from {source}) = {raw}]").unwrap();
    }
    result
}
