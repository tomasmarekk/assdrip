//! Counters shared by Measure-Allocations.ps1 and Test-Import.ps1.
//! Neither counter covers the process heap. Keep the two columns separate.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

struct Meter;
#[global_allocator]
static METER: Meter = Meter;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static REALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

// The GLB probe uses regular release binaries without the instrumented
// Blood DLL. Track successful live Rust requests across this process.
#[cfg(import_counts)]
static LIVE: AtomicUsize = AtomicUsize::new(0);
#[cfg(import_counts)]
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[cfg(import_counts)]
pub(super) fn host_sample<T>(run: impl FnOnce() -> T) -> (T, [usize; 4]) {
    let baseline = LIVE.load(Relaxed);
    PEAK.store(baseline, Relaxed);
    let allocs = ALLOCS.load(Relaxed);
    let reallocs = REALLOCS.load(Relaxed);
    let bytes = BYTES.load(Relaxed);
    let result = black_box(run());
    (
        result,
        [
            ALLOCS.load(Relaxed) - allocs,
            REALLOCS.load(Relaxed) - reallocs,
            BYTES.load(Relaxed) - bytes,
            PEAK.load(Relaxed) - baseline,
        ],
    )
}

fn record(pointer: *mut u8, size: usize, _old: usize, calls: &AtomicUsize) -> *mut u8 {
    if !pointer.is_null() {
        calls.fetch_add(1, Relaxed);
        BYTES.fetch_add(size, Relaxed);
        #[cfg(import_counts)]
        {
            // A successful realloc replaces the previous request, including
            // an in-place shrink. A failed one leaves the old request live.
            let delta = size.wrapping_sub(_old);
            let live = LIVE.fetch_add(delta, Relaxed).wrapping_add(delta);
            PEAK.fetch_max(live, Relaxed);
        }
    }
    pointer
}

// SAFETY: all requests, layouts and returned pointers pass through unchanged
// to System. Bookkeeping uses only atomics and cannot allocate or unwind.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(unsafe { System.alloc(layout) }, layout.size(), 0, &ALLOCS)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(
            unsafe { System.alloc_zeroed(layout) },
            layout.size(),
            0,
            &ALLOCS,
        )
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record(
            unsafe { System.realloc(p, layout, size) },
            size,
            layout.size(),
            &REALLOCS,
        )
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        #[cfg(import_counts)]
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(p, layout) }
    }
}

#[cfg(not(import_counts))]
#[link(name = "ad_core", kind = "dylib")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn ad_allocation_probe(control: u64) -> u64;
}

#[cfg(not(import_counts))]
fn probe(control: u64) -> u64 {
    // SAFETY: the measurement DLL exports a scalar u64 -> u64 function.
    // Pair each registration and check the trap on the same thread.
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let value = ad_allocation_probe(control);
        let trap = blood_last_trap_code();
        blood_thread_leave();
        assert_eq!(trap, 0);
        value
    }
}

#[cfg(not(import_counts))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    allocs: usize,
    reallocs: usize,
    bytes: usize,
    blood: u64,
}

#[cfg(not(import_counts))]
fn sample<T>(run: impl FnOnce() -> T) -> (T, Counts) {
    let before = probe(0);
    let allocs = ALLOCS.load(Relaxed);
    let reallocs = REALLOCS.load(Relaxed);
    let bytes = BYTES.load(Relaxed);
    let result = black_box(run());
    let counts = Counts {
        allocs: ALLOCS.load(Relaxed) - allocs,
        reallocs: REALLOCS.load(Relaxed) - reallocs,
        bytes: BYTES.load(Relaxed) - bytes,
        blood: probe(0) - before,
    };
    (result, counts)
}

#[cfg(not(import_counts))]
pub(super) fn calibrate() {
    assert_eq!(sample(|| ()).1, Counts::default());
    let (_, measured) = sample(|| {
        let mut v = Vec::with_capacity(black_box(64));
        v.push(7u8);
        v.reserve_exact(black_box(127));
        (v, vec![0u8; black_box(32)], probe(512))
    });
    assert_eq!(
        measured,
        Counts {
            allocs: 2,
            reallocs: 1,
            bytes: 224,
            blood: 1,
        }
    );
    assert_eq!(sample(|| ()).1, Counts::default());
}

#[cfg(not(import_counts))]
pub(super) fn paired<A, B>(
    name: &str,
    old: impl Fn() -> A,
    new: impl Fn() -> B,
    check: impl Fn(&A, &B),
) {
    let mut previous = None;
    for i in 0..14 {
        let ((a, left), (b, right)) = if i % 2 == 0 {
            (sample(&old), sample(&new))
        } else {
            let result = sample(&new);
            (sample(&old), result)
        };
        check(&a, &b);
        assert_eq!(left.blood, 0);
        if i >= 3
            && let Some(expected) = previous.replace((left, right))
        {
            assert_eq!(expected, (left, right), "unstable counts for {name}");
        }
    }
    let (a, b) = previous.unwrap();
    println!(
        "{name},{},{},{},{},{},{},{}",
        a.allocs, a.reallocs, a.bytes, b.allocs, b.reallocs, b.bytes, b.blood
    );
}
