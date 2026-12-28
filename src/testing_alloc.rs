//! Per-thread counting allocator for lib-test binaries (test build only).
//! Lifted from the v451 expr pin so a SECOND crate module can measure
//! allocations without colliding on `#[global_allocator]` (rustc allows
//! exactly ONE per binary). The cell is const-init, so touching it never
//! allocates; `try_with` keeps a thread dying mid-teardown from panicking.

thread_local! {
    static ALLOCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Pure delegation to `System`; the counter is a const-init thread-local
/// `Cell` (no allocation, no reentrancy).
struct CountingAlloc;
// SAFETY: pure delegation to `System`; see module docs.
unsafe impl std::alloc::GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        unsafe { std::alloc::System.alloc(l) }
    }
    // The default would fill the block by hand. `Engine::new` asks for 1.5 GB
    // of zeros, which the OS hands out without touching a page.
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        unsafe { std::alloc::System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, n: usize) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        unsafe { std::alloc::System.realloc(p, l, n) }
    }
}

#[global_allocator]
static COUNTING: CountingAlloc = CountingAlloc;

/// Heap allocations THIS thread made while `f` ran.
pub fn allocs_during(f: impl FnOnce()) -> usize {
    let before = ALLOCS.with(|c| c.get());
    f();
    ALLOCS.with(|c| c.get()) - before
}

#[cfg(test)]
mod tests {
    /// Every headless app builds an engine with 1.5 GB of zeroed buffers, so
    /// writing those zeros by hand slows the whole suite.
    #[test]
    fn v1940_zeroed_blocks_are_counted_but_not_written() {
        const LEN: usize = 256 << 20;
        let resident = || -> usize {
            // Second field: resident pages. Not available outside Linux.
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
            statm.split_whitespace().nth(1).map_or(0, |n| n.parse().unwrap())
        };
        let before = resident();
        let mut block = Vec::new();
        let n = super::allocs_during(|| block = std::hint::black_box(vec![0u8; LEN]));
        let grown = resident().saturating_sub(before) * 4096;
        assert_eq!(n, 1, "a zeroed block counts as one allocation");
        assert!(grown < LEN / 2, "{grown} of {LEN} bytes were written");
        assert_eq!((block[0], block[LEN - 1]), (0, 0));
    }
}
