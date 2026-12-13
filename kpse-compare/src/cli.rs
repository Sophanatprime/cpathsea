use serde::Serialize;
use std::{
    env,
    error::Error,
    ffi::OsStr,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Serialize)]
struct Case {
    name: &'static str,
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    stdin: &'static str,
    status: i32,
    diagnostic: &'static str,
}

const fn case(name: &'static str, args: &'static [&'static str], status: i32) -> Case {
    Case {
        name,
        args,
        status,
        env: &[],
        stdin: "",
        diagnostic: "",
    }
}

#[cfg(windows)]
macro_rules! paths {
    ($first:literal $(, $next:literal)+) => { concat!($first, $(";", $next),+) };
}
#[cfg(not(windows))]
macro_rules! paths {
    ($first:literal $(, $next:literal)+) => { concat!($first, $(":", $next),+) };
}

#[cfg(windows)]
macro_rules! var_dir {
    () => {
        "C:/cpse-var"
    };
}
#[cfg(not(windows))]
macro_rules! var_dir {
    () => {
        "/cpse-var"
    };
}

const PROBE_PATH: &str = paths!("./index/sub", "!!./locked", "tree/red/leaf");
const INDEX: &[(&str, &str)] = &[("TEXMFDBS", "./index"), ("TEXINPUTS", PROBE_PATH)];

const INDEX_PROBES: &[&str] = &["--all", "known.tex", "inside.tex", "absent.tex"];

const CASES: &[Case] = &[
    case("help", &["--help"], 0),
    case("version", &["--version"], 0),
    case("formats", &["--help-formats"], 0),
    case(
        "installed",
        &[
            "--expand-var=$TEXMFROOT|$SELFAUTOLOC",
            "color.sty",
            "plain",
            "cmr10.tfm",
            "lmroman10-regular.otf",
            "config.ps",
            "fmtutil.cnf",
            "texmf.cnf",
        ],
        0,
    ),
    case(
        "all",
        &[
            "color.sty",
            "--all",
            "cpse-absent-314159.tex",
            "texmf.cnf",
            "hyphen.cfg",
            "cpse-absent-314159.tfm",
        ],
        2,
    ),
    Case {
        diagnostic: "unrecognized variable",
        ..case(
            "nested",
            &[
                "--var-brace-value=CP_LIST",
                "--var-value=CP_LIST",
                "--expand-var=obsolete",
                "--cnf-line=CP_LEAF=old",
                "--cnf-line=CP_LEAF={one,t{wo,hree}}",
                "--cnf-line=CP_BRANCH=${CP_LEAF}/{a,b}",
                paths!("--cnf-line=CP_LIST=.", "~", "$CP_BRANCH"),
                paths!("--expand-path=tree/{red,{blue,missing}}//leaf", "absent"),
                paths!("--expand-braces=!!~/dir", "{a,b}{1,{2,3}}", "${CP_BRANCH}/{,x}", "a", "", "b", ""),
                "--expand-var=$CP_BRANCH|${CP_LEAF}tail|$CP_UNDEFINED_314159|${CP_UNDEFINED_314159}|$$",
            ],
            0,
        )
    },
    Case {
        env: &[("TEXINPUTS", paths!("tree/red", "", "tree/blue"))],
        ..case(
            "default-middle",
            &[
                "--progname=latex",
                "--expand-path=$TEXINPUTS",
                "--show-path=.tex",
                "--var-value=TEXINPUTS",
                "article.cls",
            ],
            0,
        )
    },
    Case {
        env: &[("TTFONTS", paths!("tree/red", ""))],
        ..case(
            "default-tail",
            &[
                "--expand-path=$TTFONTS",
                "--show-path=.ttf",
                "--var-value=TTFONTS",
            ],
            0,
        )
    },
    Case {
        env: &[("OPENTYPEFONTS", paths!("", "tree/blue"))],
        ..case("default-head", &["--expand-path=$OPENTYPEFONTS", "--show-path=.otf"], 0)
    },
    case(
        "program",
        &[
            "--progname=latex",
            "--engine=pdftex",
            "--show-path=fmt",
            "--cnf-line=CP_MODE=generic",
            "--cnf-line=CP_MODE.latex=specific",
            "--casefold-search",
            "--var-value=CP_MODE",
            "--expand-var=$progname/$engine/$texmf_casefold_search",
        ],
        0,
    ),
    Case {
        env: &[("TEXINPUTS", "tree/{red,blue}//leaf")],
        ..case(
            "suffix-case",
            &[
                "--casefold-search",
                "--no-casefold-search",
                "--var-value=texmf_casefold_search",
                "--format=tex",
                "sample",
                "mIXed.tEx",
                "./TrEe/../tree/red/leaf/SAMPLE.TEX",
            ],
            0,
        )
    },
    Case {
        stdin: "Mixed.tex\nabsent.tex\nquit\nsample.tex\n",
        ..case(
            "interactive",
            &[
                "--path=tree/red/leaf",
                "--interactive",
                "sample",
                "sample.tex",
                "absent.tex",
            ],
            3,
        )
    },
    case(
        "subdir",
        &[
            "--path=tree/{red,blue,green}//",
            "--subdir=/leaf/",
            "--subdir=/shelf",
            "sample.tex",
        ],
        0,
    ),
    case(
        "expand-depth",
        &[paths!("--expand-path=tree/red//leaf", "tree/blue//leaf", "depth//leaf")],
        0,
    ),
    case(
        "expand-control",
        &[paths!("--expand-path=tree/blue//", "tree/blue/deep//leaf", "tree/blue//absent")],
        0,
    ),
    case(
        "recursive-path",
        &["--path=tree/blue//leaf", "--all", "sample.tex"],
        0,
    ),
    case(
        "duplicate-path",
        &[paths!("--path=tree/red/leaf", "tree/red/leaf"), "--all", "sample.tex"],
        0,
    ),
    Case {
        env: &[("TEXINPUTS", "tree/blue//leaf")],
        ..case("recursive-format", &["--all", "sample.tex"], 0)
    },
    Case {
        env: INDEX,
        ..case(
            "index-only",
            &[
                "--debug=32",
                "--must-exist",
                "--mktex=pk",
                "--no-mktex=pk",
                "inside.tex",
                "sample.tex",
                "locked.tex",
            ],
            1,
        )
    },
    Case {
        env: &[("TEXMFDBS", "./index")],
        ..case(
            "index-subdir",
            &[
                "--path=index//",
                "--all",
                "known.tex",
            ],
            0,
        )
    },
    Case {
        env: INDEX,
        ..case(
            "disk-retry",
            &[
                "--debug=32",
                "--no-mktex=tex",
                "--must-exist",
                "inside.tex",
                "sample.tex",
                "locked.tex",
            ],
            1,
        )
    },
    Case {
        env: &[("TEXMFDBS", "./index"), ("TEXINPUTS", "./index")],
        ..case("index-flat", INDEX_PROBES, 2)
    },
    Case {
        env: &[("TEXMFDBS", "./index"), ("TEXINPUTS", "!!./index")],
        ..case("index-flat-locked", INDEX_PROBES, 3)
    },
    Case {
        env: &[("TEXMFDBS", "./index"), ("TEXINPUTS", "!!./index/")],
        ..case("index-slash-locked", INDEX_PROBES, 2)
    },
    Case {
        env: &[("TEXMFDBS", "./index"), ("TEXINPUTS", "./index//")],
        ..case("index-recursive", INDEX_PROBES, 1)
    },
    Case {
        env: &[("TEXMFDBS", "./no-db"), ("TEXINPUTS", "./index//")],
        ..case("index-off", INDEX_PROBES, 1)
    },
    Case {
        env: &[("PKFONTS", "bitmap/$MAKETEX_MODE"), ("GFFONTS", "bitmap/$MAKETEX_MODE")],
        diagnostic: "--all",
        ..case(
            "bitmap",
            &[
                "--no-mktex=pk",
                "--mode=ljfour",
                "--dpi=600",
                "-D=720",
                "--all",
                "--expand-var=$MAKETEX_MODE/$MAKETEX_BASE_DPI",
                "probe.pk",
                "probe.360pk",
                "probe.300gf",
            ],
            0,
        )
    },
    case(
        "policy",
        &[
            "--cnf-line=openout_any=p",
            "--safe-in-name=input.tex",
            "--safe-out-name=../out.tex",
            "--safe-extended-in-name=input.tex",
            "--safe-extended-out-name=out.tex",
            "--var-value=CP_UNDEFINED_314159",
        ],
        2,
    ),
    Case {
        env: &[("TEXMFVAR", var_dir!())],
        ..case(
            "extended-policy",
            &[
                "--cnf-line=openout_any=p",
                concat!("--safe-out-name=", var_dir!(), "/out.tex"),
                concat!("--safe-extended-out-name=", var_dir!(), "/out.tex"),
            ],
            1,
        )
    },
    Case {
        diagnostic: "sample.tex",
        ..case("debug", &["--debug=32", "--path=tree/red/leaf", "sample.tex"], 0)
    },
    Case {
        diagnostic: "unknown",
        ..case("unknown-format", &["--format=unknown-cpse-fmt", "cmr10.tfm"], 0)
    },
    Case {
        diagnostic: "path",
        ..case("conflict", &["--path=.", "--format=tex", "sample.tex"], 1)
    },
    Case {
        diagnostic: "var-value",
        ..case("empty", &["--var-value="], 1)
    },
    Case {
        diagnostic: "unknown-option",
        ..case("unknown-option", &["--unknown-option"], 1)
    },
    Case {
        diagnostic: "missing",
        ..case("missing", &["--interactive"], 1)
    },
];

fn scenarios(filter: Option<&str>) -> Result<&'static [Case]> {
    match filter {
        None => Ok(CASES),
        Some(name) => CASES
            .iter()
            .find(|case| case.name == name)
            .map(std::slice::from_ref)
            .ok_or_else(|| format!("unknown CLI case: {name}").into()),
    }
}

