use crate::dll;
use clap::{arg, value_parser, Command};
use cpathsea::{init_format, CPathSea, FileFormat};
use std::{
    error::Error,
    ffi::{CStr, CString},
    hint::black_box,
    path::PathBuf,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn rust_visit(tex: &CPathSea, name: &str, all: bool, mut consume: impl FnMut(&[u8])) {
    if all {
        for path in tex.find_file_generic(name, FileFormat::TeX, false, true) {
            consume(path.as_bytes());
        }
    } else if let Some(path) = tex.find_file(name, FileFormat::TeX, false) {
        consume(path.as_bytes());
    }
}

fn check(
    tex: &CPathSea,
    reference: &mut dll::Instance<'_>,
    name: &CStr,
    all: bool,
    expected_hit: bool,
) -> Result<usize> {
    let mut rust = tex.find_file_generic(name.to_str()?, FileFormat::TeX, false, all);
    let mut count = 0;
    let mut difference = None;
    reference.visit(name, all, |path| {
        let actual = rust.next();
        if actual.as_deref().map(str::as_bytes) != Some(path) && difference.is_none() {
            difference = Some(format!(
                "result #{count}: Rust={actual:?}, DLL={:?}",
                String::from_utf8_lossy(path)
            ));
        }
        count += 1;
    });
    if let Some(error) = difference {
        return Err(format!("{name:?}: {error}").into());
    }
    if let Some(path) = rust.next() {
        return Err(format!("{name:?}: extra Rust result {path}").into());
    }
    if (count > 0) != expected_hit {
        return Err(format!("{name:?}: unexpected fixture (hits: {count})").into());
    }
    Ok(count)
}

fn consume(path: &[u8]) {
    black_box(path);
}

fn batch(iterations: u32, mut lookup: impl FnMut()) -> Duration {
    let start = Instant::now();
    for _ in 0..iterations {
        lookup();
    }
    start.elapsed()
}

fn median(samples: &mut [Duration], iterations: u32) -> f64 {
    samples.sort_unstable();
    let low = samples[(samples.len() - 1) / 2].as_secs_f64();
    let high = samples[samples.len() / 2].as_secs_f64();
    (low + high) * 500_000.0 / f64::from(iterations)
}

pub fn run() -> Result<()> {
    let args = Command::new("kpse-compare")
        .about("Compare the installed command-line tools or warm Rust and DLL lookups")
        .arg(
            arg!(--root <DIR> "Trusted TeX Live installation root")
                .required(true)
                .value_parser(value_parser!(PathBuf)),
        )
        .arg(
            arg!(--iterations <N> "Lookups per sample")
                .default_value("100")
                .value_parser(value_parser!(u32).range(1..)),
        )
        .arg(
            arg!(--rounds <N> "Alternating samples per implementation")
                .default_value("5")
                .value_parser(value_parser!(u32).range(1..=1000)),
        )
        .arg(
            arg!(--cli "Compare installed kpsewhich.exe and cpsewhich.exe")
                .group("report-mode")
                .conflicts_with_all(["iterations", "rounds", "db-only", "parallel", "ls-r"]),
        )
        .arg(arg!(--case <NAME> "Run only the named CLI scenario instead of all cases").requires("cli"))
        .arg(
            arg!(--"ls-r" <FILE> "Compare every entry in an ls-R corpus")
                .group("report-mode")
                .value_parser(value_parser!(PathBuf))
                .conflicts_with_all(["iterations", "rounds", "db-only"]),
        )
        .arg(
            arg!(--report <DIR> "Report directory (CLI: target/cli; ls-R: target/kpse-compare; no overwriting)")
                .value_parser(value_parser!(PathBuf))
                .requires("report-mode"),
        )
        .arg(arg!(--"db-only" "Restrict TEXINPUTS to !!$TEXMFDIST/tex//"))
        .arg(arg!(--parallel "Use ordered parallel search in cpathsea"))
        .get_matches();
    let root = std::path::absolute(args.get_one::<PathBuf>("root").unwrap())?;
    let bin = root.join("bin/windows");
    let exe = bin.join("kpsewhich.exe");
    if !exe.is_file() {
        return Err(format!("missing {}", exe.display()).into());
    }
    let output = args.get_one::<PathBuf>("report").map(PathBuf::as_path);
    if args.get_flag("cli") {
        return crate::cli::run(
            &bin,
            output,
            args.get_one::<String>("case").map(String::as_str),
        );
    }
    let exe = CString::new(
        exe.to_str()
            .filter(|text| text.is_ascii())
            .ok_or("DLL benchmark requires an ASCII installation path")?,
    )?;
    let iterations = args.get_one::<u32>("iterations").copied().unwrap();
    let rounds = args.get_one::<u32>("rounds").copied().unwrap();
    let db_only = args.get_flag("db-only");
    let inputs = db_only.then(|| CString::new("!!$TEXMFDIST/tex//").unwrap());
    let libraries = dll::Libraries::load(&bin)?;
    let api = libraries.api()?;
    let mut builder = CPathSea::builder()
        .program("kpsewhich")
        .tex_live(&root)
        .parallel(args.get_flag("parallel"));
    if let Some(value) = &inputs {
        builder = builder.variable("TEXINPUTS", value.to_str()?);
    }
    let start = Instant::now();
    let tex = builder.build()?;
    rust_visit(&tex, "color.sty", true, consume);
    let rust_cold = start.elapsed();
    let start = Instant::now();
    let mut reference = api.start(&exe, inputs.as_ref())?;
    reference.visit(c"color.sty", true, consume);
    let dll_cold = start.elapsed();
    for (format, code) in [(FileFormat::TeX, dll::TEX), (FileFormat::Db, dll::DB)] {
        let rust = init_format(&tex, format);
        let other = std::str::from_utf8(reference.path(code)?)?;
        if rust != other {
            return Err(format!("{format:?} path mismatch: Rust={rust:?}, DLL={other:?}").into());
        }
    }
    println!(
        "root={} parallel={}",
        root.display(),
        tex.parallel_enabled()
    );
    println!("setup + first color.sty/all (once): Rust={rust_cold:.2?} DLL={dll_cold:.2?}");
    if let Some(source) = args.get_one::<PathBuf>("ls-r") {
        let report = output.unwrap_or_else(|| std::path::Path::new("target/kpse-compare"));
        return crate::corpus::run(source, report, &root, &tex, &mut reference);
    }
    println!("db-only={db_only} rounds={rounds} iterations={iterations}");
    println!("warm median per lookup      hits     Rust/us      DLL/us   Rust/DLL");
    for (label, name, all, hit) in [
        ("color.sty/first", c"color.sty", false, true),
        ("color.sty/all", c"color.sty", true, true),
        ("plain.tex/first", c"plain.tex", false, true),
        ("missing/first", c"cpse-no-such-271828.tex", false, false),
    ] {
        let count = check(&tex, &mut reference, name, all, hit)?;
        let text = name.to_str()?;
        let mut rust_samples = Vec::with_capacity(rounds as usize);
        let mut dll_samples = Vec::with_capacity(rounds as usize);
        for round in 0..rounds {
            let mut rust = || {
                rust_samples.push(batch(iterations, || {
                    rust_visit(&tex, black_box(text), all, consume)
                }))
            };
            let mut dll = || {
                dll_samples.push(batch(iterations, || {
                    reference.visit(black_box(name), all, consume)
                }))
            };
            if round % 2 == 0 {
                rust();
                dll();
            } else {
                dll();
                rust();
            }
        }
        let rust = median(&mut rust_samples, iterations);
        let dll = median(&mut dll_samples, iterations);
        println!(
            "{label:<26} {count:>5} {rust:>11.2} {dll:>11.2} {:>9.2}x",
            rust / dll
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_is_per_call_in_microseconds() {
        let mut samples = [80, 1000, 40, 60].map(Duration::from_micros);
        assert!((median(&mut samples, 10) - 7.0).abs() < 1e-9);
        assert!((median(&mut samples[..3], 10) - 6.0).abs() < 1e-9);
    }
}
