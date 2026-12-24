mod options;

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use clap::ArgMatches;
use cpathsea::{
    cnf::cnf_line_env_program_name,
    expand::{brace_expand, path_expand},
    kpsewhich::{find_format, help_formats},
    path_search::{output, search_expanded_path},
    security::kpsewhich_name_ok,
    tex_file::init_format,
    types::DebugKinds,
    variable::{var_expand, var_value},
    CPathSea, FileFormat,
};
use either::Either;
use options::{last, values};
use std::{
    io::{self, BufRead, Write},
    process::ExitCode,
};

struct Lookup<'a> {
    cpse: &'a CPathSea,
    path: Option<String>,
    format: Option<FileFormat>,
    all: bool,
    must_exist: bool,
    dpi: u32,
    subdirs: Vec<String>,
}

impl Lookup<'_> {
    fn find<'a>(&'a self, name: &'a str) -> impl Iterator<Item = String> + 'a {
        if let Some(path) = &self.path {
            return Either::Left(search_expanded_path(
                self.cpse,
                path,
                name,
                self.must_exist || self.all,
                self.all,
            ));
        }
        let format = self
            .format
            .or_else(|| find_format(name, true))
            .unwrap_or(FileFormat::TeX);
        if matches!(
            format,
            FileFormat::Pk | FileFormat::Gf | FileFormat::AnyGlyph
        ) {
            if self.all {
                eprintln!("warning: cpsewhich: Ignoring --all for bitmap font: {name}");
            }
            let (font, suffix) = name
                .rsplit_once('.')
                .filter(|(_, tail)| !tail.contains(std::path::is_separator))
                .unwrap_or((name, ""));
            let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
            let dpi = suffix[..digits]
                .parse()
                .ok()
                .filter(|&value| value != 0)
                .unwrap_or(self.dpi);
            return Either::Right(Either::Left(
                self.cpse
                    .find_glyph(font, dpi, format)
                    .and_then(|glyph| output(&glyph.path))
                    .into_iter(),
            ));
        }
        Either::Right(Either::Right(self.cpse.find_file_generic(
            name,
            format,
            self.must_exist,
            self.all,
        )))
    }

    fn print(&self, name: &str, out: &mut impl Write) -> io::Result<usize> {
        let mut missing = 1;
        for path in self.find(name) {
            let dir = path
                .rsplit_once('/')
                .map_or("", |(dir, _)| dir.trim_end_matches('/'));
            let copies = if self.subdirs.is_empty() {
                1
            } else {
                self.subdirs
                    .iter()
                    .filter(|suffix| {
                        if cfg!(windows) {
                            dir.get(dir.len().saturating_sub(suffix.len())..)
                                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
                        } else {
                            dir.ends_with(suffix.as_str())
                        }
                    })
                    .count()
            };
            for _ in 0..copies {
                writeln!(out, "{path}")?;
                missing = 0;
            }
        }
        Ok(missing)
    }
}

