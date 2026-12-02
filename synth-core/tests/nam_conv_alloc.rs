//! `Conv1D::process` must not allocate, even for kernels wider than the
//! 16-slot stack array (review 2026-12-02: it did `vec![0; kernel]` per sample).
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use superduper_synth_core::nam::Conv1D;

struct Counting;
thread_local! {
    static COUNT: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = COUNT.try_with(|c| {
            if c.get() {
                ALLOCS.with(|a| a.set(a.get() + 1));
            }
        });
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

#[test]
fn wide_kernel_process_does_not_allocate() {
    for kernel in [3usize, 16, 17, 32] {
        let mut c = Conv1D::new(2, 2, kernel, 2, true);
        c.weight.iter_mut().for_each(|w| *w = 0.01);
        let mut out = [0.0f32; 2];
        COUNT.with(|f| f.set(true));
        for n in 0..256 {
            c.process(&[n as f32 * 1e-3, 0.5], &mut out);
        }
        COUNT.with(|f| f.set(false));
        let n = ALLOCS.with(|a| a.replace(0));
        assert_eq!(n, 0, "kernel {kernel}: {n} allocations in process()");
        assert!(out.iter().all(|v| v.is_finite()));
    }
}
