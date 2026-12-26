use cpathsea::db::EntryRef as DbEntry;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::ops::Deref;

use strsim::normalized_damerau_levenshtein;

const EDIT_WEIGHT: u32 = 55;
const FUZZY_WEIGHT: u32 = 45;
const WEIGHT_SUM: u32 = EDIT_WEIGHT + FUZZY_WEIGHT;

const SCORE_SCALE: u32 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MatchHit<'s> {
    s: EntryRef<'s>,
    index: usize,
    score: u32,
}

struct TopK<'s> {
    k: usize,
    heap: BinaryHeap<Reverse<(u32, Reverse<usize>, EntryRef<'s>)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EntryRef<'s>(DbEntry<'s>);

impl<'s> Deref for EntryRef<'s> {
    type Target = DbEntry<'s>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl PartialOrd for EntryRef<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.basename().partial_cmp(other.basename())
    }
}
impl Ord for EntryRef<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.basename().cmp(other.basename())
    }
}
impl<'s> TopK<'s> {
    fn new(k: usize) -> Self {
        Self {
            k,
            heap: BinaryHeap::with_capacity(k),
        }
    }

    fn push(&mut self, s: EntryRef<'s>, index: usize, score: u32) {
        if self.k == 0 {
            return;
        }

        let entry = Reverse((score, Reverse(index), s));

        if self.heap.len() < self.k {
            self.heap.push(entry);
            return;
        }

        if let Some(min) = self.heap.peek() {
            if entry.0 .0 > min.0 .0 || (entry.0 .0 == min.0 .0 && entry.0 .1 > min.0 .1) {
                self.heap.pop();
                self.heap.push(entry);
            }
        }
    }

    fn merge(&mut self, other: Self) {
        for Reverse((score, index, s)) in other.heap {
            self.push(s, index.0, score);
        }
    }

    fn into_sorted_desc(self) -> Vec<MatchHit<'s>> {
        let mut out: Vec<_> = self
            .heap
            .into_iter()
            .map(|Reverse((score, Reverse(index), s))| MatchHit { s, index, score })
            .collect();

        out.sort_unstable_by(|a, b| b.score.cmp(&a.score).then_with(|| a.index.cmp(&b.index)));

        out
    }
}

struct Scorer {
    pattern: Pattern,
    matcher: Matcher,
    buffer: Vec<char>,
    max_fuzzy_score: f64,
    query_lower: String,
}

impl Scorer {
    fn new(query: &str) -> Self {
        let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);

        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut buffer = Vec::new();

        let max_fuzzy_score = pattern
            .score(Utf32Str::new(query, &mut buffer), &mut matcher)
            .unwrap_or(1)
            .max(1) as f64;

        Self {
            pattern,
            matcher,
            buffer,
            max_fuzzy_score,
            query_lower: query.to_lowercase(),
        }
    }

    fn score(&mut self, candidate: &str) -> u32 {
        if self.query_lower == candidate.to_lowercase() {
            return SCORE_SCALE;
        }

        let candidate_lower = candidate.to_lowercase();

        let edit_score = normalized_damerau_levenshtein(&self.query_lower, &candidate_lower);

        let fuzzy_score = self
            .pattern
            .score(
                Utf32Str::new(candidate, &mut self.buffer),
                &mut self.matcher,
            )
            .map(|score| (score as f64 / self.max_fuzzy_score).clamp(0.0, 1.0))
            .unwrap_or(0.0);

        let combined = (EDIT_WEIGHT as f64 * edit_score + FUZZY_WEIGHT as f64 * fuzzy_score)
            / WEIGHT_SUM as f64;

        (combined * SCORE_SCALE as f64).round() as u32
    }
}

fn top_k<'a>(
    query: &str,
    items: impl Iterator<Item = (usize, EntryRef<'a>)>,
    k: usize,
) -> Vec<MatchHit<'a>> {
    if k == 0 {
        return Vec::new();
    }
    let mut scorer = Scorer::new(query);
    let mut top = TopK::new(k);
    for (index, item) in items {
        let score = scorer.score(item.basename());
        top.push(item, index, score);
    }
    top.into_sorted_desc()
}

fn top_k_par<'a>(
    query: &str,
    items: impl ParallelIterator<Item = (usize, EntryRef<'a>)>,
    k: usize,
) -> Vec<MatchHit<'a>> {
    if k == 0 {
        return Vec::new();
    }

    let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);

    let max_fuzzy_score = {
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut buffer = Vec::new();

        pattern
            .score(Utf32Str::new(query, &mut buffer), &mut matcher)
            .unwrap_or(1)
            .max(1) as f64
    };

    let merged = items
        .fold(
            || {
                (
                    Matcher::new(Config::DEFAULT),
                    Vec::<char>::new(),
                    TopK::new(k),
                )
            },
            |(mut matcher, mut buffer, mut top), (index, item)| {
                let edit_score = normalized_damerau_levenshtein(query, item.basename());
                let fuzzy_score = pattern
                    .score(Utf32Str::new(item.basename(), &mut buffer), &mut matcher)
                    .map(|score| (score as f64 / max_fuzzy_score).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                let score = {
                    let combined = (EDIT_WEIGHT as f64 * edit_score
                        + FUZZY_WEIGHT as f64 * fuzzy_score)
                        / WEIGHT_SUM as f64;

                    (combined * SCORE_SCALE as f64).round() as u32
                };

                top.push(item, index, score);

                (matcher, buffer, top)
            },
        )
        .map(|(_, _, top)| top)
        .reduce(
            || TopK::new(k),
            |mut a, b| {
                a.merge(b);
                a
            },
        );

    merged.into_sorted_desc()
}

#[cfg(windows)]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let cpse = cpathsea::resolve_tex_environment()
        .expect("unable to find TeX environment")
        .program("kpsewhich")
        .parallel(true)
        .build()
        .unwrap();

    let mut all = HashMap::<&str, usize>::with_capacity(10_0000);
    let db = cpse.path_db();
    for basename in db.iter().filter_map(DbEntry::file_basename) {
        *all.entry(basename).or_default() += 1;
    }

    let mut same = all.iter().filter(|(_, n)| **n > 1).collect::<Vec<_>>();
    same.sort_unstable_by_key(|v| *v.1);
    println!("len: {}, with same filename: {}", all.len(), same.len());
    println!("{:?}, {:?}", same.first(), same.last());

    fn indexed_file((index, entry): (usize, DbEntry<'_>)) -> Option<(usize, EntryRef<'_>)> {
        (!entry.is_dir()).then_some((index, EntryRef(entry)))
    }

    let timer = std::time::Instant::now();
    let v = top_k_par(
        "artocle.cls",
        db.par_iter().enumerate().filter_map(indexed_file),
        5,
    );
    println!("par takes: {} ms, {:?}", timer.elapsed().as_millis(), v);

    let timer = std::time::Instant::now();
    let v = top_k(
        "artocle.cls",
        db.iter().enumerate().filter_map(indexed_file),
        5,
    );
    println!("takes: {} ms, {:?}", timer.elapsed().as_millis(), v);
}