fn fixture(dir: &Path) -> Result<()> {
    fs::create_dir(dir)?;
    for file in [
        "tree/red/leaf/sample.tex",
        "tree/red/leaf/Mixed.tex",
        "tree/blue/deep/leaf/sample.tex",
        "tree/green/shelf/sample.tex",
        "tree/green/notleaf/sample.tex",
        "depth/one/two/leaf/sample.tex",
        "index/known.tex",
        "index/sub/known.tex",
        "index/sub/inside.tex",
        "locked/locked.tex",
        "bitmap/ljfour/probe.720pk",
        "bitmap/ljfour/probe.360pk",
        "bitmap/ljfour/probe.300gf",
    ] {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap())?;
        File::create_new(path)?;
    }
    fs::write(
        dir.join("index/ls-R"),
        concat!(
            "% ls-R -- filename database for kpathsea; do not change this line.\n\n",
            "./:\nknown.tex\nls-R\nsub\n\n",
            "./sub:\ninside.tex\nknown.tex\n",
        ),
    )?;
    Ok(())
}

#[derive(Serialize)]
struct Run {
    status: i32,
    stdout: String,
    stderr: String,
    elapsed_us: u128,
}

fn invoke(exe: &Path, dir: &Path, path: &OsStr, case: &Case) -> Result<Run> {
    let mut command = Command::new(exe);
    command.current_dir(dir).args(case.args).env("PATH", path);
    for key in [
        "TEXMFCNF",
        "TEXMFROOT",
        "TEXMFVAR",
        "TEXMFSYSVAR",
        "TEXMFHOME",
        "TTFONTS",
        "OPENTYPEFONTS",
        "TEXMF",
        "TEXMFCONFIG",
        "TEXMFLOCAL",
        "TEXMFOUTPUT",
        "CP_MODE",
        "CP_BRANCH",
        "CP_LEAF",
        "CP_LIST",
        "TEXMFDBS",
        "TEXINPUTS",
        "KPSE_DOT",
        "CP_UNDEFINED_314159",
        "KPATHSEA_DEBUG",
        "KPSEWHICHFONTS",
        "SELFAUTOLOC",
        "SELFAUTODIR",
        "SELFAUTOPARENT",
    ] {
        command.env_remove(key);
    }
    let start = Instant::now();
    let mut child = command
        .envs(case.env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if !case.stdin.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(case.stdin.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    Ok(Run {
        elapsed_us: start.elapsed().as_micros(),
        status: output
            .status
            .code()
            .ok_or("child terminated without exit status")?,
        stdout: String::from_utf8(output.stdout)?.replace("\r\n", "\n"),
        stderr: String::from_utf8(output.stderr)?.replace("\r\n", "\n"),
    })
}

fn format_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut woff = false;
    text.lines().filter(move |line| {
        if line.contains("[variables:") {
            woff = line.starts_with("woff:");
            !woff
        } else {
            !woff && line.starts_with("  [original path ")
        }
    })
}

fn help_matches(reference: &str, rust: &str) -> bool {
    let has = |name: &str| rust.split_whitespace().any(|word| word == name);
    reference.contains("Usage:")
        && rust.contains("Usage:")
        && has("--first-cnf-file")
        && reference
            .lines()
            .filter(|line| line.starts_with(['-', '[']))
            .all(|line| {
                let key = line.split(['=', ' ', ',']).next().unwrap();
                if let Some(flag) = key.strip_prefix("[-no]-") {
                    has(&format!("--{flag}")) && has(&format!("--no-{flag}"))
                } else if key == "-D" {
                    has("-D,") && has("--dpi")
                } else {
                    has(&format!("-{key}"))
                }
            })
}

fn compare(case: &Case, reference: &Run, rust: &Run) -> Option<String> {
    if reference.status != case.status {
        return Some(format!("expected reference status {}", case.status));
    }
    if rust.status != reference.status {
        return Some("exit status".into());
    }
    for (tool, run) in [("kpsewhich", reference), ("cpsewhich", rust)] {
        if matches!(case.name, "index-only" | "disk-retry") {
            if run.stdout != "./index/sub/inside.tex\ntree/red/leaf/sample.tex\n" {
                return Some(format!("unexpected {tool} indexed or disk hit"));
            }
            if case.name == "index-only"
                && tool == "cpsewhich"
                && !run.stderr.contains("generation is disabled")
            {
                return Some("missing no-generation warning".into());
            }
            let probe = if tool == "cpsewhich" {
                "./index/sub;!!./locked;tree/red/leaf"
            } else {
                PROBE_PATH
            };
            let phases = run
                .stderr
                .lines()
                .filter(|line| line.contains(probe))
                .filter_map(|line| {
                    let value = line.split_once("must_exist=")?.1.split_once(',')?.0;
                    match value {
                        "0" | "false" => Some(false),
                        "1" | "true" => Some(true),
                        _ => None,
                    }
                });
            let expected = [false, false, false]
                .into_iter()
                .chain((case.name == "disk-retry").then_some(true));
            if !phases.eq(expected) {
                return Some(format!("unexpected {tool} search phases"));
            }
        } else if case.diagnostic.is_empty() {
            if !run.stderr.is_empty() {
                return Some(format!("unexpected {tool} stderr"));
            }
        } else if !run.stderr.to_ascii_lowercase().contains(case.diagnostic) {
            return Some(format!("missing {tool} diagnostic: {}", case.diagnostic));
        }
    }
    let same = match case.name {
        "help" => help_matches(&reference.stdout, &rust.stdout),
        "version" => {
            reference.stdout.starts_with("kpathsea version ")
                && rust.stdout.starts_with("cpsewhich ")
                && [&reference.stdout, &rust.stdout]
                    .iter()
                    .all(|text| text.lines().next().is_some_and(|line| line.contains('.')))
        }
        "formats" => {
            format_lines(&reference.stdout).next().is_some()
                && format_lines(&reference.stdout).eq(format_lines(&rust.stdout))
                && rust.stdout.contains("woff: .woff2 .woff")
        }
        _ => {
            if reference.stdout == rust.stdout {
                return None;
            }
            let common = reference
                .stdout
                .split_inclusive('\n')
                .zip(rust.stdout.split_inclusive('\n'))
                .take_while(|(left, right)| left == right)
                .count();
            return Some(format!("stdout line {}", common + 1));
        }
    };
    (!same).then(|| "metadata".into())
}

fn next_report(parent: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(parent)?;
    let mut number = 1u64;
    loop {
        let dir = parent.join(format!("run-{number:03}"));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

pub fn run(
    bin: &Path,
    local: Option<&Path>,
    report: Option<&Path>,
    filter: Option<&str>,
) -> Result<()> {
    let reference = bin.join(format!("kpsewhich{}", env::consts::EXE_SUFFIX));
    let rust = match local {
        Some(file) => std::path::absolute(file)?,
        None => bin.join(format!("cpsewhich{}", env::consts::EXE_SUFFIX)),
    };
    if !rust.is_file() {
        return Err(format!("missing {}", rust.display()).into());
    }
    let cases = scenarios(filter)?;
    let inherited = env::var_os("PATH").unwrap_or_default();
    let path =
        env::join_paths(std::iter::once(bin.to_owned()).chain(env::split_paths(&inherited)))?;
    let report = match report {
        Some(dir) => {
            fs::create_dir_all(dir)?;
            dir.to_owned()
        }
        None => next_report(Path::new("target/cli"))?,
    };
    let dir = std::path::absolute(report.join("fixture"))?;
    let mut log = File::create_new(report.join("cli.jsonl"))?;
    fixture(&dir)?;
    let mut total = 0;
    let mut failed = 0;
    for case in cases {
        let kpse = invoke(&reference, &dir, &path, case)?;
        let cpse = invoke(&rust, &dir, &path, case)?;
        let mismatch = compare(case, &kpse, &cpse);
        failed += usize::from(mismatch.is_some());
        total += 1;
        println!(
            "{:<18} {} ({}/{})",
            case.name,
            mismatch.as_deref().unwrap_or("ok"),
            kpse.status,
            cpse.status
        );
        serde_json::to_writer(
            &mut log,
            &serde_json::json!({"case":case,"bin":bin,"rust_exe":rust,"kpsewhich":kpse,"cpsewhich":cpse,"mismatch":mismatch}),
        )?;
        writeln!(log)?;
    }
    println!(
        "{total} cases, {failed} differences; report: {}",
        report.display()
    );
    if failed > 0 {
        return Err("CLI comparison failed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(text: &str) -> Run {
        Run {
            status: 0,
            stdout: text.into(),
            stderr: String::new(),
            elapsed_us: 0,
        }
    }

    #[test]
    fn reports_never_reuse_a_previous_run() {
        let parent = std::env::temp_dir().join(format!("kpse-cli-report-{}", std::process::id()));
        fs::create_dir(&parent).unwrap();
        let first = next_report(&parent).unwrap();
        let second = next_report(&parent).unwrap();
        assert_eq!(first, parent.join("run-001"));
        assert_eq!(second, parent.join("run-002"));
        fs::remove_dir(first).unwrap();
        fs::remove_dir(second).unwrap();
        fs::remove_dir(parent).unwrap();
    }

    #[test]
    fn all_cli_cases_run_by_default_and_can_be_selected_by_name() {
        let cases = scenarios(None).unwrap();
        let mut names = std::collections::HashSet::new();
        for case in cases {
            assert!(names.insert(case.name));
            let selected = scenarios(Some(case.name)).unwrap();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].name, case.name);
        }
        for name in [
            "nested",
            "index-subdir",
            "expand-depth",
            "index-flat-locked",
        ] {
            assert!(names.contains(name), "missing default case: {name}");
        }
        assert!(scenarios(Some("not-a-case")).is_err());
    }

    #[test]
    fn strict_stdout_includes_empty_lines_duplicates_and_spelling() {
        let scenario = case("lookup", &[], 0);
        let expected = output("A\n\nB\nB\n");
        assert!(compare(&scenario, &expected, &expected).is_none());
        for changed in [
            "a\n\nB\nB\n",
            "A\nB\nB\n",
            "A\n\nB\n",
            "A\n\nB\nB",
            "B\n\nA\nB\n",
        ] {
            assert!(compare(&scenario, &expected, &output(changed)).is_some());
        }
    }

    #[test]
    fn matching_failures_are_not_successful_lookups() {
        let scenario = case("lookup", &[], 0);
        let failed = Run {
            status: 1,
            ..output("")
        };
        assert!(compare(&scenario, &failed, &failed).is_some());
    }
}
