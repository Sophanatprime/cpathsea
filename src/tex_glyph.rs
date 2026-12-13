/* tex_glyph.rs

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

use crate::{
    expand::default_expand,
    fontmap::FontMap,
    path_search::{search, PathElement},
    tex_file::init_format,
    types::ENV_SEP,
    CPathSea, FileFormat,
};
use itertools::Itertools;
use std::path::PathBuf;

/// Which lookup stage produced a bitmap. No stage invokes a font generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphSource {
    /// Requested name at the requested resolution or within tolerance.
    Normal,
    /// Name from the font map at the requested resolution or within tolerance.
    Alias,
    /// A configured alternative resolution for the original or mapped name.
    FallbackResolution,
    /// Configured substitute font, possibly also at a fallback resolution.
    FallbackFont,
}

/// Existing bitmap returned by [`CPathSea::find_glyph`]. Fields describe the hit,
/// which can differ from the original request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphFile {
    /// Native path to the bitmap.
    pub path: PathBuf,
    /// Font stem used for the successful lookup.
    pub name: String,
    /// Matched resolution in dots per inch.
    pub dpi: u32,
    /// Concrete [`FileFormat::Pk`] or [`FileFormat::Gf`], never `AnyGlyph`.
    pub format: FileFormat,
    /// Stage that found this bitmap.
    pub source: GlyphSource,
}

pub(crate) fn sizes(cpse: &CPathSea, defaults: Vec<u32>) -> Vec<u32> {
    let prefix = cpse
        .program_prefix
        .clone()
        .unwrap_or_else(|| cpse.program_name.to_ascii_uppercase());
    let program_key = format!("{prefix}SIZES");
    let Some(value) = cpse.env(&program_key).or_else(|| cpse.env("TEXSIZES")) else {
        return defaults;
    };
    let fallback = defaults
        .iter()
        .map(u32::to_string)
        .join(&ENV_SEP.to_string());
    let list = default_expand(cpse, value, &fallback);
    let mut sizes = Vec::new();
    for size in PathElement::new(&list, false).filter_map(|part| part.trim().parse::<u32>().ok()) {
        if size > sizes.last().copied().unwrap_or(0) {
            sizes.push(size);
        }
    }
    sizes
}

fn nearby(dpi: u32) -> impl Iterator<Item = u32> {
    let tolerance = dpi / 500 + 1;
    let range = dpi.saturating_sub(tolerance)..=dpi.saturating_add(tolerance);
    std::iter::once(dpi).chain(range.filter(move |&size| size != dpi))
}

/// Whether the absolute DPI difference is at most `requested / 500 + 1`
/// (integer division). This tests a candidate; it does not adjust the DPI.
pub fn bitmap_tolerance(actual: u32, requested: u32) -> bool {
    actual.abs_diff(requested) <= requested / 500 + 1
}

/// Snap `dpi` to a rounded TeX half-magstep relative to `base` if within one
/// DPI. Return the original `dpi` otherwise. Does not search for a bitmap.
pub fn magstep_fix(dpi: u32, base: u32) -> u32 {
    for step in 0..40 {
        let mut factor = if step % 2 == 1 { 1.095445115 } else { 1.0 };
        let mut remaining = step / 2;
        while remaining > 4 {
            factor *= 2.0736;
            remaining -= 4;
        }
        for _ in 0..remaining {
            factor *= 1.2;
        }
        let size = if dpi < base {
            f64::from(base) / factor
        } else {
            f64::from(base) * factor
        };
        let actual = size.round() as u32;
        if actual.abs_diff(dpi) <= 1 && actual != 0 {
            return actual;
        }
        if (dpi < base && actual < dpi) || (dpi >= base && actual > dpi) {
            break;
        }
    }
    dpi
}

fn fallback_order(sizes: &[u32], dpi: u32) -> impl Iterator<Item = u32> + '_ {
    let split = sizes.partition_point(|&size| size < dpi);
    let mut lower = sizes[..split].iter().rev().copied().peekable();
    let mut upper = sizes[split..].iter().copied().peekable();
    let mut first = true;
    std::iter::from_fn(move || {
        let next = match (lower.peek(), upper.peek()) {
            (Some(&low), Some(&high))
                if dpi - low < high - dpi || (first && dpi - low == high - dpi) =>
            {
                lower.next()
            }
            (_, Some(_)) => upper.next(),
            _ => lower.next(),
        };
        first = false;
        next
    })
    .filter(move |&size| size != dpi)
}

impl CPathSea {
    /// Find an existing PK bitmap at the requested DPI, with glyph fallbacks.
    pub fn find_pk(&self, name: &str, dpi: u32) -> Option<GlyphFile> {
        self.find_glyph(name, dpi, FileFormat::Pk)
    }

    /// Find an existing GF bitmap at the requested DPI, with glyph fallbacks.
    pub fn find_gf(&self, name: &str, dpi: u32) -> Option<GlyphFile> {
        self.find_glyph(name, dpi, FileFormat::Gf)
    }

    /// Look up a bitmap by font stem and requested DPI, without generating files.
    /// Accepts [`FileFormat::Pk`], [`FileFormat::Gf`] or [`FileFormat::AnyGlyph`]
    /// (PK before GF at each resolution). Returns `None` for other formats.
    /// The result records the matched resolution, name and fallback source.
    pub fn find_glyph(&self, name: &str, dpi: u32, format: FileFormat) -> Option<GlyphFile> {
        if name.is_empty() {
            return None;
        }
        let formats: &[FileFormat] = match format {
            FileFormat::Pk => &[FileFormat::Pk],
            FileFormat::Gf => &[FileFormat::Gf],
            FileFormat::AnyGlyph => &[FileFormat::Pk, FileFormat::Gf],
            _ => return None,
        };
        let lookup = |font: &str, resolution: u32, source: GlyphSource| {
            nearby(resolution).find_map(|size| {
                formats.iter().find_map(|&kind| {
                    self.bitmap_path(font, size, kind).map(|path| GlyphFile {
                        path,
                        name: font.to_owned(),
                        dpi: size,
                        format: kind,
                        source,
                    })
                })
            })
        };
        if let Some(found) = lookup(name, dpi, GlyphSource::Normal) {
            return Some(found);
        }
        let maps = self.font_map.get_or_init(|| FontMap::load(self));
        let aliases = maps.aliases(name);
        for alias in aliases.clone() {
            if let Some(found) = lookup(&alias, dpi, GlyphSource::Alias) {
                return Some(found);
            }
        }
        let primary = aliases
            .into_iter()
            .next()
            .filter(|alias| maps.aliases(alias).next().is_none());
        let primary = primary.as_deref().unwrap_or(name);
        let fallback = |font: &str, source| {
            fallback_order(&self.fallback_resolutions, dpi)
                .find_map(|size| lookup(font, size, source))
        };
        fallback(primary, GlyphSource::FallbackResolution).or_else(|| {
            let font = self.fallback_font.as_deref()?;
            lookup(font, dpi, GlyphSource::FallbackFont)
                .or_else(|| fallback(font, GlyphSource::FallbackFont))
        })
    }

    fn bitmap_path(&self, name: &str, dpi: u32, format: FileFormat) -> Option<PathBuf> {
        let path = init_format(self, format);
        let suffix = if format == FileFormat::Pk { "pk" } else { "gf" };
        let candidates = [
            format!("{name}.{dpi}{suffix}"),
            format!("dpi{dpi}/{name}.{suffix}"),
            #[cfg(windows)]
            format!("{dpi}/{name}.{suffix}"),
        ];
        for must_exist in [false, true] {
            for candidate in &candidates {
                if let Some(found) =
                    search(self, path, std::iter::once(candidate), must_exist, false).next()
                {
                    return Some(found);
                }
            }
        }
        None
    }
}
