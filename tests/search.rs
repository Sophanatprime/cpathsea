use cpathsea::{CPathSea, FileFormat};
use std::{fs, path::PathBuf};

struct Tree(PathBuf);
impl Tree {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("cpathsea-{tag}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }
    fn text(&self) -> String {
        self.0.to_str().unwrap().replace('\\', "/")
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn resolve_tex_on_path() {
    const EXPECTED: &str = "CPATHSEA_TEST_EXPECTED_BIN";
    if let Some(expected) = std::env::var_os(EXPECTED) {
        let selected = cpathsea::resolve_tex_environment();
        if expected.is_empty() {
            assert!(selected.is_none());
            return;
        }
        let bin = PathBuf::from(expected);
        let root = bin
            .ancestors()
            .find(|dir| dir.ends_with("bin"))
            .unwrap()
            .parent()
            .unwrap();
        let instance = selected.unwrap().program("latex").build().unwrap();
        let automatic = CPathSea::builder().program("latex").build().unwrap();
        for tex in [instance, automatic] {
            assert_eq!(
                tex.var_value("SELFAUTOPARENT").unwrap(),
                root.to_str().unwrap().replace('\\', "/")
            );
            assert_eq!(
                tex.var_value("SELFAUTOLOC").unwrap(),
                bin.to_str().unwrap().replace('\\', "/")
            );
            assert_eq!(
                tex.find_path("fixture.tex", FileFormat::TeX, false),
                Some(root.join("texmf-dist/tex/plain/fixture.tex"))
            );
        }
        return;
    }

    let tree = Tree::new("path-order");
    let install = |dir: &str, program: &str| {
        let file = format!("{dir}/{program}{}", std::env::consts::EXE_SUFFIX);
        tree.write(&file, "");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(tree.0.join(file), fs::Permissions::from_mode(0o755)).unwrap();
        }
        tree.0.join(dir)
    };
    let unknown = install("unknown/bin", "kpsewhich");
    let tiny = install("微型 TeX/bin/test-platform", "tex");
    let live = install("live/bin", "kpsewhich");
    let mik = install("MiKTeX/miktex/bin/x64", "tex");
    let config =
        "TEXMFDBS = $SELFAUTOPARENT/texmf-dist\nTEXINPUTS = !!$SELFAUTOPARENT/texmf-dist/tex//\n";
    tree.write("微型 TeX/texmf-dist/web2c/texmf.cnf", config);
    tree.write("live/texmf.cnf", config);
    for name in ["微型 TeX", "live"] {
        tree.write(&format!("{name}/texmf-dist/tex/plain/fixture.tex"), "");
        let index = if name == "live" {
            "./tex/plain:\nfixture.tex\n"
        } else {
            "./tex/plain:\nfixture.tex\n./web2c:\ntexmf.cnf\n"
        };
        tree.write(&format!("{name}/texmf-dist/ls-R"), index);
    }
    tree.write("MiKTeX/miktex/config/miktex.ini", "");
    tree.write("MiKTeX/tex/plain/fixture.tex", "");
    let exe = std::env::current_exe().unwrap();
    let check = |program: &PathBuf, dirs: &[&PathBuf], expected: &PathBuf| {
        let result = std::process::Command::new(program)
            .args(["--exact", "resolve_tex_on_path", "--nocapture"])
            .env("PATH", std::env::join_paths(dirs).unwrap())
            .env_remove("TEXMFROOT")
            .env_remove("TEXMFCNF")
            .env_remove("TEXINPUTS")
            .env(EXPECTED, expected)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    check(&exe, &[&unknown, &tiny, &live], &tiny);
    check(&exe, &[&live, &tiny], &live);
    check(&exe, &[&mik, &live], &live);
    check(&exe, &[&unknown, &mik], &PathBuf::new());
    let no_tools = live.join("no-tools");
    fs::create_dir(&no_tools).unwrap();
    let local = no_tools.join(exe.file_name().unwrap());
    fs::copy(&exe, &local).unwrap();
    check(&local, &[], &PathBuf::new());
    for (bin, expected) in [(&tiny, &tiny), (&live, &live), (&unknown, &live)] {
        let local = bin.join(exe.file_name().unwrap());
        fs::copy(&exe, &local).unwrap();
        check(&local, &[&live, &tiny], expected);
        if bin != &unknown {
            check(&local, &[], expected);
        }
    }
}

#[test]
fn ordered_expansion() {
    let instance = CPathSea::builder()
        .standalone()
        .variable("TREE", "{a,b}")
        .variable("LIST", "$TREE/{1,{2,3}}")
        .build()
        .unwrap();
    assert_eq!(
        instance.brace_expand("$LIST;d/{,e}"),
        "a/1;b/1;a/2;b/2;a/3;b/3;d/;d/e"
    );
    assert_eq!(
        instance.brace_expand("目录/{甲,乙}/{一,二}"),
        "目录/甲/一;目录/乙/一;目录/甲/二;目录/乙/二"
    );
}

#[test]
fn raw_config_effective_value_and_format_path_are_distinct() {
    let tree = Tree::new("api-levels");
    tree.write(
        "texmf.cnf",
        "TEXINPUTS = base\nTEXINPUTS.latex = $ROOT/{a,b}//\n",
    );
    let mut tex = CPathSea::builder()
        .standalone()
        .config_file(tree.0.join("texmf.cnf"))
        .program("latex")
        .variable("ROOT", "tree")
        .variable("TEXINPUTS", "before;;after")
        .build()
        .unwrap();
    assert_eq!(tex.cnf_hash()["TEXINPUTS"], "base");
    assert_eq!(tex.cnf_get("TEXINPUTS"), Some("$ROOT/{a,b}//"));
    assert_eq!(tex.var_value("TEXINPUTS").as_deref(), Some("before;;after"));
    assert_eq!(tex.init_format_return_varlist(FileFormat::TeX), "TEXINPUTS");
    assert!(tex
        .format_paths(FileFormat::TeX)
        .eq(["before", "tree/a//", "tree/b//", "after"]));
    tex.apply_cnf_line("TEXINPUTS = new");
    assert_eq!(tex.init_format(FileFormat::TeX), "new");
    assert_eq!(tex.cnf_get("TEXINPUTS"), Some("$ROOT/{a,b}//"));
}

#[test]
fn variable_references_and_bare_keys_use_different_qualifiers() {
    let tex = CPathSea::builder()
        .standalone()
        .program("latex")
        .variable("KEY.latex", "dotted")
        .variable("KEY_latex", "underscore")
        .variable("KEY", "base")
        .build()
        .unwrap();
    assert_eq!(tex.var_value("KEY").as_deref(), Some("dotted"));
    assert_eq!(tex.var_expand("$KEY/${KEY}"), "underscore/underscore");
    assert_eq!(tex.var_expand("KEY"), "KEY");
}

#[test]
fn isolated_configuration() {
    let tree = Tree::new("config");
    tree.write("a.cnf", "TEXINPUTS = first\nTEXINPUTS.special = X:/test\n");
    tree.write("b.cnf", "TEXINPUTS = second\n");
    tree.write("bad.cnf", b"TEXINPUTS = valid\n\xff");
    let builder = || {
        CPathSea::builder()
            .standalone()
            .config_file(tree.0.join("a.cnf"))
            .config_file(tree.0.join("b.cnf"))
    };
    let first = builder()
        .variable("TEXINPUTS", "before;;after")
        .build()
        .unwrap();
    assert_eq!(first.init_format(FileFormat::TeX), "before;first;after");
    #[cfg(windows)]
    assert_eq!(
        builder()
            .program("special")
            .build()
            .unwrap()
            .init_format(FileFormat::TeX),
        "X:/test"
    );
    assert_eq!(
        builder()
            .config_file(tree.0.join("bad.cnf"))
            .build()
            .err()
            .unwrap()
            .kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn database_order_aliases_and_recursion() {
    let tree = Tree::new("database");
    for dir in ["z/tex", "a/tex", "a/skip"] {
        tree.write(&format!("{dir}/doc.tex"), "");
    }
    tree.write(
        "ls-R",
        "./z/tex:\ndoc.tex\n./a/tex:\ndoc.tex\n./a/skip:\ndoc.tex\n",
    );
    tree.write("aliases", "doc.tex alias.tex\n");
    tree.write("z/tex/fresh.tex", "");
    let root = tree.text();
    for parallel in [false, true] {
        let instance = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .search_root(&tree.0)
            .variable("TEXINPUTS", format!("!!{root}//tex;!!{root}/z//"))
            .build()
            .unwrap();
        let expected = [tree.0.join("z/tex/doc.tex"), tree.0.join("a/tex/doc.tex")];
        assert!(instance
            .find_raw_paths("doc", FileFormat::TeX, true, true)
            .eq(expected.iter().map(|path| path.as_path())));
        assert!(instance
            .find_raw_paths("alias.tex", FileFormat::TeX, true, false)
            .eq([expected[0].as_path()]));
        assert!(instance
            .find_raw_path("fresh.tex", FileFormat::TeX, true)
            .is_none());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(
                        instance
                            .find_paths("doc", FileFormat::TeX, true, true)
                            .collect::<Vec<_>>(),
                        expected
                    );
                    assert_eq!(
                        instance
                            .find_paths("alias.tex", FileFormat::TeX, true, false)
                            .next(),
                        Some(expected[0].clone())
                    );
                    assert!(instance
                        .find_file("fresh.tex", FileFormat::TeX, true)
                        .is_none());
                });
            }
        });
    }
}

