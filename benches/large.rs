use cpathsea::{db::EntryRef, CPathSea, FileFormat};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use std::{fs, hint::black_box, path::PathBuf, time::Duration};

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const PLAIN: &str = "tex/plain/base/plain.tex";
const HYPHEN: [&str; 3] = [
    "tex/cslatex/base/hyphen.cfg",
    "tex/generic/babel/hyphen.cfg",
    "tex/lambda/antomega/hyphen.cfg",
];
const MISSING: &str = "cpathsea-absent-271828.tex";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("cpathsea-large-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let tree = Self(root);
        fs::copy("tests/ls-R-large", tree.0.join("ls-R")).unwrap();
        for relative in [PLAIN].into_iter().chain(HYPHEN) {
            let path = tree.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
        tree
    }

    fn instance(&self, parallel: bool, elements: usize) -> CPathSea {
        let root = self.0.to_str().unwrap().replace('\\', "/");
        let path = (1..elements)
            .map(|index| format!("!!{root}/tex/unmatched-{index}//"))
            .chain([format!("!!{root}/tex//")])
            .collect::<Vec<_>>()
            .join(";");
        CPathSea::builder()
            .standalone()
            .search_root(&self.0)
            .variable("TEXINPUTS", path)
            .parallel(parallel)
            .build()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn large(criterion: &mut Criterion) {
    if !std::path::Path::new("tests/ls-R-large")
        .try_exists()
        .unwrap()
    {
        eprintln!("Skipping large benchmark: copy texmf-dist/ls-R to tests/ls-R-large first");
        return;
    }
    let fixture = Fixture::new();
    let mut group = criterion.benchmark_group("ls-R-large");
    group
        .sample_size(20)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    let reference = fixture.instance(false, 1);
    let entries = reference.path_db().len();
    assert!(entries > 240_000);
    eprintln!("ls-R-large: {entries} indexed entries");
    let db = reference.path_db();
    group.bench_function("file_names", |bencher| {
        bencher.iter(|| {
            db.iter()
                .filter_map(EntryRef::file_basename)
                .map(str::len)
                .sum::<usize>()
        })
    });
    for (label, parallel) in [("load_index", false), ("load_index_parallel", true)] {
        if parallel && !cfg!(feature = "parallel") {
            continue;
        }
        let check = fixture.instance(parallel, 1);
        assert!(reference.path_db().iter().eq(check.path_db().iter()));
        group.bench_function(label, |bencher| {
            bencher.iter_batched_ref(
                || fixture.instance(parallel, 1),
                |instance| black_box(instance.path_db().len()),
                BatchSize::PerIteration,
            );
        });
    }
    let expected = HYPHEN.map(|name| fixture.0.join(name));
    for (label, parallel, elements) in [
        ("single", false, 1),
        ("serial_128", false, 128),
        ("parallel_128", true, 128),
    ] {
        if parallel && !cfg!(feature = "parallel") {
            continue;
        }
        let instance = fixture.instance(parallel, elements);
        assert_eq!(instance.parallel_enabled(), parallel);
        let first = |name| {
            instance
                .find_paths(name, FileFormat::TeX, false, false)
                .next()
        };
        let all = || {
            instance
                .find_paths("hyphen.cfg", FileFormat::TeX, false, true)
                .collect::<Vec<_>>()
        };
        assert_eq!(first("plain.tex"), Some(fixture.0.join(PLAIN)));
        assert_eq!(first(MISSING), None);
        assert_eq!(all(), expected);
        group.bench_function(format!("{label}/hit"), |bencher| {
            bencher.iter(|| first(black_box("plain.tex")))
        });
        group.bench_function(format!("{label}/miss"), |bencher| {
            bencher.iter(|| first(black_box(MISSING)))
        });
        group.bench_function(format!("{label}/all"), |bencher| bencher.iter(all));
    }
    group.finish();
}

criterion_group!(benches, large);
criterion_main!(benches);
