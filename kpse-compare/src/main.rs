use clap::{arg, value_parser, Command};
use std::path::PathBuf;

mod cli;
#[cfg(all(windows, target_arch = "x86_64"))]
mod compare;
#[cfg(all(windows, target_arch = "x86_64"))]
mod corpus;
#[cfg(all(windows, target_arch = "x86_64"))]
mod dll;

fn main() -> Result<(), Box<dyn std::error::Error>> {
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
            arg!(--cli "Compare kpsewhich and cpsewhich without loading a DLL")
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
        .arg(arg!(--cpsewhich <FILE> "Test a local build instead of the installed cpsewhich")
            .requires("cli").value_parser(value_parser!(PathBuf)))
        .get_matches();
    let root = std::path::absolute(args.get_one::<PathBuf>("root").unwrap())?;
    if args.get_flag("cli") {
        return cli::run(
            &cpathsea_test_support::tex_live_bin(&root)?,
            args.get_one::<PathBuf>("cpsewhich").map(PathBuf::as_path),
            args.get_one::<PathBuf>("report").map(PathBuf::as_path),
            args.get_one::<String>("case").map(String::as_str),
        );
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    return compare::run(&args, root);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Err("DLL comparisons require x64 Windows; use --cli to compare executables".into())
}