#[test]
fn disk_woff_and_unicode() {
    let tree = Tree::new("woff");
    for file in [
        "字体/Ａ.woff2",
        "字体/Ａ.woff",
        ".hidden/Ａ.woff",
        "other/Ａ.woff2",
    ] {
        tree.write(file, "");
    }
    let root = tree.text();
    for parallel in [false, true] {
        let instance = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .variable("WOFFFONTS", format!("{root}//字体;{root}/other"))
            .build()
            .unwrap();
        let expected = [
            tree.0.join("字体/Ａ.woff2"),
            tree.0.join("字体/Ａ.woff"),
            tree.0.join("other/Ａ.woff2"),
        ];
        assert_eq!(
            instance
                .find_paths("Ａ", FileFormat::Woff, true, true)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(instance.find_path("A", FileFormat::Woff, true).is_none());
    }
}

#[cfg(windows)]
fn windows_path_tree(tag: &str) -> Tree {
    let root = std::env::current_dir().unwrap().join("target");
    fs::create_dir_all(&root).unwrap();
    let root = root.join(format!("cpathsea-{tag}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    Tree(root)
}

#[cfg(windows)]
#[test]
fn windows_format_hits_use_current_disk_spelling() {
    let tree = windows_path_tree("long-name");
    tree.write("目录/First/Doc.tex", "first");
    tree.write("目录/Next/DOC.TEX", "next");
    let path = format!("{0}/目录/first;{0}/目录/NEXT", tree.text());
    let instance = CPathSea::builder()
        .standalone()
        .variable("TEXINPUTS", &path)
        .build()
        .unwrap();
    let find = || {
        instance
            .find_file("doc.tex", FileFormat::TeX, true)
            .unwrap()
    };
    let first = find();
    assert!(first.ends_with("/目录/First/Doc.tex"), "{first:?}");
    let mut all = instance.find_file_generic("doc.tex", FileFormat::TeX, true, true);
    assert!(all.next().unwrap().ends_with("/目录/First/Doc.tex"));
    assert!(all.next().unwrap().ends_with("/目录/Next/DOC.TEX"));
    assert!(all.next().is_none());

    let first = instance
        .find_raw_path("doc", FileFormat::TeX, true)
        .unwrap();
    assert!(first.ends_with("目录/first/doc.tex"));
    assert_eq!(fs::read_to_string(&first).unwrap(), "first");
    let mut paths = instance.find_raw_paths("doc", FileFormat::TeX, true, true);
    assert_eq!(paths.next(), Some(first));
    let next = paths.next().unwrap();
    assert!(next.ends_with("目录/NEXT/doc.tex"));
    assert_eq!(fs::read_to_string(next).unwrap(), "next");
    assert!(paths.next().is_none());

    let mut raw =
        cpathsea::kpsewhich::search_expanded_path(&instance, &path, "doc.tex", true, true);
    assert!(raw.next().unwrap().ends_with("/目录/first/doc.tex"));
    assert!(raw.next().unwrap().ends_with("/目录/NEXT/doc.tex"));

    let dir = tree.0.join("目录/First");
    fs::rename(dir.join("Doc.tex"), dir.join("dOC.tex")).unwrap();
    fs::rename(&dir, tree.0.join("目录/FIRST")).unwrap();
    assert!(find().ends_with("/目录/FIRST/dOC.tex"));
}

#[cfg(windows)]
#[test]
fn windows_format_hits_preserve_relative_components() {
    let instance = CPathSea::builder().standalone().build().unwrap();
    assert_eq!(
        instance
            .find_file("./sRC/../sRc/./TeX_FiLe.Rs", FileFormat::TeX, false)
            .as_deref(),
        Some("./src/../src/./tex_file.rs")
    );
}

#[cfg(windows)]
#[test]
fn windows_indexed_hits_validate_before_selecting_and_preserve_raw_search() {
    let tree = windows_path_tree("indexed-handles");
    tree.write(
        "ls-R",
        "./dir:\ndoc.tex\n./first:\ndoc.tex\n./last:\ndoc.tex\n",
    );
    fs::create_dir_all(tree.0.join("dir/doc.tex")).unwrap();
    tree.write("last/doc.tex", "");
    let path = format!("!!{}//", tree.text());
    for parallel in [false, true] {
        tree.write("first/doc.tex", "");
        let tex = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .search_root(&tree.0)
            .variable("TEXINPUTS", &path)
            .build()
            .unwrap();
        let first = tree.0.join("first/doc.tex");
        let renamed = tree.0.join("first/Doc.TEX");
        let last = tree.0.join("last/doc.tex");
        assert_eq!(
            tex.find_path("doc.tex", FileFormat::TeX, false).as_ref(),
            Some(&first)
        );
        fs::rename(&first, &renamed).unwrap();
        assert!(tex
            .find_raw_paths("doc.tex", FileFormat::TeX, false, true)
            .eq([first.as_path(), last.as_path()]));
        assert_eq!(tex.path_search(&path, "doc.tex", false), Some(first));
        assert!(tex
            .find_paths("doc.tex", FileFormat::TeX, false, true)
            .eq([renamed.clone(), last.clone()]));
        fs::remove_file(renamed).unwrap();
        assert_eq!(
            tex.find_raw_path("doc.tex", FileFormat::TeX, true).as_ref(),
            Some(&last)
        );
        assert_eq!(tex.find_path("doc.tex", FileFormat::TeX, true), Some(last));
    }
}

#[cfg(windows)]
#[test]
fn windows_short_names_and_mixed_case_expand_to_disk_spelling() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let tree = windows_path_tree("short-names");
    let file = "Long Directory Name/子目录/MixedCase Document.tex";
    tree.write(file, "");
    let tex = CPathSea::builder().standalone().build().unwrap();
    let original = tree.0.join(file);
    let expected = tex
        .find_file(original.to_str().unwrap(), FileFormat::TeX, false)
        .unwrap();
    assert!(expected.ends_with(file));
    let mixed = tree
        .0
        .join("LONG DIRECTORY NAME/子目录/mixedcase document.TEX");
    assert_eq!(
        tex.find_file(mixed.to_str().unwrap(), FileFormat::TeX, false),
        Some(expected.clone())
    );

    let input: Vec<_> = original.as_os_str().encode_wide().chain([0]).collect();
    let mut output = [0u16; 1024];
    // SAFETY: input is NUL-terminated and output is writable for the supplied length.
    let count =
        unsafe { GetShortPathNameW(input.as_ptr(), output.as_mut_ptr(), output.len() as u32) }
            as usize;
    assert!(
        count > 0 && count < output.len(),
        "{:?}",
        std::io::Error::last_os_error()
    );
    let short = String::from_utf16(&output[..count]).unwrap();
    if std::path::Path::new(&short) == original {
        eprintln!("No 8.3 alias on this volume");
        return;
    }
    assert_eq!(
        tex.find_file(&short, FileFormat::TeX, false),
        Some(expected)
    );
    let raw = tex.find_raw_path(&short, FileFormat::TeX, false).unwrap();
    assert_eq!(raw, std::path::Path::new(&short));
    fs::File::open(raw).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_format_hits_keep_link_names() {
    let tree = windows_path_tree("link-names");
    tree.write("Target/tex/latex/Doc.tex", "");
    let tex = CPathSea::builder().standalone().build().unwrap();
    let check = |alias: &str| {
        let input = format!("{}/{alias}/tex/latex/Doc.tex", tree.text());
        let hit = tex.find_file(&input, FileFormat::TeX, false).unwrap();
        assert!(
            hit.ends_with(&format!("/{alias}/tex/latex/Doc.tex")),
            "{hit}"
        );
    };
    let result = std::process::Command::new("cmd.exe")
        .current_dir(&tree.0)
        .args(["/d", "/c", "mklink", "/J", "Junction", "Target"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    check("Junction");
    match std::os::windows::fs::symlink_dir("Target", tree.0.join("Symlink")) {
        Ok(()) => check("Symlink"),
        Err(error) if error.raw_os_error() == Some(1314) => eprintln!("No symlink privilege"),
        Err(error) => panic!("{error}"),
    }
}

fn tex_live_root() -> PathBuf {
    std::env::var_os("CPATHSEA_TEST_TEXLIVE")
        .expect("set CPATHSEA_TEST_TEXLIVE to the TeX Live installation root")
        .into()
}

fn kpsewhich() -> PathBuf {
    cpathsea_test_support::tex_live_bin(&tex_live_root())
        .unwrap()
        .join(format!("kpsewhich{}", std::env::consts::EXE_SUFFIX))
}

#[test]
#[ignore = "requires a full TeX Live installation with kpsewhich"]
fn native_tex_live() {
    let root = tex_live_root();
    let exe = kpsewhich();
    let reference = |args: &[&str]| {
        let output = std::process::Command::new(&exe)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let instances = [false, true].map(|parallel| {
        CPathSea::builder()
            .tex_live(&root)
            .program("kpsewhich")
            .parallel(parallel)
            .build()
            .unwrap()
    });
    for input in [
        "a,b;{a,b}{c,d};a{b,c{d,e}}{1,2};${unknown}foo",
        "$TEXMF/tex/{$progname,generic,latex,}//",
        "!!~/abc;{~,~/texmf}/foo",
    ] {
        let input = if cfg!(windows) {
            input.to_owned()
        } else {
            input.replace(';', ":")
        };
        let expected = reference(&[&format!("-expand-braces={input}")]);
        assert_path_list(&instances[0].brace_expand(&input), &expected[0], &input);
    }
    for (format, name) in [
        (FileFormat::TeX, "hyphen.cfg"),
        (FileFormat::TeX, "language.dat"),
        (FileFormat::TeX, "README"),
        (FileFormat::TeX, "plain.tex"),
        (FileFormat::TeX, "article.cls"),
        (FileFormat::TeX, "color.sty"),
        #[cfg(windows)]
        (FileFormat::TeX, "LiCeNsE"),
        #[cfg(windows)]
        (FileFormat::TeX, "./sRC/TeX_fIlE.rS"),
        (FileFormat::TeX, "hyphen.tex"),
        (FileFormat::Tfm, "cmr10.tfm"),
        (FileFormat::OpenType, "lmroman10-regular.otf"),
        (FileFormat::Cnf, "texmf.cnf"),
    ] {
        let expected = if format == FileFormat::TeX {
            reference(&["-all", "-format=tex", name])
        } else {
            reference(&["-all", name])
        };
        for instance in &instances {
            assert_eq!(
                instance
                    .find_file_generic(name, format, false, true)
                    .collect::<Vec<_>>(),
                expected,
                "{name}"
            );
            assert_eq!(
                instance.find_file(name, format, false).as_ref(),
                expected.first(),
                "{name}"
            );
        }
    }
}

fn assert_path_list(actual: &str, reference: &str, label: &str) {
    let separator = if cfg!(windows) { ';' } else { ':' };
    assert_eq!(actual, reference.replace(separator, ";"), "{label}");
}

#[test]
#[ignore = "requires kpsewhich; starts one process per format"]
fn native_format_paths() {
    let exe = kpsewhich();
    let tex = CPathSea::builder()
        .tex_live(tex_live_root())
        .program("kpsewhich")
        .build()
        .unwrap();
    for &(format, name, _) in cpathsea::kpsewhich::FORMATS {
        if format == FileFormat::Woff {
            continue;
        }
        let output = std::process::Command::new(&exe)
            .arg(format!("--show-path={name}"))
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected = String::from_utf8(output.stdout).unwrap();
        assert_path_list(
            tex.init_format(format),
            expected.trim_end_matches(['\r', '\n']),
            name,
        );
    }
}

#[test]
#[ignore = "local release-mode timing, requires TeX Live"]
fn timing_tex_live() {
    use std::{hint::black_box, time::Instant};
    let start = Instant::now();
    let instance = CPathSea::builder()
        .tex_live(tex_live_root())
        .program("kpsewhich")
        .build()
        .unwrap();
    assert!(instance
        .find_file("plain.tex", FileFormat::TeX, false)
        .is_some());
    eprintln!(
        "first query including initialization: {:?}",
        start.elapsed()
    );
    for name in ["plain.tex", "article.cls", "cpathsea-no-such-file.tex"] {
        let start = Instant::now();
        for _ in 0..200 {
            black_box(instance.find_file(name, FileFormat::TeX, false));
        }
        eprintln!("{name}: {:?}", start.elapsed() / 200);
    }
}

#[test]
fn mapped_font_names() {
    let tree = Tree::new("fontmap");
    tree.write("texfonts.map", "include extras.map\nsecond alias\n");
    tree.write(
        "extras.map",
        "include texfonts.map\nfirst alias % ignored\n",
    );
    tree.write("first.tfm", "");
    tree.write("second.tfm", "");
    let instance = CPathSea::builder()
        .standalone()
        .search_root(&tree.0)
        .build()
        .unwrap();
    assert_eq!(
        instance
            .find_paths("alias", FileFormat::Tfm, false, true)
            .collect::<Vec<_>>(),
        [tree.0.join("first.tfm"), tree.0.join("second.tfm")]
    );
}

#[test]
fn file_policy_and_instance_overrides() {
    use cpathsea::FileSecurity;
    let mut instance = CPathSea::builder()
        .standalone()
        .variable("TEXINPUTS", "before")
        .build()
        .unwrap();
    assert!(instance.out_name_ok("work/result.log"));
    assert!(!instance.out_name_ok("../result.log"));
    assert!(instance.in_name_ok("../result.tex"));
    assert_eq!(instance.init_format(FileFormat::TeX), "before");
    instance.apply_cnf_line("TEXINPUTS=after");
    assert_eq!(instance.init_format(FileFormat::TeX), "after");
}

#[test]
fn stale_index_and_disk_fallback() {
    let tree = Tree::new("stale");
    tree.write("ls-R", "./:\nknown.tex\n");
    tree.write("fresh.tex", "");
    let mut instance = CPathSea::builder()
        .standalone()
        .search_root(&tree.0)
        .build()
        .unwrap();
    assert!(instance
        .find_file("fresh.tex", FileFormat::TeX, false)
        .is_none());
    assert!(instance
        .find_raw_path("fresh.tex", FileFormat::TeX, false)
        .is_none());
    assert_eq!(
        instance.find_raw_path("fresh.tex", FileFormat::TeX, true),
        Some(tree.0.join("fresh.tex"))
    );
    assert!(instance
        .find_file("fresh.tex", FileFormat::TeX, true)
        .is_some());
    tree.write("ls-R", "./:\nknown.tex\nfresh.tex\n");
    instance.reset_search();
    assert!(instance
        .find_file("fresh.tex", FileFormat::TeX, false)
        .is_some());
}

#[test]
fn unicode_directory_and_index_names_remain_distinct() {
    let tree = Tree::new("directory");
    tree.write("Ｆonts/Ａ.woff", "");
    tree.write("ls-R", "./:\nＦonts\nls-R\n./Ｆonts:\nＡ.woff\n");
    let instance = CPathSea::builder()
        .standalone()
        .search_root(&tree.0)
        .build()
        .unwrap();
    for prefix in ["", "!!"] {
        let exact = format!("{prefix}{}/Ｆonts", tree.text());
        let ascii = format!("{prefix}{}/Fonts", tree.text());
        assert_eq!(
            instance.path_search(&exact, "Ａ.woff", true),
            Some(tree.0.join("Ｆonts/Ａ.woff"))
        );
        assert!(instance.path_search(&exact, "A.woff", true).is_none());
        assert!(instance.path_search(&ascii, "Ａ.woff", true).is_none());
    }
}

#[test]
fn invalid_database_is_not_partially_indexed() {
    let tree = Tree::new("invalid");
    tree.write("ls-R", b"./:\nknown.tex\n\xff\n");
    let instance = CPathSea::builder()
        .standalone()
        .search_root(&tree.0)
        .build()
        .unwrap();
    assert!(instance.path_db().is_empty());
}

#[test]
fn glyph_priority_and_tolerance() {
    use cpathsea::{bitmap_tolerance, GlyphSource};
    let tree = Tree::new("glyph");
    for file in [
        "first/dpi600/sample.pk",
        "second/sample.600pk",
        "first/sample.600gf",
        "first/exact.598pk",
        "first/exact.600gf",
        "first/approx.598gf",
        "first/approx.599pk",
        "first/dpi601/中文.pk",
    ] {
        tree.write(file, "");
    }
    assert!(bitmap_tolerance(598, 600));
    assert!(!bitmap_tolerance(597, 600));
    for parallel in [false, true] {
        let cpse = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .variable("GLYPHFONTS", format!("{}/{{first,second}}", tree.text()))
            .build()
            .unwrap();
        let glyph = cpse
            .find_glyph("sample", 600, FileFormat::AnyGlyph)
            .unwrap();
        assert_eq!(glyph.path, tree.0.join("second/sample.600pk"));
        assert_eq!(glyph.format, FileFormat::Pk);
        assert_eq!(glyph.source, GlyphSource::Normal);
        assert_eq!(
            cpse.find_gf("sample", 600).unwrap().path,
            tree.0.join("first/sample.600gf")
        );
        assert_eq!(
            cpse.find_glyph("exact", 600, FileFormat::AnyGlyph)
                .unwrap()
                .format,
            FileFormat::Gf
        );
        assert_eq!(
            cpse.find_glyph("approx", 600, FileFormat::AnyGlyph)
                .unwrap()
                .dpi,
            598
        );
        assert_eq!(cpse.find_pk("中文", 600).unwrap().dpi, 601);
        assert!(cpse.find_pk("missing", 600).is_none());
    }
}

#[test]
fn glyph_map_and_fallback() {
    use cpathsea::GlyphSource;
    let tree = Tree::new("fallback");
    tree.write("texfonts.map", "real alias\n");
    for file in [
        "real.600pk",
        "real.300pk",
        "last.300pk",
        "both.300pk",
        "both.500pk",
    ] {
        tree.write(file, "");
    }
    let cpse = CPathSea::builder()
        .program("reader")
        .standalone()
        .search_root(&tree.0)
        .fallback_font("last")
        .fallback_resolutions([200, 300])
        .variable("TEXSIZES", "100")
        .variable("READERSIZES", "300;500")
        .build()
        .unwrap();
    let mapped = cpse.find_pk("alias", 600).unwrap();
    assert_eq!(mapped.name, "real");
    assert_eq!(mapped.source, GlyphSource::Alias);
    let fallback = cpse.find_pk("alias", 320).unwrap();
    assert_eq!(fallback.dpi, 300);
    assert_eq!(fallback.source, GlyphSource::FallbackResolution);
    assert_eq!(cpse.find_pk("both", 400).unwrap().dpi, 300);
    assert_eq!(cpse.find_pk("both", 490).unwrap().dpi, 500);
    let last = cpse.find_pk("missing", 600).unwrap();
    assert_eq!(last.name, "last");
    assert_eq!(last.dpi, 300);
    assert_eq!(last.source, GlyphSource::FallbackFont);
}

#[test]
fn glyph_index_before_disk() {
    let tree = Tree::new("glyph-index");
    tree.write("ls-R", "./mode/dpi600:\nindexed.pk\n");
    tree.write("mode/indexed.600pk", "");
    tree.write("mode/dpi600/indexed.pk", "");
    tree.write("mode/fresh.600pk", "");
    let cpse = CPathSea::builder()
        .standalone()
        .search_root(&tree.0)
        .bitmap_mode("mode")
        .variable("PKFONTS", format!("{}/$MAKETEX_MODE//", tree.text()))
        .build()
        .unwrap();
    assert_eq!(
        cpse.find_pk("indexed", 600).unwrap().path,
        tree.0.join("mode/dpi600/indexed.pk")
    );
    assert_eq!(
        cpse.find_pk("fresh", 600).unwrap().path,
        tree.0.join("mode/fresh.600pk")
    );
}

#[test]
#[ignore = "requires kpsewhich with PK and GF support"]
fn native_glyphs() {
    let exe = kpsewhich();
    let tree = Tree::new("glyph-reference");
    for file in [
        "direct.600pk",
        "dpi600/direct.pk",
        "dpi600/nested.pk",
        "600/dos.pk",
        "approx.598pk",
        "approx.599pk",
        "generic.600gf",
    ] {
        tree.write(file, "");
    }
    let root = tree.text();
    let instance = CPathSea::builder()
        .standalone()
        .variable("PKFONTS", &root)
        .variable("GFFONTS", &root)
        .build()
        .unwrap();
    for (name, format) in [
        ("direct", FileFormat::Pk),
        ("nested", FileFormat::Pk),
        #[cfg(windows)]
        ("dos", FileFormat::Pk),
        ("approx", FileFormat::Pk),
        ("generic", FileFormat::Gf),
    ] {
        let reference = std::process::Command::new(&exe)
            .env("PKFONTS", &root)
            .env("GFFONTS", &root)
            .args([
                "-no-mktex=pk",
                "-dpi=600",
                if format == FileFormat::Pk {
                    "-format=pk"
                } else {
                    "-format=gf"
                },
                name,
            ])
            .output()
            .unwrap();
        assert!(
            reference.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&reference.stderr)
        );
        let expected = String::from_utf8(reference.stdout).unwrap();
        let actual = instance.find_glyph(name, 600, format).unwrap();
        assert_eq!(actual.path, PathBuf::from(expected.trim_end()), "{name}");
    }
}

#[test]
fn search_stops_at_the_requested_item() {
    let tree = Tree::new("lazy");
    tree.write("ls-R", "./one:\nsample.tex\n./two:\nsample.tex\n");
    for parallel in [false, true] {
        let instance = CPathSea::builder()
            .standalone()
            .search_root(&tree.0)
            .parallel(parallel)
            .build()
            .unwrap();
        let mut paths = instance.find_paths("sample", FileFormat::TeX, true, true);
        tree.write("one/sample.tex", "");
        tree.write("two/sample.tex", "");
        assert_eq!(paths.next(), Some(tree.0.join("one/sample.tex")));
        fs::remove_file(tree.0.join("two/sample.tex")).unwrap();
        assert_eq!(paths.next(), None);
        let first = tree.text() + "/one/sample.tex";
        let names = std::iter::once(first.as_str()).chain(std::iter::once_with(|| -> &str {
            panic!("read past first absolute hit")
        }));
        let mut search = cpathsea::PathSearcher::new(&instance, ".", names, true);
        assert!(search.next().unwrap().ends_with("/one/sample.tex"));
        fs::remove_file(tree.0.join("one/sample.tex")).unwrap();
    }
}

#[test]
fn recursive_expansion_is_lazy_and_never_caches_files() {
    let tree = Tree::new("recursive-expansion");
    tree.write("base/first.tex", "");
    tree.write("base/sub/first.tex", "");
    let path = format!("{}/base//", tree.text());
    for parallel in [false, true] {
        let mut tex = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .build()
            .unwrap();
        assert_eq!(
            tex.path_search(&path, "first.tex", false),
            Some(tree.0.join("base/first.tex"))
        );
        for _ in 0..2 {
            assert!(tex.all_path_search(&path, "first.tex").eq([
                tree.0.join("base/first.tex"),
                tree.0.join("base/sub/first.tex"),
            ]));
        }
        assert!(tex.path_search(&path, "new.tex", false).is_none());
        tree.write("base/sub/new.tex", "");
        assert_eq!(
            tex.path_search(&path, "new.tex", false),
            Some(tree.0.join("base/sub/new.tex"))
        );
        fs::remove_file(tree.0.join("base/sub/new.tex")).unwrap();
        assert!(tex.path_search(&path, "new.tex", false).is_none());
        let absent = format!("{}/missing/{parallel}//", tree.text());
        assert!(tex.element_dirs(&absent).next().is_none());
        tree.write(&format!("missing/{parallel}/added.tex"), "");
        assert!(tex.element_dirs(&absent).next().is_none());
        tex.reset_search();
        assert!(tex.path_search(&absent, "added.tex", false).is_some());
    }
}

#[test]
fn concurrent_recursive_search_keeps_element_order() {
    let tree = Tree::new("recursive-order");
    tree.write("first/sub/doc.tex", "");
    tree.write("second/sub/doc.tex", "");
    let path = format!("{0}/none//;{0}/second//;{0}/first//", tree.text());
    let expected = [
        tree.0.join("second/sub/doc.tex"),
        tree.0.join("first/sub/doc.tex"),
    ];
    let tex = CPathSea::builder()
        .standalone()
        .parallel(true)
        .build()
        .unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..3 {
                    assert!(tex
                        .all_path_search(&path, "doc.tex")
                        .eq(expected.iter().cloned()));
                }
            });
        }
    });
}

