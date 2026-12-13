use criterion::{criterion_group, criterion_main, Criterion};
use mimalloc::MiMalloc;
use std::hint::black_box;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

mod b_replaces {
    use super::*;

    const PATHS1: &str = "$TEXMFDOTDIR:$TEXMF/tex/{latex,generic,}//";
    const PATHS2: &str = "$TEXMFROOT/texmf-var";
    const PATHS3: &str = "$TEXMFDOTDIR:$TEXMF/fonts/{opentype,truetype}//:$OSFONTDIR//:";

    fn replace_ascii_memchr(s: &mut str, from: u8, to: u8) -> &mut str {
        assert!(from.is_ascii() && to.is_ascii());
        let mut start = 0usize;
        while let Some(idx) = memchr::memchr(from, &s.as_bytes()[start..]) {
            // SAFETY: memchr locates an ASCII byte and its replacement is ASCII.
            unsafe {
                start += idx;
                s.as_bytes_mut()[start] = to;
                start += 1;
            }
        }
        s
    }

    pub fn compare(criterion: &mut Criterion) {
        for (index, path) in [PATHS1, PATHS2, PATHS3].into_iter().enumerate() {
            let number = index + 1;
            criterion.bench_function(&format!("replace ascii memchr {number}"), |bencher| {
                bencher.iter(|| {
                    let mut input = path.to_owned();
                    black_box(replace_ascii_memchr(&mut input, b':', b';'));
                });
            });
            criterion.bench_function(&format!("replace ascii std {number}"), |bencher| {
                bencher.iter(|| path.replace(':', ";"));
            });
        }
    }
}

mod b_find {
    use super::*;

    const PATHS: [&str; 3] = [
        "$TEXMFDOTDIR;$TEXMF/fonts/{opentype,truetype}//;$OSFONTDIR//;{a;font;path};",
        "/mnt/c/Windows/Users/root/Fonts//;/mnt/c/Windows/Fonts//;/usr/local/share/fonts//;/some/path/to/your/fonts",
        ".;{{}C:/Users/example/.texlive/texmf-config;C:/Users/example/.texlive/texmf-var;C:/Users/example/texmf;!!D:/texlive/texmf-local;!!D:/texlive/texmf-config;!!D:/texlive/texmf-var;!!D:/texlive/texmf-dist}/tex/{kpsewhich,generic,latex,}//",
    ];

    pub fn compare(criterion: &mut Criterion) {
        for (index, path) in PATHS.into_iter().enumerate() {
            let number = index + 1;
            assert!(cpathsea::PathElement::new(path, true).eq(element::PathElement::new(path)));
            criterion.bench_function(&format!("path element/{number}"), |bencher| {
                bencher.iter(|| {
                    for part in cpathsea::PathElement::new(path, true) {
                        black_box(part);
                    }
                });
            });
            criterion.bench_function(&format!("path element memchr/{number}"), |bencher| {
                bencher.iter(|| {
                    for part in element::PathElement::new(path) {
                        black_box(part);
                    }
                });
            });
        }
    }

    mod element {
        pub struct PathElement<'p> {
            path: &'p str,
            start: usize,
            finder: memchr::Memchr3<'p>,
        }

        impl PathElement<'_> {
            pub fn new(path: &str) -> PathElement<'_> {
                let finder = memchr::memchr3_iter(b';', b'{', b'}', path.as_bytes());
                PathElement {
                    path,
                    start: 0,
                    finder,
                }
            }
        }

        impl<'p> Iterator for PathElement<'p> {
            type Item = &'p str;
            fn next(&mut self) -> Option<Self::Item> {
                if self.start > self.path.len() {
                    return None;
                }

                let path_bytes = self.path.as_bytes();
                let mut end = self.path.len();
                let mut brace_level = 0;
                for index in self.finder.by_ref() {
                    let byte = path_bytes[index];
                    if byte == b';' && brace_level <= 0 {
                        end = index;
                        break;
                    } else if byte == b'{' {
                        brace_level += 1;
                    } else if byte == b'}' {
                        brace_level -= 1;
                    }
                }

                let ret = &self.path[self.start..end];
                self.start = end + 1;
                Some(ret)
            }
        }
    }
}

criterion_group!(compare, b_replaces::compare, b_find::compare);
criterion_main!(compare);
