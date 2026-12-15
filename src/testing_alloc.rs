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