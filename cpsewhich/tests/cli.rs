use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

const EXE: &str = env!("CARGO_BIN_EXE_cpsewhich");
fn invoke(mut command: Command, args: &[&str], input: &str) -> Output {
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}
fn local(args: &[&str], input: &str) -> Output {
    let mut command = Command::new(EXE);
    command
        .env("TEXMFCNF", "./no-such-config")
        .env("TEXMFDBS", "./no-such-db")
        .env_remove("KPSE_DOT");
    invoke(command, args, input)
}
fn result(output: Output) -> (i32, String) {
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
    )
}

#[test]
fn fixed_action_order_and_last_value() {
    let output = local(
        &[
            "--var-brace-value=CP_TEST",
            "--var-value=engine",
            "--engine=luatex",
            "--expand-var=old",
            "--expand-var=$progname",
            "--progname=demo",
            "--cnf-line=CP_TEST=a",
            "--cnf-line=CP_TEST={甲,乙}",
            "--expand-braces={A,B}{1,2}",
        ],
        "",
    );
    assert_eq!(
        result(output),
        (0, "demo\nA1;B1;A2;B2\nluatex\n甲;乙\n".into())
    );
}

#[test]
fn lookup_status_and_interactive_input() {
    let output = local(
        &[
            "--path=src",
            "absent.1",
            "main.rs",
            "absent.2",
            "--interactive",
        ],
        "options.rs\nquit\nmain.rs\n",
    );
    assert_eq!(
        result(output),
        (2, "\nsrc/main.rs\nsrc/options.rs\n".into())
    );
    let output = local(
        &[
            "--var-value=CPSE_UNDEFINED_28927",
            "--safe-out-name=../out.tex",
            "--cnf-line=openout_any=p",
        ],
        "",
    );
    assert_eq!(result(output), (2, "\n".into()));
}

#[test]
fn option_validation_and_help() {
    for args in [
        &[][..],
        &["--path=src", "--format=tex", "main.rs"],
        &["--show-path=tex", "--path=src"],
        &["--safe-out-name="],
        &["--var-value="],
        &["--interactive"],
        &["--invalid-option"],
    ] {
        let output = local(args, "");
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(!output.stderr.is_empty());
    }
    for flag in ["--help", "--version", "--help-formats"] {
        let output = local(&[flag], "");
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
    }
    assert_eq!(
        result(local(&["-D=720", "-var-value=MAKETEX_BASE_DPI"], "")),
        (0, "720\n".into())
    );
}

