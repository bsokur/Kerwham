//! Optional M0 measurement of Rust allocations. This excludes Windows,
//! driver, FFmpeg and allocator overhead. No payloads or paths are logged.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

#[global_allocator]
static ALLOCATOR: Counter = Counter;
struct Counter;
static COUNT: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);

fn added(size: usize) {
    let bytes = size as u64;
    COUNT.fetch_add(1, Relaxed);
    BYTES.fetch_add(bytes, Relaxed);
    let prior = LIVE.fetch_add(bytes, Relaxed);
    PEAK.fetch_max(prior.saturating_add(bytes), Relaxed);
}

// SAFETY: forward unchanged layouts and pointers to System on any calling
// thread. Only lock-free counters, no reentry, allocation or unwinding.
// Count successful reallocations as new requests, preserving System's
// in-place growth behavior. These observations never govern ownership.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: GlobalAlloc caller provides a nonzero valid layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            added(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: same valid layout, zeroed allocation passed through unchanged.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            added(layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        // SAFETY: sole release of the live allocation with its original layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: exclusive live System allocation, unchanged old layout and
        // valid new size from the caller. A null result retains the old owner.
        let result = unsafe { System.realloc(ptr, layout, size) };
        if !result.is_null() {
            LIVE.fetch_sub(layout.size() as u64, Relaxed);
            added(size);
        }
        result
    }
}

pub(crate) fn mark(stage: &str) {
    println!(
        "Rust allocator {stage} requests={} requested={} live={} peak={}",
        COUNT.load(Relaxed),
        BYTES.load(Relaxed),
        LIVE.load(Relaxed),
        PEAK.load(Relaxed)
    );
}
