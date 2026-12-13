/* fontmap.rs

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

use crate::{filename::key, path_search::search, tex_file::init_format, CPathSea, FileFormat};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct FontMap(HashMap<String, Vec<String>>);
impl FontMap {
    pub(crate) fn load(cpse: &CPathSea) -> Self {
        let path = init_format(cpse, FileFormat::FontMap);
        let mut map = Self::default();
        for file in search(cpse, path, std::iter::once("texfonts.map"), true, true) {
            map.parse(cpse, path, file, &mut Vec::new());
        }
        map
    }
    fn parse(&mut self, cpse: &CPathSea, path: &str, file: PathBuf, stack: &mut Vec<PathBuf>) {
        if stack.contains(&file) || stack.len() >= 64 {
            return;
        }
        let Ok(text) = fs::read_to_string(&file)
            .inspect_err(|error| log::warn!("{}: {error}", file.display()))
        else {
            return;
        };
        stack.push(file);
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line
                .split('%')
                .next()
                .unwrap_or_default()
                .split("@c")
                .next()
                .unwrap_or_default();
            let mut fields = line.split_ascii_whitespace();
            let (Some(real), Some(alias)) = (fields.next(), fields.next()) else {
                continue;
            };
            if real == "include" {
                if let Some(include) =
                    search(cpse, path, std::iter::once(alias), false, false).next()
                {
                    self.parse(cpse, path, include, stack);
                }
            } else {
                self.0
                    .entry(key(alias, cfg!(windows)).into_owned())
                    .or_default()
                    .push(real.to_owned());
            }
        }
        stack.pop();
    }
    pub(crate) fn aliases(&self, name: &str) -> impl Iterator<Item = String> + Clone + '_ {
        let normalized = key(name, cfg!(windows));
        let base = Path::new(normalized.as_ref());
        let suffix = base.extension().and_then(|ext| ext.to_str());
        let mappings = self.0.get(normalized.as_ref()).or_else(|| {
            let suffix = suffix?;
            self.0
                .get(&normalized[..normalized.len() - suffix.len() - 1])
        });
        let suffix = suffix.map(str::to_owned);
        mappings.into_iter().flatten().map(move |real| {
            if let Some(ext) = suffix
                .as_ref()
                .filter(|_| Path::new(real).extension().is_none())
            {
                format!("{real}.{ext}")
            } else {
                real.clone()
            }
        })
    }
}
