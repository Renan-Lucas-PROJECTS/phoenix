//! Portable execution model: data-parallel work distributed over whatever
//! workers a target provides.
//!
//! The core never spawns threads and never assumes homogeneous cores. Every
//! parallel operation takes an [`Executor`]: the engine splits work into
//! deterministic chunks and the executor decides where they run.
//!
//! * [`SerialExecutor`] runs every chunk on the calling core. It is always
//!   available, including `no_std` targets without threading (for example the
//!   PS2's single EE core, where vector work is offloaded to VU0/VU1/DMA).
//! * [`crate::parallel::ThreadExecutor`] (feature `parallel`) runs chunks on a
//!   persistent Rayon pool for PC/Android-class targets.
//! * Console shells provide their own executor: the PS3 Cell can fan chunks
//!   out to PPE threads and SPE kernels through the C ABI; heterogeneous
//!   targets keep the same scheduling contract.
//!
//! Chunks are defined only by `data.chunks_mut(chunk_size)`: chunk index `i`
//! always maps to the same slice, so results are deterministic and independent
//! of how workers are scheduled.

/// A platform's data-parallel executor.
///
/// Implementations may run chunks concurrently and in any order, but must call
/// `f` exactly once per chunk, never change chunk boundaries, and never run
/// overlapping chunks concurrently.
pub trait Executor: Sync {
    /// Number of parallel workers available (at least 1).
    fn workers(&self) -> usize {
        1
    }

    /// Runs `f(chunk_index, chunk)` for every chunk produced by
    /// `data.chunks_mut(chunk_size.max(1))`.
    ///
    /// Chunks are disjoint and cover every element exactly once. The engine
    /// only uses `T: Send` and `F: Sync`, so the compiler proves the absence
    /// of data races on every target.
    fn for_each_chunk<T, F>(&self, data: &mut [T], chunk_size: usize, f: &F)
    where
        T: Send,
        F: Fn(usize, &mut [T]) + Sync;
}

/// Executes every chunk on the calling core, in order.
///
/// This is the always-available executor of the freestanding core. It is also
/// the reference implementation for custom console executors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SerialExecutor;

impl Executor for SerialExecutor {
    fn workers(&self) -> usize {
        1
    }

    fn for_each_chunk<T, F>(&self, data: &mut [T], chunk_size: usize, f: &F)
    where
        T: Send,
        F: Fn(usize, &mut [T]) + Sync,
    {
        let chunk_size = chunk_size.max(1);
        for (index, chunk) in data.chunks_mut(chunk_size).enumerate() {
            f(index, chunk);
        }
    }
}

/// Number of rows per band when splitting `rows` rows across `workers`
/// workers (`workers == 0` is treated as 1).
///
/// Band renderers use this so every chunk starts and ends on a row boundary.
pub fn rows_per_band(rows: usize, workers: usize) -> usize {
    rows.div_ceil(workers.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_executor_visits_every_chunk_once() {
        let mut data: Vec<usize> = (0..100).collect();
        SerialExecutor.for_each_chunk(&mut data, 16, &|index, chunk| {
            for value in chunk {
                *value += index * 10_000;
            }
        });
        for (i, value) in data.iter().enumerate() {
            assert_eq!(*value, i + (i / 16) * 10_000);
        }
    }

    #[test]
    fn serial_executor_handles_empty_data_and_zero_chunk_size() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut empty: [u32; 0] = [];
        let calls = AtomicUsize::new(0);
        SerialExecutor.for_each_chunk(&mut empty, 8, &|_, _| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        let mut data = [0u8; 4];
        SerialExecutor.for_each_chunk(&mut data, 0, &|_, chunk| chunk.fill(7));
        assert_eq!(data, [7; 4]);
    }

    #[test]
    fn band_helpers_cover_all_rows() {
        assert_eq!(rows_per_band(180, 7), 26);
        assert_eq!(rows_per_band(180, 0), 180);
        assert_eq!(rows_per_band(0, 8), 0);
        let rows = rows_per_band(180, 7);
        let bands: usize = (0..180).step_by(rows).count();
        assert_eq!(bands, 7);
    }
}
