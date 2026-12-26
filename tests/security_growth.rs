//! How much memory `diff` takes for security changes, in every format (#280).
//!
//! Requirements are inherited, so a small document can pair thousands of
//! schemes with thousands of operations. This counts allocated bytes instead of
//! seconds: they are the same on every machine, and a list built or a text
//! written per pair shows up in them.
#![cfg(feature = "cli")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::Parser;
use vimanam::cli::{Cli, run};

struct Counting;

/// Of all threads: a diff starts some of its own.
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

/// Held by the test that runs.
static ALONE: Mutex<()> = Mutex::new(());

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATED.fetch_add(size, Ordering::Relaxed);
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const FORMATS: [&[&str]; 6] = [
    &[],
    &["--format", "json"],
    &["--format", "json", "--contract", "1"],
    &["--format", "sarif"],
    &["--format", "github"],
    &["--format", "junit"],
];

/// A document whose `security` is `inherited`, with `count` operations; `own`
/// writes the requirement of each.
fn document(
    schemes: &str,
    inherited: &str,
    count: usize,
    own: impl Fn(usize) -> Option<String>,
) -> String {
    let mut paths = String::new();
    for i in 0..count {
        let own = own(i).map(|own| format!(r#""security":{own},"#));
        let comma = if i > 0 { "," } else { "" };
        let own = own.unwrap_or_default();
        write!(
            paths,
            r#"{comma}"/p{i}":{{"get":{{{own}"responses":{{}}}}}}"#
        )
        .unwrap();
    }
    format!(
        r#"{{"openapi":"3.1.0","info":{{"title":"T","version":"1"}},"components":{{"securitySchemes":{{{schemes}}}}},"security":{inherited},"paths":{{{paths}}}}}"#
    )
}

fn joined(count: usize, item: impl Fn(usize) -> String) -> String {
    (0..count).map(item).collect::<Vec<_>>().join(",")
}

/// Bytes allocated by one run, and bytes that it writes.
fn cost(old: &str, new: &str, format: &[&str]) -> (usize, usize) {
    let dir = tempfile::tempdir().unwrap();
    let paths = [("old.json", old), ("new.json", new)].map(|(name, text)| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    });
    let args = ["vimanam", "diff", &paths[0], &paths[1]];
    let cli = Cli::try_parse_from(args.iter().chain(format)).unwrap();
    let mut out = Vec::new();
    let before = ALLOCATED.load(Ordering::Relaxed);
    run(&cli, &mut out, &mut |_| ()).unwrap();
    (ALLOCATED.load(Ordering::Relaxed) - before, out.len())
}

/// Files of twice the size take about twice the memory, and make reports of about
/// twice the size.
#[test]
fn memory_grows_with_the_files_in_every_format() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    const BEARER: &str = r#"{"type":"http","scheme":"bearer"}"#;
    type Shape = fn(usize) -> (String, String);
    let shapes: [(&str, Shape); 4] = [
        ("many alternatives", |n| {
            let all = joined(n, |i| format!(r#"{{"s{i}":[]}}"#));
            (
                document("", &format!("[{all}]"), n, |_| None),
                document("", "[]", n, |i| Some(format!(r#"[{{"s{i}":[]}}]"#))),
            )
        }),
        ("many schemes in one", |n| {
            let all = joined(n, |i| format!(r#""s{i}":[]"#));
            (
                document("", &format!("[{{{all}}}]"), n, |_| None),
                document("", "[]", n, |i| Some(format!(r#"[{{"s{i}":[]}}]"#))),
            )
        }),
        ("many scopes", |n| {
            let all = joined(n, |i| format!(r#""r{i}""#));
            (
                document("", &format!(r#"[{{"s":[{all}]}}]"#), n, |_| None),
                document("", "[]", n, |i| Some(format!(r#"[{{"s":["r{i}"]}}]"#))),
            )
        }),
        ("all perhaps renamed", |n| {
            let all = joined(n, |i| format!(r#"{{"a{i}":[]}}"#));
            let declared = |prefix| joined(n, |i| format!(r#""{prefix}{i}":{BEARER}"#));
            (
                document(&declared("a"), &format!("[{all}]"), n, |_| None),
                document(&declared("b"), "[]", n, |i| {
                    Some(format!(r#"[{{"b{i}":[]}}]"#))
                }),
            )
        }),
    ];
    // Two sizes that are compared scheme by scheme, and two that are not.
    for ((name, shape), sizes) in shapes
        .iter()
        .flat_map(|shape| [[160, 480], [520, 1_040]].map(|sizes| (shape, sizes)))
    {
        let [small, large] = sizes.map(shape);
        // The product of the two sizes would be over it by half, at least.
        let most = 1.3 * sizes[1] as f64 / sizes[0] as f64;
        for format in FORMATS {
            let (few, short) = cost(&small.0, &small.1, format);
            let (many, long) = cost(&large.0, &large.1, format);
            let ratios = (many as f64 / few as f64, long as f64 / short as f64);
            assert!(
                ratios.0 < most && ratios.1 < most,
                "{name} {sizes:?} {format:?}: {ratios:?}"
            );
            // Back again, where the new document inherits.
            if format.len() > 2 || sizes[1] > 1_000 {
                continue;
            }
            let (few, _) = cost(&small.1, &small.0, format);
            let (many, _) = cost(&large.1, &large.0, format);
            let ratio = many as f64 / few as f64;
            assert!(ratio < most, "{name}, back, {sizes:?} {format:?}: {ratio}");
        }
    }
}

/// What one operation adds is bounded, however much it inherits from.
#[test]
fn an_operation_costs_little_in_every_format() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // The largest requirement whose names a record still repeats, one that is
    // compared scheme by scheme, and long names.
    for (schemes, length) in [(40, 1), (500, 1), (2, 5_000)] {
        let name = |i| format!("{}{i}", "n".repeat(length));
        let side = |count, scope: &str| {
            let all = joined(schemes, |i| format!(r#"{{"{}":["{scope}"]}}"#, name(i)));
            document("", &format!("[{all}]"), count, |_| None)
        };
        for format in FORMATS {
            let [(few, short), (many, long)] =
                [100, 300].map(|count| cost(&side(count, "old"), &side(count, "new"), format));
            let (allocated, written) = ((many - few) / 200, (long - short) / 200);
            assert!(
                allocated < 60_000 && written < 4_000,
                "{schemes} of {length}, {format:?}: {allocated} allocated, {written} written"
            );
        }
    }
}
