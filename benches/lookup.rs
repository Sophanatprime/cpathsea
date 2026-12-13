use cpathsea::{path_search::output, resolve_tex_environment, FileFormat::TeX};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion, Throughput};
use std::{hint::black_box, time::Duration};

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const HIT: &str = "plain.tex";
const MULTI: &str = "color.sty";
const MISS: &str = "cpathsea-absent-271828.tex";
const BATCH: [&str; 16] = [
    "article.cls",
    "size10.clo",
    "latex.ltx",
    "fontmath.ltx",
    "amsmath.sty",
    "amstext.sty",
    "amsgen.sty",
    "amsbsy.sty",
    "graphicx.sty",
    "graphics.sty",
    "keyval.sty",
    "trig.sty",
    "graphics.cfg",
    "pdftex.def",
    "color.sty",
    "plain.tex",
];

fn consume<T>(hits: impl Iterator<Item = T>) {
    for hit in hits {
        black_box(hit);
    }
}

fn lookup(criterion: &mut Criterion) {
    let Some(builder) = resolve_tex_environment() else {
        eprintln!(
            "Skipping lookup: no compatible TeX installation beside the benchmark or on PATH"
        );
        return;
    };
    let reference = builder.program("kpsewhich").build().unwrap();
    let builder = || {
        resolve_tex_environment()
            .expect("TeX installation disappeared during benchmark")
            .program("kpsewhich")
    };
    let instance = |parallel| builder().parallel(parallel).build().unwrap();
    assert!(!reference.config_files().is_empty(), "no texmf.cnf loaded");
    let entries = reference.path_db().len();
    assert!(entries > 0, "no ls-R entries loaded");
    let hits = reference.find_paths(MULTI, TeX, false, true).count();
    assert!(hits > 1, "expected multiple hits for {MULTI}, got {hits}");
    eprintln!(
        "{}: {entries} indexed entries, {hits} hits for {MULTI}",
        reference.var_value("SELFAUTOLOC").unwrap()
    );

    let mut cold = criterion.benchmark_group("lookup/cold");
    cold.bench_function("build", |bencher| {
        bencher.iter_batched(
            builder,
            |builder| builder.build().unwrap(),
            BatchSize::PerIteration,
        )
    });
    cold.bench_function("path_db", |bencher| {
        bencher.iter_batched_ref(
            || instance(false),
            |tex| tex.path_db().len(),
            BatchSize::PerIteration,
        )
    });
    cold.bench_function("find_path", |bencher| {
        bencher.iter_batched_ref(
            || instance(false),
            |tex| tex.find_path(black_box(HIT), TeX, false),
            BatchSize::PerIteration,
        )
    });
    cold.finish();

    for (mode, parallel) in [("serial", false), ("parallel", true)] {
        if parallel && !cfg!(feature = "parallel") {
            continue;
        }
        let tex = instance(parallel);
        assert_eq!(tex.parallel_enabled(), parallel);
        let path = tex.init_format(TeX);
        for name in BATCH {
            let expected = reference
                .find_path(name, TeX, false)
                .unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(tex.find_path(name, TeX, false).as_ref(), Some(&expected));
        }
        let first = tex.find_path(HIT, TeX, false).unwrap();
        assert_eq!(tex.find_path("plain", TeX, false).as_ref(), Some(&first));
        assert_eq!(tex.path_search(path, HIT, false).as_ref(), Some(&first));
        assert_eq!(tex.find_file(HIT, TeX, false), output(&first));
        assert!(tex.find_path(MISS, TeX, false).is_none());
        assert!(tex.find_path(MISS, TeX, true).is_none());
        assert_eq!(
            tex.path_search_list(path, [MISS, HIT], false, false).next(),
            Some(first)
        );
        let expected = || reference.find_paths(MULTI, TeX, false, true);
        assert!(tex.find_paths(MULTI, TeX, false, true).eq(expected()));
        assert!(tex.all_path_search(path, MULTI).eq(expected()));
        assert!(tex
            .find_file_generic(MULTI, TeX, false, true)
            .eq(expected().map(|file| output(&file).unwrap())));

        let mut group = criterion.benchmark_group(format!("lookup/{mode}"));
        for (label, name, must_exist) in [
            ("hit", HIT, false),
            ("suffix", "plain", false),
            ("miss", MISS, false),
            ("miss_retry", MISS, true),
        ] {
            group.bench_function(format!("find_path/{label}"), |bencher| {
                bencher.iter(|| tex.find_path(black_box(name), TeX, must_exist))
            });
        }
        group.bench_function("find_file/hit", |bencher| {
            bencher.iter(|| tex.find_file(black_box(HIT), TeX, false))
        });
        group.bench_function("find_paths/all", |bencher| {
            bencher.iter(|| consume(tex.find_paths(black_box(MULTI), TeX, false, true)))
        });
        group.bench_function("find_file_generic/all", |bencher| {
            bencher.iter(|| consume(tex.find_file_generic(black_box(MULTI), TeX, false, true)))
        });
        group.bench_function("path_search/hit", |bencher| {
            bencher.iter(|| tex.path_search(path, black_box(HIT), false))
        });
        group.bench_function("all_path_search/all", |bencher| {
            bencher.iter(|| consume(tex.all_path_search(path, black_box(MULTI))))
        });
        group.bench_function("path_search_list/second", |bencher| {
            bencher.iter(|| {
                tex.path_search_list(path, black_box([MISS, HIT]), false, false)
                    .next()
            })
        });
        group.throughput(Throughput::Elements(BATCH.len() as u64));
        group.bench_function("find_path/distinct", |bencher| {
            bencher.iter_batched_ref(
                || {
                    let fresh = instance(parallel);
                    fresh.path_db();
                    fresh
                },
                |fresh| {
                    for name in black_box(&BATCH) {
                        black_box(fresh.find_path(name, TeX, false));
                    }
                },
                BatchSize::PerIteration,
            )
        });
        group.finish();
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(20)
        .warm_up_time(Duration::from_millis(400))
        .measurement_time(Duration::from_secs(1));
    targets = lookup
}
criterion_main!(benches);