fn run(args: ArgMatches) -> io::Result<u8> {
    let value = |key: &str| args.get_one::<String>(key).map(String::as_str);
    let actions = [
        "expand-var",
        "expand-braces",
        "expand-path",
        "show-path",
        "var-value",
        "var-brace-value",
        "safe-in-name",
        "safe-out-name",
        "safe-extended-in-name",
        "safe-extended-out-name",
        "files",
    ];
    if !args.get_flag("help-formats") && !actions.iter().any(|key| args.contains_id(key)) {
        eprintln!("Missing argument. Try `cpsewhich --help' for more information.");
        return Ok(1);
    }
    let dpi = value("dpi").map_or(600, |number| number.parse().unwrap_or(0));
    let debug = values(&args, "debug").fold(0, |mask, number| {
        mask | number.parse::<i32>().unwrap_or(0) as u16
    });
    let debug = DebugKinds::from_bits_retain(debug);
    env_logger::Builder::new()
        .format_timestamp(None)
        .filter_level(if debug.is_empty() {
            log::LevelFilter::Warn
        } else {
            log::LevelFilter::Debug
        })
        .init();
    let mut builder = CPathSea::builder()
        .parallel(!args.get_flag("no-parallel"))
        .program(value("progname").unwrap_or("kpsewhich"))
        .debug(debug)
        .bitmap_mode(value("mode").unwrap_or("/"))
        .variable("MAKETEX_BASE_DPI", dpi.to_string());
    if let Some(file) = args.get_one::<std::path::PathBuf>("first-cnf-file") {
        builder = builder.first_cnf_file(file);
    }
    if let Some(engine) = value("engine") {
        builder = builder.variable("engine", engine);
    }
    if let Some(key) = last(&args, &["casefold-search", "no-casefold-search"]) {
        builder = builder.variable(
            "texmf_casefold_search",
            if key == "casefold-search" { "1" } else { "0" },
        );
    }
    let mut cpse = builder.build()?;
    if cpse.config_files().is_empty() && std::env::var("KPATHSEA_WARNING").as_deref() != Ok("0") {
        eprintln!(
            "warning: cpsewhich: texmf.cnf not found; use --first-cnf-file or set TEXMFCNF or TEXMFROOT. Search path: {}",
            init_format(&cpse, FileFormat::Cnf)
        );
    }
    let mut out = io::stdout().lock();
    if args.get_flag("help-formats") {
        writeln!(out,"cpsewhich {}\n\nRecognized file format names, abbreviations and suffixes:\n{}\nTo see paths after expansion, use --show-path=FMT.",env!("CARGO_PKG_VERSION"),help_formats(&cpse))?;
        return Ok(0);
    }
    for line in values(&args, "cnf-line") {
        cnf_line_env_program_name(&mut cpse, line);
    }
    let format = last(&args, &["show-path", "format"])
        .and_then(value)
        .and_then(|name| {
            let resolved = find_format(name, false);
            if resolved.is_none() {
                eprintln!("warning: cpsewhich: Ignoring unknown file type `{name}'.");
            }
            resolved
        });
    let mut missing = 0usize;
    if let Some(text) = value("expand-var") {
        writeln!(out, "{}", var_expand(&cpse, text))?;
    }
    if let Some(text) = value("expand-braces") {
        writeln!(out, "{}", brace_expand(&cpse, text))?;
    }
    if let Some(text) = value("expand-path") {
        writeln!(out, "{}", path_expand(&cpse, text))?;
    }
    if let Some(name) = value("show-path") {
        if let Some(kind) = format {
            writeln!(out, "{}", init_format(&cpse, kind))?;
        } else {
            eprintln!("warning: cpsewhich: Unknown file type, cannot show path: {name}.");
        }
    }
    for key in ["var-value", "var-brace-value"] {
        if let Some(name) = value(key) {
            match var_value(&cpse, name) {
                Some(raw) if key == "var-brace-value" => {
                    writeln!(out, "{}", brace_expand(&cpse, &raw))?
                }
                Some(raw) => writeln!(out, "{raw}")?,
                None => {
                    missing += 1;
                    writeln!(out)?;
                }
            }
        }
    }
    for key in [
        "safe-in-name",
        "safe-out-name",
        "safe-extended-in-name",
        "safe-extended-out-name",
    ] {
        if let Some(name) = value(key) {
            missing += usize::from(!kpsewhich_name_ok(
                &cpse,
                name,
                key.ends_with("out-name"),
                key.contains("extended"),
            ));
        }
    }
    let subdirs: Vec<_> = values(&args, "subdir")
        .map(|dir| {
            let dir = dir.trim_end_matches(std::path::is_separator);
            if cfg!(windows) {
                dir.replace('\\', "/")
            } else {
                dir.to_owned()
            }
        })
        .collect();
    let must_exist = matches!(
        last(&args, &["must-exist", "mktex", "no-mktex"]),
        Some("must-exist" | "mktex")
    );
    if args.contains_id("mktex") {
        eprintln!(
            "warning: cpsewhich: automatic generation is disabled; searching existing files only."
        );
    }
    let lookup = Lookup {
        cpse: &cpse,
        path: value("path").map(|path| {
            #[cfg(windows)]
            let path = &path.replace('\\', "/");
            brace_expand(&cpse, path)
        }),
        format,
        all: args.get_flag("all") || !subdirs.is_empty(),
        must_exist,
        dpi,
        subdirs,
    };
    let mut files = values(&args, "files").peekable();
    while let Some(name) = files.next() {
        let status = lookup.print(name, &mut out)?;
        missing += status;
        if status != 0 && files.peek().is_some() {
            writeln!(out)?;
        }
    }
    if args.get_flag("interactive") {
        out.flush()?;
        for line in io::stdin().lock().lines() {
            let name = line?;
            if matches!(name.as_str(), "q" | "quit") {
                break;
            }
            missing += lookup.print(&name, &mut out)?;
            out.flush()?;
        }
    }
    Ok(u8::try_from(missing).unwrap_or(1))
}

fn main() -> ExitCode {
    let args = match options::parse() {
        Ok(args) => args,
        Err(error) => {
            let status = u8::from(error.use_stderr());
            let _ = error.print();
            return status.into();
        }
    };
    match run(args) {
        Ok(code) => code.into(),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cpsewhich: {error}");
            ExitCode::FAILURE
        }
    }
}