#[test]
fn lazy_disk_and_explicit_path() {
    let tree = Tree::new("lazy-disk");
    tree.write("first/doc.tex", "");
    let path = format!("{}/first;{}/later//", tree.text(), tree.text());
    let instance = CPathSea::builder()
        .standalone()
        .variable("TEXINPUTS", &path)
        .build()
        .unwrap();
    let mut files = instance.find_paths("doc", FileFormat::TeX, true, true);
    let mut cli =
        cpathsea::kpsewhich::search_expanded_path(&instance, &path, "doc.tex", true, true);
    assert_eq!(files.next(), Some(tree.0.join("first/doc.tex")));
    assert!(cli.next().unwrap().ends_with("/first/doc.tex"));
    tree.write("later/child/doc.tex", "");
    assert_eq!(files.next(), Some(tree.0.join("later/child/doc.tex")));
    assert!(cli.next().unwrap().ends_with("/later/child/doc.tex"));
    assert_eq!(
        instance.path_search(&path, "doc.tex", true),
        Some(tree.0.join("first/doc.tex"))
    );
    assert_eq!(instance.all_path_search(&path, "doc.tex").count(), 2);
    for all in [false, true] {
        let expected = instance
            .all_path_search(&path, "doc.tex")
            .take(if all { 2 } else { 1 })
            .map(|hit| cpathsea::kpsewhich::output(&hit).unwrap());
        assert!(instance
            .path_search_utf8(&path, "doc.tex", true, all)
            .eq(expected));
    }
    assert_eq!(
        instance
            .path_search_list(&path, ["missing", "doc.tex"], true, false)
            .count(),
        1
    );
}

