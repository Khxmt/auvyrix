//! Allocation audit for the real-time path. Test builds only.
//!
//! The rule this enforces: **code reachable from the output callback must not
//! touch the heap.** A heap allocation inside a WASAPI render callback can take
//! the allocator lock and stall past the device period, which underruns the DAC
//! and the listener hears a click. It is not a theoretical concern; it is the
//! most common way real projects break exclusive-mode playback.
//!
//! A review cannot enforce that. This can: [`AuditAllocator`] is installed as
//! the global allocator in test builds, and [`assert_no_alloc`] counts every
//! allocator call made by the closure it wraps.
//!
//! Counting is **per thread**, so the audit is unaffected by other tests
//! allocating in parallel, and the global allocator costs one thread-local read
//! per allocation when not watching.
//!
//! Deallocation counts too. Freeing takes the same lock as allocating, so a
//! `drop` on the callback is the same defect as a `Vec::push`.
//!
//! Do not disable this harness to make a change pass. The fix is always to
//! hoist the allocation onto the engine thread, which may allocate freely.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    /// Whether this thread is inside [`assert_no_alloc`].
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// Allocator calls seen on this thread while watching.
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

/// Record one allocator call, if this thread is being watched.
///
/// `try_with` rather than `with`: a thread-local can be accessed during thread
/// teardown, after its destructor has run, and `with` panics there. A panic
/// inside the allocator is unrecoverable, so the access must be fallible.
#[inline]
fn note() {
    let watching = WATCHING.try_with(Cell::get).unwrap_or(false);
    if watching {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
    }
}

/// Global allocator that counts calls made on a watched thread.
pub struct AuditAllocator;

// SAFETY: every method forwards to `System` with the same arguments and
// contract; `note` only reads and writes thread-local `Cell<usize>`/`Cell<bool>`
// and never allocates, so it cannot re-enter the allocator.
unsafe impl GlobalAlloc for AuditAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Run `body` with allocation counting on, and fail if it touched the heap.
///
/// `what` names the path under audit, so a failure says which callback broke
/// the rule rather than only that something did.
#[track_caller]
pub fn assert_no_alloc<R>(what: &str, body: impl FnOnce() -> R) -> R {
    CALLS.with(|c| c.set(0));
    WATCHING.with(|w| w.set(true));

    let result = body();

    // Stop counting *before* building any failure message: `assert!` and
    // `format!` both allocate, and counting them would be self-defeating.
    WATCHING.with(|w| w.set(false));
    let calls = CALLS.with(Cell::get);

    assert_eq!(
        calls, 0,
        "{what} made {calls} allocator call(s) on the real-time path; \
         hoist the allocation onto the engine thread rather than relaxing this test"
    );

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ring;

    #[test]
    fn the_harness_actually_catches_an_allocation() {
        // Without this, a harness that silently counted nothing would let every
        // other test in this module pass while enforcing nothing.
        let caught = std::panic::catch_unwind(|| {
            assert_no_alloc("a deliberate allocation", || {
                // `black_box` keeps the optimiser from eliding the allocation
                // the whole test depends on.
                let v: Vec<u8> = vec![1; 32];
                std::hint::black_box(&v);
            });
        });
        assert!(caught.is_err(), "the audit failed to notice a Vec allocation");
    }

    #[test]
    fn the_harness_is_quiet_when_nothing_allocates() {
        assert_no_alloc("pure arithmetic", || {
            let mut acc = 0u64;
            for i in 0..1000u64 {
                acc = acc.wrapping_add(i);
            }
            std::hint::black_box(acc);
        });
    }

    #[test]
    fn read_full_does_not_allocate() {
        // This is the real-time path: `shared.rs`'s data callback is exactly
        // `source.read_full(out)`, so what holds here holds on the callback.
        let (mut producer, mut consumer) = ring::ring::<f32>(1024);
        producer.write(&[0.25; 512]);

        let mut out = [0.0f32; 256];
        assert_no_alloc("Consumer::read_full", || {
            consumer.read_full(&mut out);
        });
    }

    #[test]
    fn read_full_does_not_allocate_while_padding_an_underrun() {
        // The underrun branch fills the shortfall with silence. That path runs
        // precisely when the system is already struggling, so it is the one
        // that must not allocate.
        let (mut producer, mut consumer) = ring::ring::<f32>(1024);
        producer.write(&[0.5; 8]);

        let mut out = [0.0f32; 512];
        let read =
            assert_no_alloc("Consumer::read_full (underrun)", || consumer.read_full(&mut out));

        assert_eq!(read, 8);
        assert!(out[8..].iter().all(|&s| s == 0.0), "shortfall must be silence");
    }

    #[test]
    fn read_full_does_not_allocate_across_the_wrap_point() {
        // The wrapping branch is a second memcpy; a naive fix for it would be
        // to build a temporary, which this would catch.
        let (mut producer, mut consumer) = ring::ring::<u8>(16);
        producer.write(&[1; 12]);
        let mut drain = [0u8; 12];
        consumer.read(&mut drain);
        producer.write(&[2; 12]);

        let mut out = [0u8; 12];
        assert_no_alloc("Consumer::read_full (wrapped)", || {
            consumer.read_full(&mut out);
        });
        assert!(out.iter().all(|&b| b == 2));
    }

    #[test]
    fn byte_ring_read_full_does_not_allocate() {
        // The phase-2 ring carries device-format bytes; the exclusive render
        // loop and the shared callback both end in this exact call.
        let (mut producer, mut consumer) = ring::ring::<u8>(4096);
        producer.write(&[7u8; 1024]);

        let mut out = vec![0u8; 512];
        assert_no_alloc("Consumer::<u8>::read_full", || {
            consumer.read_full(&mut out);
        });
        assert!(out.iter().all(|&b| b == 7));
    }

    #[test]
    fn encoding_into_a_presized_buffer_does_not_allocate() {
        // The engine-thread encode step is not itself on the callback, but
        // it must not grow buffers per block: with capacity reserved once,
        // re-encoding a block is pure arithmetic into the existing Vec.
        use crate::audio::dither::Dither;
        use crate::audio::output::{encode_f32_into, encode_i32_into, SampleFormat};

        let ints: Vec<i32> = (0..256i32).map(|i| i.wrapping_mul(65_537)).collect();
        let mut out: Vec<u8> = Vec::with_capacity(ints.len() * 4);
        assert_no_alloc("encode_i32_into (presized)", || {
            encode_i32_into(&ints, SampleFormat::I32, &mut out);
        });
        assert_eq!(out.len(), ints.len() * 4);

        let floats: Vec<f32> = (0..256).map(|i| i as f32 / 256.0 - 0.5).collect();
        let mut dither = Dither::default();
        assert_no_alloc("encode_f32_into (presized)", || {
            encode_f32_into(&floats, SampleFormat::I16, &mut dither, &mut out);
        });
        assert_eq!(out.len(), floats.len() * 2);
    }

    #[test]
    fn the_other_consumer_operations_do_not_allocate_either() {
        let (mut producer, mut consumer) = ring::ring::<f32>(256);
        producer.write(&[1.0; 128]);

        let mut out = [0.0f32; 32];
        assert_no_alloc("Consumer::read / available / skip", || {
            consumer.available();
            consumer.read(&mut out);
            consumer.skip(8);
        });
    }
}
