use clap::{Arg, ArgAction, ArgMatches, Command};
use std::{env, ffi::OsString};

const FLAGS: &[(&str, &str)] = &[
    ("all", "Print all matches, except for bitmap fonts"),
    (
        "casefold-search",
        "Enable case-insensitive fallback on Unix",
    ),
    (
        "no-casefold-search",
        "Disable case-insensitive fallback on Unix",
    ),
    (
        "help-formats",
        "Show format names, suffixes, variables and raw paths",
    ),
    (
        "interactive",
        "Continue reading filenames from stdin until q, quit or EOF",
    ),
    (
        "must-exist",
        "Search disk when the filename database misses",
    ),
    (
        "no-parallel",
        "Build ls-R indexes serially (cpsewhich only)",
    ),
];
const VALUES: &[(&str, &str, &str)] = &[
    (
        "cnf-line",
        "LINE",
        "Apply a configuration line (repeatable)",
    ),
    ("debug", "MASK", "Combine numeric debugging flags"),
    ("dpi", "DPI", "Set the bitmap resolution [default: 600]"),
    (
        "engine",
        "NAME",
        "Set the engine used in format paths; / matches all engines",
    ),
    (
        "expand-braces",
        "STRING",
        "Expand variables, braces and tildes",
    ),
    (
        "expand-path",
        "STRING",
        "Expand the path to existing directories",
    ),
    ("expand-var", "STRING", "Expand variables in STRING"),
    (
        "first-cnf-file",
        "FILE",
        "Read FILE first, then load texmf.cnf files from its TEXMFCNF",
    ),
    (
        "format",
        "TYPE",
        "Use this file format instead of guessing from the filename",
    ),
    (
        "mktex",
        "FMT",
        "Enable disk fallback for mktex requests; no generators are run",
    ),
    ("no-mktex", "FMT", "Disable mktex and reset --must-exist"),
    ("mode", "NAME", "Set the bitmap device name ($MAKETEX_MODE)"),
    (
        "path",
        "PATH",
        "Search this path directly without appending suffixes",
    ),
    (
        "progname",
        "NAME",
        "Use program-specific configuration [default: kpsewhich]",
    ),
    (
        "safe-in-name",
        "NAME",
        "Test input name policy; report by exit status only",
    ),
    (
        "safe-out-name",
        "NAME",
        "Test output name policy; report by exit status only",
    ),
    (
        "safe-extended-in-name",
        "NAME",
        "Test input policy including TEXMFVAR and TEXMFSYSVAR",
    ),
    (
        "safe-extended-out-name",
        "NAME",
        "Test output policy including TEXMFVAR and TEXMFSYSVAR",
    ),
    ("show-path", "TYPE", "Print the search path for TYPE"),
    (
        "subdir",
        "DIR",
        "Filter all matches by directory suffix (repeatable)",
    ),
    (
        "var-brace-value",
        "VAR",
        "Print the brace-expanded variable value",
    ),
    ("var-value", "VAR", "Print the expanded variable value"),
];

pub fn parse() -> Result<ArgMatches, clap::Error> {
    let mut command=Command::new("cpsewhich").version(env!("CARGO_PKG_VERSION"))
        .about("Look up TeX files and expand search paths using cpathsea")
        .after_help("The exit status counts missing files, undefined variables and rejected names. Use --help-formats to list file types.")
        .args_override_self(true).infer_long_args(true)
        .arg(Arg::new("files").value_name("FILENAME").action(ArgAction::Append));
    for &(name, help) in FLAGS {
        command = command.arg(
            Arg::new(name)
                .long(name)
                .action(ArgAction::SetTrue)
                .help(help),
        );
    }
    for &(name, value, help) in VALUES {
        let mut arg = Arg::new(name)
            .long(name)
            .value_name(value)
            .help(help)
            .allow_hyphen_values(true);
        if matches!(name, "cnf-line" | "subdir" | "debug" | "mktex" | "no-mktex") {
            arg = arg.action(ArgAction::Append);
        }
        if name == "first-cnf-file" {
            arg = arg
                .value_parser(clap::value_parser!(std::path::PathBuf))
                .allow_hyphen_values(false);
        }
        if name == "dpi" {
            arg = arg.short('D').alias("D");
        }
        if name == "path" {
            arg = arg.conflicts_with_all(["format", "show-path"]);
        }
        if name.starts_with("safe-") || matches!(name, "format" | "var-value" | "var-brace-value") {
            arg = arg.value_parser(clap::builder::NonEmptyStringValueParser::new());
        }
        command = command.arg(arg);
    }
    let mut literal = false;
    let mut argument = false;
    let args = env::args_os().enumerate().map(|(index, arg)| {
        if index == 0 || literal || std::mem::take(&mut argument) {
            return arg;
        }
        if arg == "--" {
            literal = true;
            return arg;
        }
        let Some(text) = arg.to_str() else {
            return arg;
        };
        let Some(option) = text.strip_prefix('-') else {
            return arg;
        };
        let name = option
            .trim_start_matches('-')
            .split('=')
            .next()
            .unwrap_or_default();
        let value_option = VALUES.iter().any(|&(key, _, _)| key == name) || name == "D";
        argument = value_option && !text.contains('=');
        if !option.starts_with('-')
            && (value_option
                || FLAGS.iter().any(|&(key, _)| key == name)
                || matches!(name, "help" | "version"))
        {
            OsString::from(format!("-{text}"))
        } else {
            arg
        }
    });
    command.try_get_matches_from(args)
}

pub fn last<'a>(args: &ArgMatches, keys: &[&'a str]) -> Option<&'a str> {
    keys.iter()
        .copied()
        .filter(|key| args.value_source(key) == Some(clap::parser::ValueSource::CommandLine))
        .max_by_key(|key| {
            args.indices_of(key)
                .and_then(|mut indices| indices.next_back())
        })
}

pub fn values<'a>(args: &'a ArgMatches, key: &str) -> impl Iterator<Item = &'a str> {
    args.get_many::<String>(key)
        .into_iter()
        .flatten()
        .map(String::as_str)
}
