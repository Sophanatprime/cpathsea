use crate::dll;
use cpathsea::{
    kpsewhich::{find_format, output},
    CPathSea, FileFormat,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    error::Error,
    ffi::CString,
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::Path,
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Default, Serialize)]
struct Observed {
    first: Option<String>,
    all: Vec<String>,
    first_ns: u128,
    all_ns: u128,
}

#[derive(Default, Serialize)]
struct Stats {
    entries: usize,
    both_hit: usize,
    both_miss: usize,
    rust_only: usize,
    dll_only: usize,
    first_diff: usize,
    all_diff: usize,
    differences: usize,
    rust_first_ns: u128,
    dll_first_ns: u128,
    rust_all_ns: u128,
    dll_all_ns: u128,
}

impl Stats {
    fn add(&mut self, row: &Record<'_>) {
        let (rust, dll) = (row.rust, row.dll);
        self.entries += 1;
        match (rust.first.is_some(), dll.first.is_some()) {
            (true, true) => self.both_hit += 1,
            (false, false) => self.both_miss += 1,
            (true, false) => self.rust_only += 1,
            (false, true) => self.dll_only += 1,
        }
        self.first_diff += usize::from(!row.first_equal);
        self.all_diff += usize::from(!row.all_equal);
        self.differences += usize::from(row.differs());
        self.rust_first_ns += rust.first_ns;
        self.dll_first_ns += dll.first_ns;
        self.rust_all_ns += rust.all_ns;
        self.dll_all_ns += dll.all_ns;
    }
}

#[derive(Serialize)]
struct Record<'a> {
    line: usize,
    directory: &'a str,
    name: &'a str,
    rust_format: &'a str,
    dll_format: &'a str,
    first_equal: bool,
    all_equal: bool,
    rust: &'a Observed,
    dll: &'a Observed,
}

impl<'a> Record<'a> {
    fn new(
        line: usize,
        directory: &'a str,
        name: &'a str,
        rust_format: &'a str,
        dll_format: &'a str,
        rust: &'a Observed,
        dll: &'a Observed,
    ) -> Self {
        Self {
            line,
            directory,
            name,
            rust_format,
            dll_format,
            first_equal: rust.first == dll.first,
            all_equal: rust.all == dll.all,
            rust,
            dll,
        }
    }

    fn differs(&self) -> bool {
        !self.first_equal || !self.all_equal
    }
}

fn glyph(name: &str, format: FileFormat) -> (&str, Option<u32>) {
    if !matches!(
        format,
        FileFormat::Gf | FileFormat::Pk | FileFormat::AnyGlyph
    ) {
        return (name, None);
    }
    let (stem, suffix) = name.rsplit_once('.').unwrap_or((name, ""));
    let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
    (
        stem,
        Some(
            suffix[..digits]
                .parse()
                .ok()
                .filter(|dpi| *dpi != 0)
                .unwrap_or(600),
        ),
    )
}

fn observe_rust(tex: &CPathSea, name: &str, format: FileFormat, dpi: Option<u32>) -> Observed {
    let start = Instant::now();
    let first = if let Some(dpi) = dpi {
        tex.find_glyph(name, dpi, format)
            .and_then(|font| output(&font.path))
    } else {
        tex.find_file(name, format, false)
    };
    let first_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let all = if let Some(dpi) = dpi {
        tex.find_glyph(name, dpi, format)
            .and_then(|font| output(&font.path))
            .into_iter()
            .collect()
    } else {
        tex.find_file_generic(name, format, false, true).collect()
    };
    Observed {
        first,
        all,
        first_ns,
        all_ns: start.elapsed().as_nanos(),
    }
}

fn observe_dll(
    reference: &mut dll::Instance<'_>,
    name: &str,
    format: FileFormat,
    dpi: Option<u32>,
) -> Result<Observed> {
    let name = CString::new(name)?;
    let mut result = Observed::default();
    let mut invalid = None;
    for all in [false, true] {
        let start = Instant::now();
        reference.lookup(
            &name,
            format as i32,
            dpi,
            all,
            |path| match std::str::from_utf8(path) {
                Ok(text) if all => result.all.push(text.to_owned()),
                Ok(text) => result.first = Some(text.to_owned()),
                Err(error) => invalid = Some(error),
            },
        );
        let elapsed = start.elapsed().as_nanos();
        if all {
            result.all_ns = elapsed
        } else {
            result.first_ns = elapsed
        }
    }
    if let Some(error) = invalid {
        return Err(error.into());
    }
    Ok(result)
}

fn write_row(out: &mut impl Write, record: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, record)?;
    writeln!(out)
}

