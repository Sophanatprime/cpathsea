use cpathsea::{resolve_tex_environment, FileFormat, FileSecurity};

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let cpse = resolve_tex_environment()
        .expect("unable to find TeX environment")
        .program("kpsewhich")
        .parallel(true)
        .build()
        .unwrap();

    for cnf_file in cpse.config_files() {
        println!("cnf: {}", cnf_file.display());
    }

    println!("---");

    for file in &[
        "article.cls",
        "color.sty",
        "cus.sty",
        "pgfcore.code.tex",
        "pgfcore.code",
    ] {
        if let Some(res) = cpse.find_file(*file, FileFormat::TeX, true) {
            println!(
                "TEX: {} = {}, in={:?}, out={:?}",
                file,
                res,
                cpse.in_name_ok(&res),
                cpse.out_name_ok(&res)
            );
        } else {
            println!("TEX: {} = {}", file, "<NA>");
        }
    }

    for file in &["usrguide.pdf", "usrguide", "pgfmanual.pdf"] {
        if let Some(res) = cpse.find_file(*file, FileFormat::TeXDoc, true) {
            println!(
                "DOC: {} = {}, in={:?}, out={:?}",
                file,
                res,
                cpse.in_name_ok(&res),
                cpse.out_name_ok(&res)
            );
        } else {
            println!("DOC: {} = {}", file, "<NA>");
        }
    }

    for var in &[
        "TEXMFCNF",
        "engine",
        "TEXINPUTS",
        "TEXINPUTS.latex",
        "TTFONTS",
        "TEXDOCS",
    ] {
        if let Some(res) = cpse.cnf_hash().get_key_value(*var) {
            println!("CNF: {}: {}={}", var, res.0, res.1);
        } else {
            println!("CNF: {}={}", var, "<NA>");
        }

        if let Some(res) = cpse.var_value(*var) {
            println!("VAR: {}={}", var, res);
        } else {
            println!("VAR: {}={}", var, "<NA>");
        }
    }

    let mut engine_dep: Vec<_> = cpse
        .cnf_hash()
        .iter()
        .filter_map(|e| {
            (e.0.contains(['.', '_']) || e.1.contains("engine")).then_some(e.0.to_string())
        })
        .collect();
    engine_dep.sort();
    println!("engine dep: [{}]", engine_dep.join(", "));

    for path in &["b{c,d}", "$TEXMFDIST/{pdf,xe,}tex/latex{,-dev}"] {
        println!("BRACE: {} => {}", path, cpse.brace_expand(*path));
        println!("PATH: {} => {}", path, cpse.path_expand(path.to_string()));
    }

    let timer = std::time::Instant::now();
    let cpse = resolve_tex_environment()
        .unwrap()
        .program("kpsewhich")
        .parallel(true)
        .build()
        .unwrap();
    let _ = cpse.find_file("article.cls", FileFormat::TeX, false);
    println!("builder takes: {} ms", timer.elapsed().as_millis());
    let timer = std::time::Instant::now();
    let _ = cpse.find_file("article.cls", FileFormat::TeX, true);
    println!("finder to file takes: {} us", timer.elapsed().as_micros());
    let timer = std::time::Instant::now();
    let _ = cpse.find_path("article.cls", FileFormat::TeX, true);
    println!("finder to path takes: {} us", timer.elapsed().as_micros());
    let timer = std::time::Instant::now();
    let _ = cpse.find_raw_path("article.cls", FileFormat::TeX, true);
    println!(
        "finder to raw path takes: {} us",
        timer.elapsed().as_micros()
    );
    if let Some(cnf) = cpse.find_file("texmf.cnf", FileFormat::Cnf, true) {
        let timer = std::time::Instant::now();
        let ok = cpse.out_name_ok(&cnf);
        println!(
            "texmf.cnf can be written: {:?}, takes: {} us",
            ok,
            timer.elapsed().as_micros()
        );
    }
}
