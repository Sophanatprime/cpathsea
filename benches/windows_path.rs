#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/filename.rs"]
mod filename;

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(windows)]
fn main() {
    use cpathsea::{resolve_tex_environment, FileFormat::TeX};
    use criterion::{Criterion, Throughput};
    use std::{hint::black_box, path::PathBuf, time::Duration};
    let Some(builder) = resolve_tex_environment() else {
        eprintln!("Skipping windows_path: no compatible TeX installation");
        return;
    };
    let tex = builder.program("kpsewhich").build().unwrap();
    let path = tex.init_format(TeX);
    let inputs = [
        "article.cls",
        "amsmath.sty",
        "graphics.cfg",
        "pdftex.def",
        "plain.tex",
        "color.sty",
    ]
    .map(|name| tex.path_search(path, name, false).unwrap());
    let mut criterion = Criterion::default()
        .sample_size(20)
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .configure_from_args();
    let mut group = criterion.benchmark_group("windows_path");
    group.throughput(Throughput::Elements(inputs.len() as u64));
    let uppercase = inputs.each_ref().map(|input| {
        let mut path = input.clone();
        path.as_mut_os_str().make_ascii_uppercase();
        path
    });
    for (case, paths) in [("original", &inputs), ("uppercase", &uppercase)] {
        for input in paths {
            let expected = filename::component_path(input.clone());
            assert_eq!(
                filename::long_path(input.clone(), None).as_os_str(),
                expected.as_os_str()
            );
        }
        for (label, restore) in [
            (
                "component",
                filename::component_path as fn(PathBuf) -> PathBuf,
            ),
            ("guarded", |path| filename::long_path(path, None)),
        ] {
            group.bench_function(format!("{case}/{label}"), |bencher| {
                bencher.iter(|| {
                    for input in black_box(paths) {
                        black_box(restore(input.clone()));
                    }
                })
            });
        }
    }
    group.finish();
    criterion.final_summary();
}

#[cfg(not(windows))]
fn main() {}
