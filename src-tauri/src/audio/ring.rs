//! Lock-free single-producer / single-consumer ring buffer.
//!
//! This is the seam between the engine thread (which decodes and runs DSP) and
//! the output callback (which must only copy). Neither side allocates, locks,
//! or blocks: the whole buffer is allocated once at construction.
//!
//! Correctness rests on two invariants:
//!
//! * Exactly one thread owns the [`Producer`] and exactly one owns the
//!   [`Consumer`]. Both are `Send` but deliberately not `Sync`.
//! * Indices are free-running counters masked on access, so "full" and "empty"
//!   are never ambiguous the way they are with pre-wrapped indices.

use std::cell::UnsafeCell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Shared<T> {
    buf: UnsafeCell<Box<[T]>>,
    /// Capacity is always a power of two, so `index & mask` replaces `%`.
    mask: usize,
    /// Total elements ever read. Written by the consumer only.
    head: AtomicUsize,
    /// Total elements ever written. Written by the producer only.
    tail: AtomicUsize,
}

// SAFETY: access to `buf` is partitioned by the head/tail counters. The
// producer only touches the free region and the consumer only touches the
// filled region; those ranges never overlap, and the Acquire/Release pairs
// below publish the data before the index that exposes it.
unsafe impl<T: Send> Send for Shared<T> {}
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    #[inline]
    fn capacity(&self) -> usize {
        self.mask + 1
    }
}

/// Write half. Owned by the engine thread.
pub struct Producer<T> {
    shared: Arc<Shared<T>>,
    /// Keeps the handle `!Sync`: sharing it between threads would break the
    /// single-producer invariant that makes the unsafe code sound.
    _not_sync: PhantomData<UnsafeCell<()>>,
}

/// Read half. Owned by the output callback.
pub struct Consumer<T> {
    shared: Arc<Shared<T>>,
    _not_sync: PhantomData<UnsafeCell<()>>,
}

