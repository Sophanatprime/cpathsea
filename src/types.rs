/* types.rs: basic types.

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

use std::{
    collections::HashMap,
    ffi::OsString,
    fmt::Debug,
    ops::{Deref, DerefMut},
    str::FromStr,
};

use bitflags::bitflags;
use parking_lot::Mutex;

pub use crate::db::{Db, DbAliases, DbDirectories, DbPaths};

pub const DIR_SEP: char = '/';
pub const ENV_SEP: char = ';';

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    EnvVarNotPresent(OsString),
    EnvVarNotUnicode(OsString),
    FromStr {
        target_type: &'static str,
        current_str: String,
    },
    CnfLine(String),
    Unknown(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::EnvVarNotPresent(var) => {
                write!(
                    f,
                    "Unable to find environment variable '{}'",
                    std::path::Path::new(var).display()
                )
            }
            Error::EnvVarNotUnicode(var) => write!(
                f,
                "The environment variable '{}' does not contain valid unicode data",
                std::path::Path::new(var).display()
            ),
            Error::FromStr {
                target_type,
                current_str,
            } => write!(
                f,
                "Fail to convert to type '{}' from '{}'",
                target_type, current_str
            ),
            Error::CnfLine(cause) => write!(f, "Cnf error: {}", cause),
            Error::Unknown(cause) => write!(f, "Unknown error: {}", cause),
        }
    }
}

impl std::error::Error for Error {}

pub struct File {
    inner: Mutex<Box<dyn std::io::Write + Send + Sync>>,
}

impl File {
    pub fn new<T: std::io::Write + Send + Sync + 'static>(writer: T) -> Self {
        File {
            inner: Mutex::new(Box::new(writer)),
        }
    }
    /// Record the value of `s`.
    pub fn write_str(&self, s: &str) {
        let mut lock = self.inner.lock();
        lock.write_all(s.as_bytes())
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    lock.write_all(s.as_bytes())
                } else {
                    Err(e)
                }
            })
            .inspect_err(|e| {
                log::error!(
                    target: "cpathsea::record",
                    "I cannot record {:?} cause {}", s, e.kind()
                )
            })
            .unwrap_or_default();
    }
    /// Flush the buffer, ensuring that all intermediately buffered contents reach their destination.
    pub fn flush(&self, s: &str) {
        let mut lock = self.inner.lock();
        lock.flush()
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    lock.flush()
                } else {
                    Err(e)
                }
            })
            .inspect_err(|e| {
                log::error!(
                    target: "cpathsea::record",
                    "I cannot record {:?} cause {}", s, e.kind()
                )
            })
            .unwrap_or_default();
    }
}

impl<T: std::io::Write + Sync + Send + 'static> From<T> for File {
    fn from(value: T) -> Self {
        File::new(value)
    }
}

pub type RecordInput = File;

#[derive(Debug, Default, Clone)]
pub struct Cnf(HashMap<String, String>);
impl Deref for Cnf {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for Cnf {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[non_exhaustive]
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFormat {
    /// `gf`. Generic font bitmap. Variable: `<program>FONTS`, `GFFONTS`, `GLYPHFONTS`, `TEXFONTS`. Suffix: `gf`.
    Gf,
    /// `pk`. Packed bitmap fonts. Variable: `<PROGRAM>FONTS` (program being `XDVI`, etc.), `PKFONTS`, `TEXPKS`, `GLYPHFONTS`, `TEXFONTS`. Suffix: `pk`. Dynamic creation program: `mktexpk`.
    Pk,
    AnyGlyph, // gf and pk
    /// `tfm`. TeX font metrics. Variable: `TFMFONTS`, `TEXFONTS`. Suffix: `.tfm`. Dynamic creation program: `mktextfm`.
    Tfm,
    /// `afm`. Adobe font metrics. Variable: `AFMFONTS`. Suffix: `.afm`.
    Afm,
    /// `base`. Metafont memory dump. Variable: `MFBASES`, `TEXMFINI`. Suffix: `.base`.
    Base,
    /// `bib`. BibTeX bibliography source. Variable: `BIBINPUTS`, `TEXBIB`. Suffix: `.bib`.
    Bib,
    /// `bst`. BibTeX style. Variable `BSTINPUTS`. Suffix: `.bst`.
    Bst,
    /// `cnf`. Runtime configuration files. Variable: `TEXMFCNF`. Suffix: `.cnf`.
    Cnf,
    /// `ls-R`. Filename databases. Variable: `TEXMFDBS`.
    Db,
    /// `fmt`. TeX memory dump. Variable: `TEXFORMATS`, `TEXMFINI`. Suffix: `.fmt`
    Fmt,
    /// `map`. Fontmaps. Variable `TEXFONTMAPS`. Suffix: `.map`.
    FontMap,
    /// `mem`. MetaPost memory dump. Variable: `MPMEMS`. Suffix: `.mem`.
    Mem,
    /// `mf`. Metafont source. Variable: `MFINPUTS`. Suffix: `.mf`. Dynamic creation program: `mktexmf`.
    Mf,
    /// `mfpool`. Metafont program strings. Variable: `MFPOOL`, `TEXMFINI`. Suffix: `.pool`.
    MfPool,
    /// `mft`. `MFT` style files. Variable: `MFTINPUTS`. Suffix: `.mft`.
    Mft,
    /// `mp`. MetaPost source. Variable: `MPINPUTS`. Suffix: `.mp`.
    Mp,
    /// `mppool`. MetaPost program strings. Variable: `MPPOOL`, `TEXMFINI`. Suffix: `.pool`.
    MpPool,
    /// MetaPost support. MetaPost support files, used by DMP. Variable: `MPSUPPORT`.
    MpSupport,
    /// `ocp`. Omega compiled process files. Variable `OCPINPUTS`. Suffix `.ocp`. Dynamic creation program: `MakeOmetaOCP`.
    Ocp,
    /// `ofm`. Omega font metrics. Variable: `OFMFONTS`, `TEXFONTS`. Suffix: `.ofm`, `.tfm`. Dynamic creation program: `MakeOmegaOFM`.
    Ofm,
    /// `opl`. Omega property lists. Variable: `OPLFONTS`, `TEXFONTS`. Suffix: `.opl`.
    Opl,
    /// `otp`. Omega translation process files. Variable: `OPTINPUTS`. Suffix: `.otp`.
    Otp,
    /// `ovf`. Omega virtual fonts. Variable: `OVFFONTS`, `TEXFONTS`. Suffix: `.ovf`.
    Ovf,
    /// `ovp`. Omega virtual property lists. Variable: `OVPFONTS`, `TEXFONTS`. Suffix: `.ovp`.
    Ovp,
    /// `graphics/figure`. Encapsulated PostScript figures. Variable: `TEXPICTS`, `TEXINPUTS`. Additional suffix: `.eps`, `.epsi`.
    Pict,
    /// `tex`. TeX source. Variable: `TEXINPUTS`. Suffix: `.tex`. additional suffix: none, because such a list cannot be complete. Dynamic creation program: `mktextex`.
    TeX,
    /// `TeX system documentation`. Documentation files fot TeX system. Variable: `TEXDOCS`.
    TeXDoc,
    /// `texpool`. TeX program strings. Variable: `TEXPOOL`, `TEXMFINI`. Suffix: `.pool`.
    TeXPool,
    /// `TeX system sources`. Source files for the TeX system. Variable: `TEXSOURCES`.
    TeXSource,
    /// `PostScript header`. Downloadable PostScript. Variable: `TEXPSHEADERS`, `PSHEADERS`. Additional suffix: `.pro`.
    TeXPsHeader,
    /// `Troff fonts`. Troff fonts, used by DMP. Variable: `TRFONTS`.
    TroffFont,
    /// `type1 fonts`. Type 1 PostScript outline fonts. Variable: `T1FONTS`, `T1INPUTS`, `TEXPSHEADERS`, `DVIPSHEADERS`. Suffix: `.pfa`, `.pfb`.
    Type1,
    /// `vf`. Virtual Fonts. Variable: `VFFONTS`, `TEXFONTS`. Suffix: `.vf`.
    Vf,
    /// `dvips config`. Dvips `config.*` files, such as `config.ps`. Variable: `TEXCONFIG`.
    DvipsConfig,
    /// `ist`. Makeindex style files. Variable: `TEXINDEXSTYLE`, `INDEXSTYLE`. Suffix: `.ist`.
    Ist,
    /// `truetype fonts`. TrueType outline fonts. Variable: `TTFONTS`. Suffix: `.ttf` and `.TTF`, `.ttc` and `.TTC`, `.dfont`.
    TrueType,
    /// `type42 fonts`. Type 42 PostScript outline fonts. Variable: `T42FONTS`.
    Type42,
    /// `web2c files`. Files specific to the web2c implementation. Variable: `WEB2C`.
    Web2C,
    ProgramText,
    ProgramBinary,
    /// `misc fonts`. Font-related files that don't fit the other categories. Variable: `MISCFONTS`.
    MiscFonts,
    /// `web`. WEB input files. Variable: `WEBINPUTS`. Suffix: `.web`, additional suffix: `.ch`.
    Web,
    /// `cweb`. CWEB input files. Variable: `CWEBINPUTS`. Suffix: `.w`, `.web`; additional suffix: `.ch`.
    Cweb,
    /// `enc files`. Encoding vectors. Variable: `ENCFONTS`. Suffix: `.enc`.
    Enc,
    /// `cmap`. Character map files. Variable: `CMAPFONTS`. Suffix: `.cmap`.
    Cmap,
    /// `subfont definition files`. Variable: `SFDFONTS`. Suffix: `.sfd`.
    Sfd,
    /// `opentype fonts`. OpenType fonts. Variable `OPENTYPEFONTS`.
    OpenType,
    /// `pdftex config`. PDFTeX-specific configuration files. Variable: `PDFTEXCONFIG`.
    PdftexConfig,
    /// `lig files`. Ligature definition files. Variable: `LIGFONTS`. Suffix: `.lig`.
    Lig,
    /// `texmfscripts`. Architecture-independent executables distributed in the texmf trees. Variable: `TEXMFSCRIPTS`.
    TexmfScripts,
    /// `lua`. Lua scripts. Variable: `LUAINPUTS`. Suffix: `.lua`, `.luatex`, `.luc`, `.luctex`, `.texlua`, `.texluc`, `.tlu`.
    Lua,
    /// `font feature files`. Primarily for OpenType font features. Variable: `FONTFEATURES`. Suffix: `.fea`.
    Fea,
    /// `font cid map`. CJK mapping. Variable: `FONTCIDMAPS`. Suffix: `.cid`.
    Cid,
    /// `mlbib`. MlBibTeX bibliography source. Variable: `MLBIBINPUTS`, `BIBINPUTS`, `TEXBIB`. Suffix: `.mlbib`.
    MlBib,
    /// `mlbst`. MlBibTeX style. Variable: `MLBSTINPUTS`, `BSTINPUTS`. Suffix: `.mlbst`, `.bst`.
    MlBst,
    /// `clua`. Dynamic library for Lua. Variable: `CLUAINPUTS`. Suffix: `.dll` and `.so`.
    Clua,
    /// `ris`. RIS bibliography files, primarily for Biber. Variable: `RISINPUTS`. Suffix: `.ris`.
    Ris,
    /// BibLaTeXML bibliography files for the Biber. Variable: `BLTXMLINPUTS`. Suffix: `.bltxml`.
    BltXml,
    /// `woff`, Web open font format. Variable: `WOFFFONTS`. Suffix: `.woff2`, `.woff`.
    Woff = 59,
}

impl FileFormat {
    pub const fn counts() -> usize {
        FileFormat::Woff as usize + 1
    }
}

bitflags! {
    #[derive(Debug, Default, Clone, Copy, PartialEq)]
    pub struct DebugKinds: u16 {
        /// Report `stat` calls.
        /// This is useful for verifying that your directory structure is not
        /// forcing Kpathsea/Cpathsea to do many additional file tests. If you
        /// are using an up-to-date `ls-R` database, this should produce no
        /// output unless a nonexistent file that must exist is searched for.
        const STAT = 1;
        /// Report lookups in all hash tables: `ls-R` and `aliases`; font aliases;
        /// and config file values. Useful when expected values are not being
        /// found, e.g., file searches are looking at the disk instead of using `ls-R`.
        const HASH = 2;
        /// Report file openings and closings. Especially useful when your
        /// system's file table is full, for seeing which files have been
        /// opened but never closed.
        const FOPEN = 4;
        /// Report general path information for each file type Kpathsea/Cpathsea
        /// is asked to search. This is useful when you are trying to track down
        /// how a particular path got defined -- from `texmf.cnf`, `config.ps`, an
        /// environment variable, the compile-time default, etc.
        const PATHS = 8;
        /// Report the directory list corresponding to each path element
        /// Kpathsea/Cpathsea searches. This is only relevant when Kpathsea
        /// searches the disk, since `ls-R` searches don't look through directory
        /// lists in this way.
        const EXPAND = 16;
        /// Report on each file search: the name of the file searched for,
        /// the path searched in, whether or not the file must exist (when
        /// drivers search for cmr10.vf, it need not exist), and whether or
        /// not we are collecting all occurrences of the file in the path
        /// (as with, e.g., `texmf.cnf` and `texfonts.map`), or just the first (as
        /// with most lookups). This can help you correlate what Kpathsea is
        /// doing with what is in your input file.
        const SEARCH = 32;
        /// Report the value of each variable Kpathsea looks up. This is useful
        /// for verifying that variables do indeed obtain their correct values.
        const VARS = 64;
        /// Activates debugging printout specific to `gsftopk` program.
        const GSFTOPK_DEBUG = 128;
        const _IMPOSSIBLE_1 = 256;
        /// If you use the optional mktex programs instead of the traditional
        /// shell scripts, this will report the name of the site file (`mktex.cnf`
        /// by default) which is read, directories created by `mktexdir`, the full
        /// path of the `ls-R` database built by `mktexlsr`, font map searches,
        /// `MT_FEATURES` in effect, parameters from `mktexnam`, filenames added
        /// by `mktexupd`, and some subsidiary commands run by the programs.
        const MAKETEX_DEBUG = 512;
        /// When the optional `mktex` programs are used, this will print additional
        /// debugging info from functions internal to these programs.
        const MAKETEX_FILE_DEBUG = 1024;
    }
}

impl FromStr for DebugKinds {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut result = DebugKinds::empty();

        for ele in s.split_terminator([';', ',', '|']).map(str::trim_ascii) {
            if let Ok(num) = u16::from_str(ele) {
                result |= DebugKinds::from_bits_truncate(num);
            } else if ele.starts_with("0b") || ele.starts_with("0B") {
                let num = u16::from_str_radix(&ele[2..], 2).map_err(|_| Error::FromStr {
                    target_type: "DebugKinds",
                    current_str: s.to_string(),
                })?;
                result |= DebugKinds::from_bits_truncate(num);
            } else if ele.starts_with("0x") || ele.starts_with("0X") {
                let num = u16::from_str_radix(&ele[2..], 16).map_err(|_| Error::FromStr {
                    target_type: "DebugKinds",
                    current_str: s.to_string(),
                })?;
                result |= DebugKinds::from_bits_truncate(num);
            } else {
                result |= match ele.to_ascii_uppercase().as_str() {
                    "CPSE_DEBUG_STAT" | "KPSE_DEBUG_STAT" | "STAT" => Ok(DebugKinds::STAT),
                    "CPSE_DEBUG_HASH" | "KPSE_DEBUG_HASH" | "HASH" => Ok(DebugKinds::HASH),
                    "CPSE_DEBUG_FOPEN" | "KPSE_DEBUG_FOPEN" | "FOPEN" => Ok(DebugKinds::FOPEN),
                    "CPSE_DEBUG_PATHS" | "KPSE_DEBUG_PATHS" | "PATHS" => Ok(DebugKinds::PATHS),
                    "CPSE_DEBUG_EXPAND" | "KPSE_DEBUG_EXPAND" | "EXPAND" => Ok(DebugKinds::EXPAND),
                    "CPSE_DEBUG_SEARCH" | "KPSE_DEBUG_SEARCH" | "SEARCH" => Ok(DebugKinds::SEARCH),
                    "CPSE_DEBUG_VARS" | "KPSE_DEBUG_VARS" | "VARS" => Ok(DebugKinds::VARS),
                    "GSFTOPK_DEBUG" | "GSFTOPK" => Ok(DebugKinds::GSFTOPK_DEBUG),
                    "MAKETEX_DEBUG" | "MAKETEX" => Ok(DebugKinds::MAKETEX_DEBUG),
                    "MAKETEX_FILE_DEBUG" | "MAKETEX_FILE" => Ok(DebugKinds::MAKETEX_FILE_DEBUG),
                    "" => Ok(DebugKinds::empty()),
                    _ => Err(Error::FromStr {
                        target_type: "DebugKinds",
                        current_str: s.to_string(),
                    }),
                }?;
            }
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_kinds_from() {
        assert_eq!(DebugKinds::from_str("HASH"), Ok(DebugKinds::HASH));
        assert_eq!(DebugKinds::from_str("FOPEN"), Ok(DebugKinds::FOPEN));
        assert_eq!(DebugKinds::from_str("PATHS"), Ok(DebugKinds::PATHS));
        assert_eq!(DebugKinds::from_str("EXPAND"), Ok(DebugKinds::EXPAND));
        assert_eq!(DebugKinds::from_str("SEARCH"), Ok(DebugKinds::SEARCH));
        assert_eq!(DebugKinds::from_str("VARS"), Ok(DebugKinds::VARS));
        assert_eq!(
            DebugKinds::from_str("GSFTOPK_DEBUG"),
            Ok(DebugKinds::GSFTOPK_DEBUG)
        );
        assert_eq!(
            DebugKinds::from_str("GSFTOPK"),
            Ok(DebugKinds::GSFTOPK_DEBUG)
        );
        assert_eq!(
            DebugKinds::from_str("MAKETEX_DEBUG"),
            Ok(DebugKinds::MAKETEX_DEBUG)
        );
        assert_eq!(
            DebugKinds::from_str("MAKETEX"),
            Ok(DebugKinds::MAKETEX_DEBUG)
        );
        assert_eq!(
            DebugKinds::from_str("MAKETEX_FILE_DEBUG"),
            Ok(DebugKinds::MAKETEX_FILE_DEBUG)
        );
        assert_eq!(DebugKinds::from_str("0"), Ok(DebugKinds::empty()));
        assert_eq!(DebugKinds::from_str("0b0"), Ok(DebugKinds::empty()));
        assert_eq!(DebugKinds::from_str("0X0"), Ok(DebugKinds::empty()));
        assert_eq!(
            DebugKinds::from_str("0b111"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
        assert_eq!(
            DebugKinds::from_str("stat | hash | fopen"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
        assert_eq!(
            DebugKinds::from_str("stat | 2 | 4"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
        assert_eq!(
            DebugKinds::from_str("stat,hash,fopen"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
        assert_eq!(
            DebugKinds::from_str("stat,2,4,"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
        assert_eq!(
            DebugKinds::from_str("stat;2;4;"),
            Ok(DebugKinds::STAT | DebugKinds::HASH | DebugKinds::FOPEN)
        );
    }
}
