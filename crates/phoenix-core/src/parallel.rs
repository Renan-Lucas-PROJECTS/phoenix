//! Soft data parallelism for hosts that have threads (`std`/`parallel`).
//!
//! The engine core has no globals and no shared mutable state. This module
//! keeps that promise: work is split into **disjoint** slices or independent
//! indices and executed by a worker pool, so the compiler proves there are no
//! data races. There is no `unsafe`.
//!
//! * [`ThreadExecutor`] implements [`crate::jobs::Executor`] on a persistent
//!   Rayon pool; it is the default executor for PC/Android-class hosts and is
//!   the "smooth" path (threads stay alive across frames).
//! * [`threads`] is the host's available parallelism (1 when unknown).
//! * [`for_each_chunk`] splits one mutable slice using scoped threads when an
//!   explicit worker count is needed for a single call.
//! * [`for_each`] runs independent indices (jobs, rows, sprites).
//!
//! Platforms without threads (PS2's EE, bare-metal targets) use
//! [`crate::jobs::SerialExecutor`] or a shell-provided executor instead; this
//! module is compiled only with the `parallel` feature.

use crate::jobs::Executor;
use rayon::prelude::*;

/// Persistent-thread executor backed by a Rayon thread pool.
///
/// Unlike [`for_each_chunk`], which scopes threads per call, a
/// `ThreadExecutor` keeps its workers alive across frames. Use it for the
/// whole lifetime of an app or renderer; prefer [`ThreadExecutor::new`] for
/// the host's available parallelism.
pub struct ThreadExecutor {
    pool: rayon::ThreadPool,
    workers: usize,
}

impl std::fmt::Debug for ThreadExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadExecutor")
            .field("workers", &self.workers)
            .finish()
    }
}

impl ThreadExecutor {
    /// Creates a pool with the host's available parallelism.
    pub fn new() -> Self {
        Self::with_workers(threads())
    }

    /// Creates a pool with an explicit worker count (at least 1).
    ///
    /// If the OS refuses to create the pool, falls back to a single thread.
    pub fn with_workers(workers: usize) -> Self {
        let workers = workers.max(1);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap_or_else(|_| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .expect("rayon pool with one thread")
            });
        Self { pool, workers }
    }
}

impl Default for ThreadExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl Executor for ThreadExecutor {
    fn workers(&self) -> usize {
        self.workers
    }

    fn for_each_chunk<T, F>(&self, data: &mut [T], chunk_size: usize, f: &F)
    where
        T: Send,
        F: Fn(usize, &mut [T]) + Sync,
    {
        let chunk_size = chunk_size.max(1);
        self.pool.install(|| {
            data.par_chunks_mut(chunk_size)
                .enumerate()
                .for_each(|(index, chunk)| f(index, chunk));
        });
    }
}

/// How many CPUs the host reports (never zero).
pub fn threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

/// Calls `f(band, chunk)` on up to `workers` threads over disjoint chunks of
/// `data`. The chunks cover every element exactly once, in order.
///
/// `T: Send` and `F: Sync` are all the thread-safety the compiler needs: the
/// chunks come from `chunks_mut`, so no two workers can see the same item.
pub fn for_each_chunk<T, F>(data: &mut [T], workers: usize, f: F)
where
    T: Send,
    F: Fn(usize, &mut [T]) + Sync,
{
    let workers = workers.clamp(1, data.len().max(1));
    if workers == 1 {
        f(0, data);
        return;
    }
    let chunk = data.len().div_ceil(workers);
    std::thread::scope(|scope| {
        for (i, part) in data.chunks_mut(chunk).enumerate() {
            let f = &f;
            scope.spawn(move || f(i, part));
        }
    });
}

/// Runs `f(i)` for every `i` in `0..n`, on up to `workers` threads. The
/// indices are disjoint, so `f` only needs `Sync` (it may still use a
/// per-index `Mutex`/atomic if the tasks share state).
pub fn for_each<F>(n: usize, workers: usize, f: F)
where
    F: Fn(usize) + Sync,
{
    if n == 0 {
        return;
    }
    let workers = workers.clamp(1, n);
    if workers == 1 {
        for i in 0..n {
            f(i);
        }
        return;
    }
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let f = &f;
            scope.spawn(move || {
                let mut i = worker;
                while i < n {
                    f(i);
                    i += workers;
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_cover_everything_once() {
        let mut data: Vec<usize> = (0..1000).collect();
        for_each_chunk(&mut data, 7, |band, chunk| {
            for v in chunk {
                *v += band * 10_000;
            }
        });
        // Each item was touched by exactly one band (the band index is the
        // chunk order), so the result is deterministic.
        for (i, v) in data.iter().enumerate() {
            assert_eq!(*v, i + (i / data.len().div_ceil(7)) * 10_000);
        }
    }

    #[test]
    fn zero_and_one_workers_are_serial() {
        let mut data = [0u8; 8];
        for_each_chunk(&mut data, 0, |_, chunk| chunk.fill(1));
        assert_eq!(data, [1; 8]);
        for_each_chunk(&mut data, 1, |_, chunk| chunk.fill(2));
        assert_eq!(data, [2; 8]);
    }

    #[test]
    fn thread_executor_covers_everything_once() {
        let executor = ThreadExecutor::with_workers(4);
        assert_eq!(executor.workers(), 4);
        let mut data: Vec<usize> = (0..1000).collect();
        executor.for_each_chunk(&mut data, 37, &|band, chunk| {
            for value in chunk {
                *value += band * 100_000;
            }
        });
        for (i, value) in data.iter().enumerate() {
            assert_eq!(*value, i + (i / 37) * 100_000);
        }
    }

    #[test]
    fn every_index_runs_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let hits = AtomicUsize::new(0);
        for_each(997, 8, |_| {
            hits.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(hits.load(Ordering::Relaxed), 997);
    }
}