#[test]
fn configuration_and_public_queries() {
    let tree = Tree::new("public");
    tree.write("texmf-dist/web2c/texmf.cnf", "TEXMFROOT = $SELFAUTOPARENT\nTEXINPUTS = $TEXMFROOT/inputs\nTEXINPUTS.alt = $TEXMFROOT/other\n");
    tree.write("inputs/foo.extra", "abc");
    let file = tree.0.join("texmf-dist/web2c/texmf.cnf");
    let mut instance = CPathSea::builder()
        .standalone()
        .variable("TEXMFCNF", file.to_str().unwrap())
        .build()
        .unwrap();
    assert_eq!(instance.config_files(), &[file]);
    assert_eq!(instance.var_value("SELFAUTOPARENT").unwrap(), tree.text());
    instance.set_suffixes(FileFormat::TeX, false, [".extra"]);
    assert_eq!(
        instance
            .open_file("foo", FileFormat::TeX)
            .unwrap()
            .metadata()
            .unwrap()
            .len(),
        3
    );
    instance.reset_program_name("alt");
    assert_eq!(
        instance.init_format(FileFormat::TeX),
        tree.text() + "/other"
    );
    assert_eq!(
        instance.init_format_return_varlist(FileFormat::Pk),
        "PKFONTS TEXPKS GLYPHFONTS TEXFONTS"
    );
    instance.set_variable("TEX_HUSH", "special;lostchars");
    assert!(instance.tex_hush("special"));
    assert!(!instance.tex_hush("specials"));
    instance.set_variable("DEMOFONTS", "custom");
    instance.init_prog("DEMO", 600, Some("ljfour"), None);
    assert_eq!(instance.init_format(FileFormat::Tfm), "custom");
    instance.set_variable("TEXMFVAR", tree.text());
    let output = tree.text() + "/test.log";
    assert!(!instance.out_name_ok_silent(&output));
    assert!(instance.out_name_ok_silent_extended(&output));
    assert_eq!(cpathsea::magstep_fix(719, 600), 720);
    assert_eq!(cpathsea::magstep_fix(501, 600), 500);
}

