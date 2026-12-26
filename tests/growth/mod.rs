//! Counts the memory a diff takes, for the tests of how it grows with the files.
//!
//! Allocated bytes instead of seconds: they are the same on every machine, and a
//! list built or a text written per pair shows up in them.

use std::alloc::{GlobalAlloc, Layout, System};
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
pub static ALONE: Mutex<()> = Mutex::new(());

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

pub const FORMATS: [&[&str]; 6] = [
    &[],
    &["--format", "json"],
    &["--format", "json", "--contract", "1"],
    &["--format", "sarif"],
    &["--format", "github"],
    &["--format", "junit"],
];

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
pub struct Cost {
    pub allocated: usize,
    /// The most that is in use at a time.
    pub peak: usize,
    pub written: usize,
}

pub fn cost(old: &str, new: &str, format: &[&str]) -> Cost {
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
