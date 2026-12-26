//! How much memory `diff` takes for security changes, in every format (#280).
//!
//! Requirements are inherited, so a small document can pair thousands of
//! schemes with thousands of operations. This counts allocated bytes instead of
//! seconds: they are the same on every machine, and a list built or a text
//! written per pair shows up in them.
#![cfg(feature = "cli")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::Parser;
use vimanam::cli::{Cli, run};

struct Counting;

/// Of all threads: a diff starts some of its own. All bytes ever allocated,
/// those in use, and the most that were in use at a time.
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(size: usize) {
    ALLOCATED.fetch_add(size, Ordering::Relaxed);
    let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

/// Held by the test that runs.
static ALONE: Mutex<()> = Mutex::new(());

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        add(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        add(size);
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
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

/// Counts what is written to it.
struct Written(usize);

impl Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What one run takes, in bytes.
struct Cost {
    allocated: usize,
    /// The most that is in use at a time.
    peak: usize,
    written: usize,
}

fn cost(old: &str, new: &str, format: &[&str]) -> Cost {
    let dir = tempfile::tempdir().unwrap();
    let paths = [("old.json", old), ("new.json", new)].map(|(name, text)| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    });
    let args = ["vimanam", "diff", &paths[0], &paths[1]];
    let cli = Cli::try_parse_from(args.iter().chain(format)).unwrap();
    let mut out = Written(0);
    let before = ALLOCATED.load(Ordering::Relaxed);
    let live = LIVE.load(Ordering::Relaxed);
    PEAK.store(live, Ordering::Relaxed);
    run(&cli, &mut out, &mut |_| ()).unwrap();
    Cost {
        allocated: ALLOCATED.load(Ordering::Relaxed) - before,
        peak: PEAK.load(Ordering::Relaxed) - live,
        written: out.0,
    }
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
    let shapes: [(&str, Shape); 5] = [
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
        ("flows behind one chain", |n| {
            let side = |url: &str| {
                let place = "#/components/securitySchemes";
                let flows = format!(r#""flows":{{"$ref":"{place}/c0"}}"#);
                let schemes = joined(n, |i| format!(r#""s{i}":{{"type":"oauth2",{flows}}}"#));
                let chain = joined(n, |i| format!(r#""c{i}":{{"$ref":"{place}/c{}"}}"#, i + 1));
                let end = format!(r#""c{n}":{{"password":{{"tokenUrl":"{url}"}}}}"#);
                document(
                    &format!("{schemes},{chain},{end}"),
                    r#"[{"s0":[]}]"#,
                    1,
                    |_| None,
                )
            };
            (side("a"), side("b"))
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
            let ratio = |few: Cost, many: Cost| {
                let ratio = |few: usize, many: usize| many as f64 / few as f64;
                let memory = ratio(few.allocated, many.allocated).max(ratio(few.peak, many.peak));
                (memory, ratio(few.written, many.written))
            };
            let ratios = ratio(
                cost(&small.0, &small.1, format),
                cost(&large.0, &large.1, format),
            );
            assert!(
                ratios.0 < most && ratios.1 < most,
                "{name} {sizes:?} {format:?}: {ratios:?}"
            );
            // Back again, where the new document inherits.
            if format.len() > 2 || sizes[1] > 1_000 {
                continue;
            }
            let (memory, _) = ratio(
                cost(&small.1, &small.0, format),
                cost(&large.1, &large.0, format),
            );
            assert!(
                memory < most,
                "{name}, back, {sizes:?} {format:?}: {memory}"
            );
        }
    }
}

/// Many paths can be a `$ref` to one path item, whose operations have a
/// requirement of their own: it is kept once.
#[test]
fn a_shared_path_item_keeps_its_requirements_once() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let side = |first: usize| {
        let own = joined(500, |i| format!(r#"{{"s{}":[]}}"#, first + i));
        let item = format!(r#"{{"get":{{"security":[{own}]}},"put":{{"security":[{own}]}}}}"#);
        let paths = joined(200, |i| format!(r##""/p{i}":{{"$ref":"#/x-item"}}"##));
        format!(
            r#"{{"openapi":"3.1.0","info":{{"title":"T","version":"1"}},"x-item":{item},"paths":{{{paths}}}}}"#
        )
    };
    let (old, new) = (side(0), side(1));
    for format in FORMATS {
        let Cost { peak, .. } = cost(&old, &new, format);
        assert!(peak < 10_000_000, "{format:?}: {peak} at a time");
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
            let [few, many] =
                [100, 300].map(|count| cost(&side(count, "old"), &side(count, "new"), format));
            let each = |few: usize, many: usize| many.saturating_sub(few) / 200;
            let allocated = each(few.allocated, many.allocated);
            let kept = each(few.peak, many.peak);
            let written = each(few.written, many.written);
            assert!(
                allocated < 40_000 && kept < 8_000 && written < 4_000,
                "{schemes} of {length}, {format:?}: \
                 {allocated} allocated, {kept} kept, {written} written"
            );
        }
    }
}

/// Eight thousand operations inherit forty-eight alternatives on either side,
/// of which thirty-six are the same: the largest records that repeat all of
/// it. The operations share one change, so they share what is said of it.
#[test]
fn operations_that_share_a_change_share_its_details() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    const METHODS: [&str; 8] = [
        "get", "put", "post", "delete", "options", "head", "patch", "trace",
    ];
    let side = |first: usize| {
        let name = |i: usize| char::from_u32(0x100 + (first + i) as u32).unwrap();
        let inherited = joined(48, |i| format!(r#"{{"{}":[]}}"#, name(i)));
        let mut spec = document("", &format!("[{inherited}]"), 1_000, |_| None);
        let operations = METHODS.map(|method| format!(r#""{method}":{{}}"#));
        spec = spec.replace(r#""get":{"responses":{}}"#, &operations.join(","));
        spec
    };
    let (old, new) = (side(0), side(12));
    for format in FORMATS {
        let Cost { peak, .. } = cost(&old, &new, format);
        assert!(peak < 50_000_000, "{format:?}: {peak} at a time");
    }
}