#[test]
fn path_filters_debug_and_flags() {
    let output = local(
        &[
            "--subdir=src/",
            "--path=.;src",
            "--no-mktex=pk",
            "--debug=32",
            "main.rs",
        ],
        "",
    );
    assert!(!output.stderr.is_empty());
    assert_eq!(result(output), (0, "src/main.rs\n".into()));
    assert_eq!(
        result(local(
            &[
                "--casefold-search",
                "--no-casefold-search",
                "--var-value=texmf_casefold_search"
            ],
            ""
        )),
        (0, "0\n".into())
    );
    assert_eq!(
        result(local(
            &[
                "--format=othertext",
                "--cnf-line=KPSEWHICHINPUTS=src",
                "--all",
                "options.rs"
            ],
            ""
        )),
        (0, "src/options.rs\n".into())
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires Windows TeX Live 2026"]
fn tex_live_2026() {
    let root = std::path::PathBuf::from(
        std::env::var_os("CPATHSEA_TEST_TEXLIVE")
            .expect("set CPATHSEA_TEST_TEXLIVE to the TeX Live 2026 root"),
    );
    let bin = root.join("bin/windows");
    let safe_path = format!(
        "--safe-extended-out-name={}/texmf-var/abc",
        root.display().to_string().replace('\\', "/")
    );
    let reference = bin.join("kpsewhich.exe");
    assert!(bin.join("kpathsealibw64.dll").is_file());
    let mut paths = vec![bin.to_path_buf()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let path = std::env::join_paths(paths).unwrap();
    let mut count = 0;
    let mut compare = |args: &[&str], input: &str| {
        let run = |exe: &std::path::Path| {
            let mut command = Command::new(exe);
            command
                .env("PATH", &path)
                .env_remove("TEXMFROOT")
                .env_remove("TEXMFCNF");
            result(invoke(command, args, input))
        };
        assert_eq!(run(std::path::Path::new(EXE)), run(&reference), "{args:?}");
        count += 1;
    };
    for &(format, label, abbr) in cpathsea::kpsewhich::FORMATS {
        if format == cpathsea::FileFormat::Woff {
            continue;
        }
        compare(
            &["--show-path", if abbr.is_empty() { label } else { abbr }],
            "",
        );
    }
    for args in [
        &["--expand-path=./src;./tests//"][..],
        &["--expand-path=.;src;src/;tests"],
        &["--expand-var=$TEXMFROOT/$progname"],
        &["--expand-braces={a,b}{A,B}"],
        &["--var-value=engine"],
        &["--var-value=HOME"],
        &["--var-value=TEXMFCNF"],
        &["--var-value=OSFONTDIR"],
        &["--safe-in-name=../foo"],
        &[
            "--cnf-line=openin_any=p",
            "--safe-in-name=../foo",
            "--safe-extended-in-name=../foo",
        ],
        &["--safe-out-name=.hidden"],
        &["--safe-out-name=a.so"],
        &["--safe-out-name=../foo"],
        &["--safe-out-name=foo.exe"],
        &[&safe_path],
        &["--interactive"],
        &["--format=tex"],
        &["--var-value=NONSENSE_XYZ"],
        &["--var-value=SELFAUTOPARENT"],
        &["--path=src", "main.rs", "absent"],
        &["-all", "hyphen.cfg"],
        &["--subdir=base", "article.cls"],
        &["--cnf-line=F=12", "--cnf-line=X=$F xyz", "--var-value=X"],
        &["--progname=latex", "--show-path=tex"],
        &["--engine=pdftex", "--show-path=fmt"],
        &["--var-value=progname", "--var-value=engine"],
        &["--all", "texmf.cnf"],
        &["--path=.", "Cargo.toml"],
        &["---invalid"],
        &["--format=tex", "--path=src", "foo"],
        &["--mode=ljfour", "--show-path=pk"],
        &["--var-brace-value=TEXMF"],
        &["--show-path=otf"],
        &["--show-path=ttf"],
        &["--show-path=pfb"],
        &["--expand-braces=;a;;b;"],
        &["--expand-var=$$"],
        &["--show-path=.tex"],
        &["--casefold-search", "--var-value=texmf_casefold_search"],
        &[
            "--must-exist",
            "plain.tex",
            "not-a-cpse-file.tex",
            "article.cls",
        ],
        &["--all", "cmr10.tfm"],
        &["--all", "config.ps"],
        &["--all", "fmtutil.cnf"],
        &["--all", "lmroman10-regular.otf"],
        &["--subdir=generic/config", "language.dat"],
        &["--progname=latex", "article.cls"],
        &["-D=720", "--var-value=MAKETEX_BASE_DPI"],
        &["--no-mktex=pk", "--format=pk", "cpathsea-no-such-bitmap"],
    ] {
        compare(args, "");
    }
    compare(&["--expand-var=foo", "--interactive"], "plain.tex\nq\n");
    eprintln!("{count} CLI comparisons passed");
}

#[test]
fn configuration_outside_installation() {
    use std::{env, fs};
    let temp = env::temp_dir().join(format!("cpsewhich-discovery-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    let platform = if cfg!(windows) { "windows" } else { "test" };
    let mut bins = Vec::new();
    for tree in ["broken", "first", "second"] {
        let root = temp.join(tree);
        let bin = root.join("bin").join(platform);
        fs::create_dir_all(&bin).unwrap();
        fs::write(
            bin.join(if cfg!(windows) {
                "kpsewhich.exe"
            } else {
                "kpsewhich"
            }),
            "",
        )
        .unwrap();
        bins.push(bin);
        if tree == "broken" {
            continue;
        }
        let dir = root.join("texmf-dist/web2c");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("texmf.cnf"),
            format!("TREE = {tree}\nTEXMFROOT = $SELFAUTOPARENT\n"),
        )
        .unwrap();
    }
    let query = |config: Option<&std::path::Path>, root: Option<&str>| {
        let mut cmd = Command::new(EXE);
        cmd.env("PATH", env::join_paths(&bins).unwrap())
            .env_remove("TEXMFROOT")
            .env_remove("TEXMFCNF")
            .env_remove("TREE")
            .current_dir(&temp);
        if let Some(config) = config {
            cmd.env("TEXMFCNF", config);
        }
        if let Some(root) = root {
            cmd.env("TEXMFROOT", temp.join(root));
        }
        result(invoke(cmd, &["--expand-var=$TREE|$TEXMFROOT"], "")).1
    };
    let expected = |tree: &str| {
        format!(
            "{tree}|{}\n",
            temp.join(tree).to_str().unwrap().replace('\\', "/")
        )
    };
    assert_eq!(query(None, None), expected("first"));
    assert_eq!(query(None, Some("second")), expected("second"));
    let dir = temp.join("second/texmf-dist/web2c");
    assert_eq!(query(Some(&dir), None), expected("second"));
    assert_eq!(
        query(Some(&dir.join("texmf.cnf")), None),
        expected("second")
    );
    fs::write(temp.join("texmf.cnf"), "TREE = custom\n").unwrap();
    assert_eq!(query(Some(&temp), None), "custom|$TEXMFROOT\n");
    assert_eq!(
        query(Some(&temp.join("absent")), None),
        "$TREE|$TEXMFROOT\n"
    );
    fs::remove_dir_all(&temp).unwrap();
}

#[test]
fn missing_config_still_allows_explicit_path() {
    for warning in ["0", "1"] {
        let mut command = Command::new(EXE);
        command
            .env("TEXMFCNF", "./no-such-config")
            .env("TEXMFDBS", "./no-such-db")
            .env("KPATHSEA_WARNING", warning)
            .env_remove("KPSE_DOT");
        let output = invoke(command, &["--path=src", "main.rs"], "");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).contains("texmf.cnf"),
            warning == "1"
        );
        assert_eq!(result(output), (0, "src/main.rs\n".into()));
    }
}

#[test]
fn first_cnf_file_and_installed_binary() {
    use std::{env, fs};
    let root = env::temp_dir().join(format!("cpsewhich-first-{}", std::process::id()));
    let bin = root.join("bin/test-platform");
    let dist = root.join("texmf-dist/web2c");
    let custom = root.join("自定义 config");
    for dir in [&bin, &dist, &custom.join("other")] {
        fs::create_dir_all(dir).unwrap();
    }
    let exe = bin.join(if cfg!(windows) {
        "cpsewhich.exe"
    } else {
        "cpsewhich"
    });
    fs::copy(EXE, &exe).unwrap();
    fs::write(root.join("texmf.cnf"), "CPSE_ORIGIN = installed\n").unwrap();
    fs::write(
        dist.join("texmf.cnf"),
        "CPSE_ORIGIN = dist\nCPSE_EXTRA = defaults\n",
    )
    .unwrap();
    fs::write(
        custom.join("texmf.cnf"),
        "TEXMFCNF = other\nCPSE_ORIGIN = explicit\n",
    )
    .unwrap();
    fs::write(custom.join("other/texmf.cnf"), "CPSE_EXTRA = secondary\n").unwrap();
    let command = || {
        let mut cmd = Command::new(&exe);
        cmd.current_dir(&root)
            .env_remove("TEXMFCNF")
            .env_remove("TEXMFROOT")
            .env_remove("KPSE_DOT")
            .env_remove("CPSE_ORIGIN")
            .env_remove("CPSE_EXTRA");
        cmd
    };
    let query = "--expand-var=$CPSE_ORIGIN|$CPSE_EXTRA|$SELFAUTOLOC";
    let expected = format!(
        "installed|defaults|{}\n",
        bin.to_str().unwrap().replace('\\', "/")
    );
    assert_eq!(result(invoke(command(), &[query], "")), (0, expected));
    for args in [
        vec!["--first-cnf-file", "自定义 config/texmf.cnf"],
        vec!["--first-cnf-file=自定义 config/texmf.cnf"],
    ] {
        let mut cmd = command();
        cmd.env("TEXMFCNF", &dist)
            .env("TEXMFROOT", &root)
            .args(args);
        assert_eq!(
            result(invoke(cmd, &["--expand-var=$CPSE_ORIGIN|$CPSE_EXTRA"], "")),
            (0, "explicit|secondary\n".into())
        );
    }
    let bad = invoke(
        command(),
        &["--first-cnf-file=missing.cnf", "--var-value=CPSE_ORIGIN"],
        "",
    );
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("missing.cnf"));
    fs::remove_dir_all(root).unwrap();
}