#[test]
fn order_across_long_search_paths() {
    use std::fmt::Write;
    let tree = Tree::new("windows");
    let mut path = String::new();
    let mut index = String::new();
    let hits = [64, 65, 67, 133];
    for number in 0..135 {
        write!(path, "!!{}/{number};", tree.text()).unwrap();
        if hits.contains(&number) {
            tree.write(&format!("{number}/doc.tex"), "");
            writeln!(index, "./{number}:\ndoc.tex").unwrap();
        }
    }
    tree.write("ls-R", index);
    let expected = hits.map(|number| tree.0.join(format!("{number}/doc.tex")));
    for parallel in [false, true] {
        let instance = CPathSea::builder()
            .standalone()
            .parallel(parallel)
            .search_root(&tree.0)
            .variable("TEXINPUTS", &path)
            .build()
            .unwrap();
        assert_eq!(
            instance
                .find_path("doc.tex", FileFormat::TeX, false)
                .as_ref(),
            expected.first()
        );
        assert!(instance
            .find_paths("doc.tex", FileFormat::TeX, false, true)
            .eq(expected.iter().cloned()));
    }
}

#[test]
fn first_cnf_file_controls_configuration_search() {
    let tree = Tree::new("first-config");
    let first = tree.0.join("配置/texmf.cnf");
    tree.write("配置/texmf.cnf", "DIR = extra\nTEXMFCNF = wrong\nTEXMFCNF.demo = .;{$DIR,other};extra/texmf.cnf\nORDER = first\n");
    tree.write(
        "配置/extra/texmf.cnf",
        "ORDER = second\nSECOND = extra\nTEXMFCNF.demo = wrong\n",
    );
    tree.write("配置/other/texmf.cnf", "SECOND = other\nTHIRD = yes\n");
    tree.write("配置/wrong/texmf.cnf", "WRONG = yes\n");
    let tex = CPathSea::builder()
        .standalone()
        .program("demo")
        .first_cnf_file(&first)
        .build()
        .unwrap();
    assert_eq!(
        tex.config_files(),
        &[
            first.clone(),
            tree.0.join("配置/extra/texmf.cnf"),
            tree.0.join("配置/other/texmf.cnf")
        ]
    );
    for (key, expected) in [("ORDER", "first"), ("SECOND", "extra"), ("THIRD", "yes")] {
        assert_eq!(tex.var_value(key).as_deref(), Some(expected));
    }
    assert_eq!(tex.var_value("WRONG"), None);
    let other = CPathSea::from_first_cnf_file(&first).unwrap();
    assert_eq!(
        other.config_files(),
        &[first, tree.0.join("配置/wrong/texmf.cnf")]
    );
    assert_eq!(other.cnf_hash().get("WRONG").unwrap(), "yes");
}