pub fn run(
    source: &Path,
    report: &Path,
    root: &Path,
    tex: &CPathSea,
    reference: &mut dll::Instance<'_>,
) -> Result<()> {
    let input = BufReader::new(File::open(source)?);
    fs::create_dir_all(report)?;
    let mut rows = BufWriter::new(File::create_new(report.join("rows.jsonl"))?);
    let mut differences = BufWriter::new(File::create_new(report.join("differences.jsonl"))?);
    let mut summary = BufWriter::new(File::create_new(report.join("summary.json"))?);
    let mut total = Stats::default();
    let mut formats = BTreeMap::new();
    let mut directory = String::new();
    let (mut lines, mut directories, mut blanks, mut comments) = (0usize, 0usize, 0usize, 0usize);
    let started = Instant::now();
    for raw in input.lines() {
        lines += 1;
        let raw = raw?;
        let name = if lines == 1 {
            raw.trim_start_matches('\u{feff}')
        } else {
            &raw
        };
        let kind = if name.is_empty() {
            blanks += 1;
            Some("blank")
        } else if let Some(dir) = name
            .strip_suffix(':')
            .filter(|dir| dir.starts_with("./") || Path::new(dir).is_absolute())
        {
            directories += 1;
            directory.clear();
            directory.push_str(dir);
            Some("directory")
        } else if directory.is_empty() && name.starts_with('%') {
            comments += 1;
            Some("comment")
        } else {
            None
        };
        if let Some(kind) = kind {
            write_row(
                &mut rows,
                &serde_json::json!({"line":lines,"kind":kind,"text":name}),
            )?;
            continue;
        }
        if directory.is_empty() {
            return Err(format!("line {lines}: entry before first directory").into());
        }
        let format = find_format(name, true).unwrap_or(FileFormat::TeX);
        let dll_format = if format == FileFormat::Woff {
            FileFormat::TeX
        } else {
            format
        };
        let (stem, dpi) = glyph(name, format);
        let rust_lookup = || observe_rust(tex, stem, format, dpi);
        let mut dll_lookup = || {
            observe_dll(reference, stem, dll_format, dpi)
                .map_err(|error| format!("line {lines} {name:?}: {error}"))
        };
        let (rust, dll) = if total.entries % 2 == 0 {
            (rust_lookup(), dll_lookup()?)
        } else {
            let dll = dll_lookup()?;
            (rust_lookup(), dll)
        };
        let (label, stats) = formats
            .entry(format as u8)
            .or_insert_with(|| (format!("{format:?}"), Stats::default()));
        let record = Record::new(
            lines,
            &directory,
            name,
            label,
            if format == dll_format { label } else { "TeX" },
            &rust,
            &dll,
        );
        write_row(&mut rows, &record)?;
        if record.differs() {
            write_row(&mut differences, &record)?;
        }
        total.add(&record);
        stats.add(&record);
        if total.entries % 10000 == 0 {
            rows.flush()?;
            differences.flush()?;
            eprintln!(
                "line {lines}: {} queries, {} differences, {:.1?}",
                total.entries,
                total.differences,
                started.elapsed()
            );
        }
    }
    rows.flush()?;
    differences.flush()?;
    let formats: BTreeMap<_, _> = formats.into_values().collect();
    let data = serde_json::json!({
        "root": root, "source": source, "configs": tex.config_files(),
        "parallel": tex.parallel_enabled(), "lines": lines, "directories": directories,
        "blanks": blanks, "comments": comments, "total": total, "formats": formats,
        "elapsed_ms": started.elapsed().as_millis()
    });
    serde_json::to_writer_pretty(&mut summary, &data)?;
    writeln!(summary)?;
    summary.flush()?;
    println!(
        "{lines} lines, {} entries, {} differences; report: {}",
        total.entries,
        total.differences,
        report.display()
    );
    if total.entries == 0 {
        return Err("no entries in ls-R".into());
    }
    if total.differences > 0 {
        return Err("lookup differences recorded".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_the_entire_sequence_without_sorting_or_deduplicating() {
        let rust = Observed {
            first: Some("a".into()),
            all: vec!["a".into(), "b".into(), "a".into()],
            ..Default::default()
        };
        let mut dll = Observed {
            first: Some("a".into()),
            all: vec!["a".into(), "a".into(), "b".into()],
            ..Default::default()
        };
        let mut stats = Stats::default();
        stats.add(&Record::new(1, "./", "name", "TeX", "TeX", &rust, &dll));
        assert_eq!(
            (stats.first_diff, stats.all_diff, stats.differences),
            (0, 1, 1)
        );
        dll.first = Some("A".into());
        dll.all.remove(1);
        stats.add(&Record::new(2, "./", "name", "TeX", "TeX", &rust, &dll));
        assert_eq!(
            (stats.first_diff, stats.all_diff, stats.differences),
            (1, 2, 2)
        );
    }

    #[test]
    fn bitmap_resolution_comes_from_the_suffix_or_default() {
        assert_eq!(glyph("cmr10.360pk", FileFormat::Pk), ("cmr10", Some(360)));
        assert_eq!(glyph("cmr10.gf", FileFormat::Gf), ("cmr10", Some(600)));
        assert_eq!(glyph("cmr10.tfm", FileFormat::Tfm), ("cmr10.tfm", None));
    }
}
