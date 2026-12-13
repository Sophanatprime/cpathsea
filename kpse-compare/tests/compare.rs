use std::process::Command;

#[cfg(all(windows, target_arch = "x86_64"))]
fn tex_live_root() -> std::ffi::OsString {
    std::env::var_os("CPATHSEA_TEST_TEXLIVE")
        .expect("set CPATHSEA_TEST_TEXLIVE to the TeX Live 2026 root")
}

#[test]
fn rejects_zero_iterations() {
    let result = Command::new(env!("CARGO_BIN_EXE_kpse-compare"))
        .args(["--root", ".", "--iterations", "0"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--iterations"));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
#[ignore = "requires the local TeX Live 2026 x64 DLL and MSVCR100"]
fn tex_live_2026() {
    for flags in [&[][..], &["--db-only"], &["--parallel"]] {
        let result = Command::new(env!("CARGO_BIN_EXE_kpse-compare"))
            .arg("--root")
            .arg(tex_live_root())
            .args(["--iterations", "3", "--rounds", "2"])
            .args(flags)
            .env_remove("TEXMFCNF")
            .env_remove("TEXMFROOT")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{flags:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        for (label, hits) in [
            ("color.sty/first", "1"),
            ("color.sty/all", "2"),
            ("plain.tex/first", "1"),
            ("missing/first", "0"),
        ] {
            let row = stdout.lines().find(|line| line.starts_with(label)).unwrap();
            assert_eq!(row.split_ascii_whitespace().nth(1), Some(hits), "{row}");
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
#[ignore = "requires the local TeX Live 2026 x64 DLL and MSVCR100"]
fn ls_r_records_every_line_without_overwriting() {
    use serde_json::Value;
    use std::{fs, time::SystemTime};

    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kpse-compare-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let source = dir.join("ls-R");
    let report = dir.join("report");
    fs::write(&source, "\u{feff}% ls-R\r\n\r\n./:\r\ncolor.sty\r\n./fonts:\r\ncolor.sty\r\ncpse-no-such-271828.tex\r\ncmr10.tfm\r\ncpse-no-such-271828.360pk").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kpse-compare"));
    command
        .arg("--root")
        .arg(tex_live_root())
        .arg("--ls-r")
        .arg(&source)
        .arg("--report")
        .arg(&report)
        .env_remove("TEXMFCNF")
        .env_remove("TEXMFROOT");
    let result = command.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let rows = fs::read_to_string(report.join("rows.jsonl")).unwrap();
    let mut records = rows.lines().enumerate().map(|(index, raw)| {
        let row: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(row["line"], index + 1);
        row
    });
    assert_eq!(records.next().unwrap()["kind"], "comment");
    assert_eq!(records.next().unwrap()["kind"], "blank");
    assert_eq!(records.next().unwrap()["kind"], "directory");
    for directory in ["./", "./fonts"] {
        let row = records.next().unwrap();
        assert_eq!(row["directory"], directory);
        assert_eq!(row["name"], "color.sty");
        assert_eq!(row["rust"]["all"], row["dll"]["all"]);
        assert_eq!(row["rust"]["all"].as_array().unwrap().len(), 2);
        assert_eq!(row["rust"]["first"], row["dll"]["all"][0]);
        if directory == "./" {
            assert_eq!(records.next().unwrap()["text"], "./fonts:");
        }
    }
    let miss = records.next().unwrap();
    assert!(miss["rust"]["first"].is_null());
    assert!(miss["dll"]["all"].as_array().unwrap().is_empty());
    assert_eq!(records.next().unwrap()["rust_format"], "Tfm");
    assert_eq!(records.next().unwrap()["dll_format"], "Pk");
    assert!(records.next().is_none());
    let summary: Value =
        serde_json::from_slice(&fs::read(report.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["lines"], 9);
    assert_eq!(summary["total"]["entries"], 5);
    assert_eq!(summary["total"]["differences"], 0);
    assert_eq!(summary["formats"]["TeX"]["entries"], 3);
    assert_eq!(
        fs::metadata(report.join("differences.jsonl"))
            .unwrap()
            .len(),
        0
    );
    assert!(!command.output().unwrap().status.success());
    assert_eq!(fs::read_to_string(report.join("rows.jsonl")).unwrap(), rows);
    fs::remove_dir_all(dir).unwrap();
}