#[test]
fn first_cnf_can_select_an_installation() {
    let tree = Tree::new("bootstrap-root");
    tree.write("texmf.cnf", "TEXMFROOT = selected\n");
    tree.write("selected/texmf.cnf", "ORDER = local\n");
    tree.write(
        "selected/texmf-dist/web2c/texmf.cnf",
        "TEXMFROOT = $SELFAUTOPARENT\nTEXINPUTS = $TEXMFROOT/tex//\nORDER = dist\n",
    );
    tree.write("selected/tex/sub/test.tex", "");
    let first = tree.0.join("texmf.cnf");
    let build = || {
        CPathSea::builder()
            .standalone()
            .first_cnf_file(&first)
            .build()
            .unwrap()
    };
    let tex = build();
    assert_eq!(tex.config_files().len(), 3);
    assert_eq!(tex.cnf_hash().get("ORDER").unwrap(), "local");
    assert_eq!(
        tex.find_path("test.tex", FileFormat::TeX, true),
        Some(tree.0.join("selected/tex/sub/test.tex"))
    );
    tree.write("texmf.cnf", "TEXMFCNF = selected/texmf-dist/web2c\n");
    let tex = build();
    assert_eq!(tex.config_files().len(), 2);
    assert_eq!(tex.cnf_hash().get("ORDER").unwrap(), "dist");
    assert_eq!(
        tex.find_path("test.tex", FileFormat::TeX, true),
        Some(tree.0.join("selected/tex/sub/test.tex"))
    );
}

#[test]
fn first_cnf_errors_do_not_fall_back() {
    use std::io::ErrorKind;
    let tree = Tree::new("bootstrap-errors");
    let file = tree.0.join("texmf.cnf");
    let builder = || CPathSea::builder().first_cnf_file(&file);
    assert_eq!(builder().build().err().unwrap().kind(), ErrorKind::NotFound);
    assert_eq!(
        builder().config_file(&file).build().err().unwrap().kind(),
        ErrorKind::InvalidInput
    );
    tree.write("texmf.cnf", b"\xff");
    assert_eq!(
        builder().build().err().unwrap().kind(),
        ErrorKind::InvalidData
    );
    tree.write("texmf.cnf", "TEXMFCNF = more\n");
    tree.write("more/texmf.cnf", b"\xff");
    assert_eq!(
        builder().build().err().unwrap().kind(),
        ErrorKind::InvalidData
    );
}