/// Create a ring holding at least `min_capacity` elements.
///
/// The real capacity is rounded up to the next power of two, and is at least 2.
pub fn ring<T: Copy + Default>(min_capacity: usize) -> (Producer<T>, Consumer<T>) {
    let capacity = min_capacity.max(2).next_power_of_two();
    let shared = Arc::new(Shared {
        buf: UnsafeCell::new(vec![T::default(); capacity].into_boxed_slice()),
        mask: capacity - 1,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (
        Producer { shared: Arc::clone(&shared), _not_sync: PhantomData },
        Consumer { shared, _not_sync: PhantomData },
    )
}

impl<T: Copy> Producer<T> {
    /// Elements that can be written right now.
    #[inline]
    pub fn free(&self) -> usize {
        let head = self.shared.head.load(Ordering::Acquire);
        let tail = self.shared.tail.load(Ordering::Relaxed);
        self.shared.capacity() - tail.wrapping_sub(head)
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.shared.capacity()
    }

    /// Write as much of `src` as fits, returning how many elements were taken.
    ///
    /// Never blocks and never allocates. A short return means the consumer is
    /// behind; the caller decides whether to retry or drop.
    pub fn write(&mut self, src: &[T]) -> usize {
        let head = self.shared.head.load(Ordering::Acquire);
        let tail = self.shared.tail.load(Ordering::Relaxed);
        let cap = self.shared.capacity();
        let n = src.len().min(cap - tail.wrapping_sub(head));
        if n == 0 {
            return 0;
        }

        // SAFETY: single producer, and the target range is free by the check
        // above, so the consumer cannot be reading any of it.
        let buf = unsafe { &mut *self.shared.buf.get() };
        let start = tail & self.shared.mask;
        let first = n.min(cap - start);
        buf[start..start + first].copy_from_slice(&src[..first]);
        if n > first {
            buf[..n - first].copy_from_slice(&src[first..n]);
        }

        // Release: the writes above must be visible before the new tail is.
        self.shared.tail.store(tail.wrapping_add(n), Ordering::Release);
        n
    }
}

impl<T: Copy> Consumer<T> {
    /// Elements available to read right now.
    #[inline]
    pub fn available(&self) -> usize {
        let tail = self.shared.tail.load(Ordering::Acquire);
        let head = self.shared.head.load(Ordering::Relaxed);
        tail.wrapping_sub(head)
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.shared.capacity()
    }

    /// Fill as much of `dst` as is available, returning how many were read.
    ///
    /// This is the only ring operation on the real-time path.
    pub fn read(&mut self, dst: &mut [T]) -> usize {
        let tail = self.shared.tail.load(Ordering::Acquire);
        let head = self.shared.head.load(Ordering::Relaxed);
        let cap = self.shared.capacity();
        let n = dst.len().min(tail.wrapping_sub(head));
        if n == 0 {
            return 0;
        }

        // SAFETY: single consumer, and the source range was published by the
        // producer's Release store, so it is fully written.
        let buf = unsafe { &*self.shared.buf.get() };
        let start = head & self.shared.mask;
        let first = n.min(cap - start);
        dst[..first].copy_from_slice(&buf[start..start + first]);
        if n > first {
            dst[first..n].copy_from_slice(&buf[..n - first]);
        }

        // Release: the reads above must complete before the space is freed.
        self.shared.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }

    /// Read into `dst`, padding any shortfall with the default value.
    ///
    /// The output callback always needs a full buffer: on underrun, silence is
    /// the correct thing to emit, not stale samples.
    pub fn read_full(&mut self, dst: &mut [T]) -> usize
    where
        T: Default,
    {
        let n = self.read(dst);
        dst[n..].fill(T::default());
        n
    }

    /// Discard up to `count` elements, e.g. when flushing after a seek.
    pub fn skip(&mut self, count: usize) -> usize {
        let tail = self.shared.tail.load(Ordering::Acquire);
        let head = self.shared.head.load(Ordering::Relaxed);
        let n = count.min(tail.wrapping_sub(head));
        self.shared.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_capacity_up_to_power_of_two() {
        let (p, c) = ring::<f32>(100);
        assert_eq!(p.capacity(), 128);
        assert_eq!(c.capacity(), 128);
    }

    #[test]
    fn write_then_read_round_trips() {
        let (mut p, mut c) = ring::<f32>(8);
        assert_eq!(p.write(&[1.0, 2.0, 3.0]), 3);
        assert_eq!(c.available(), 3);

        let mut out = [0.0f32; 3];
        assert_eq!(c.read(&mut out), 3);
        assert_eq!(out, [1.0, 2.0, 3.0]);
        assert_eq!(c.available(), 0);
    }

    #[test]
    fn write_is_capped_at_capacity() {
        let (mut p, _c) = ring::<u8>(4);
        assert_eq!(p.write(&[1, 2, 3, 4, 5, 6]), 4, "must not overwrite unread data");
        assert_eq!(p.free(), 0);
        assert_eq!(p.write(&[7]), 0);
    }

    #[test]
    fn read_is_capped_at_available() {
        let (mut p, mut c) = ring::<u8>(8);
        p.write(&[1, 2]);
        let mut out = [0u8; 5];
        assert_eq!(c.read(&mut out), 2);
        assert_eq!(&out[..2], &[1, 2]);
    }

    #[test]
    fn wraps_around_the_end_of_the_buffer() {
        let (mut p, mut c) = ring::<u8>(4);
        // Advance head/tail so the next write straddles the wrap point.
        p.write(&[1, 2, 3]);
        let mut sink = [0u8; 3];
        c.read(&mut sink);

        assert_eq!(p.write(&[10, 11, 12, 13]), 4);
        let mut out = [0u8; 4];
        assert_eq!(c.read(&mut out), 4);
        assert_eq!(out, [10, 11, 12, 13], "wrapped read must preserve order");
    }

    #[test]
    fn read_full_pads_underrun_with_silence() {
        let (mut p, mut c) = ring::<f32>(8);
        p.write(&[0.5, 0.5]);
        let mut out = [9.0f32; 4];
        assert_eq!(c.read_full(&mut out), 2);
        assert_eq!(out, [0.5, 0.5, 0.0, 0.0], "shortfall must be silence, not stale data");
    }

    #[test]
    fn skip_discards_without_reading() {
        let (mut p, mut c) = ring::<u8>(8);
        p.write(&[1, 2, 3, 4]);
        assert_eq!(c.skip(3), 3);
        let mut out = [0u8; 1];
        c.read(&mut out);
        assert_eq!(out, [4]);
        assert_eq!(c.skip(10), 0);
    }

    #[test]
    fn survives_many_wraps_across_threads() {
        const TOTAL: usize = 1 << 16;
        let (mut p, mut c) = ring::<u32>(64);

        let writer = std::thread::spawn(move || {
            let mut sent = 0u32;
            while (sent as usize) < TOTAL {
                let chunk: Vec<u32> = (sent..sent + 17).collect();
                let n = p.write(&chunk);
                sent += n as u32;
                if n == 0 {
                    std::thread::yield_now();
                }
            }
        });

        let mut expect = 0u32;
        let mut buf = [0u32; 23];
        while (expect as usize) < TOTAL {
            let n = c.read(&mut buf);
            if n == 0 {
                std::thread::yield_now();
                continue;
            }
            for &v in &buf[..n] {
                assert_eq!(v, expect, "samples must arrive in order with no gaps");
                expect += 1;
            }
        }
        writer.join().unwrap();
    }
}
