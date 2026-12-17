//! Explicit allocators, Zig style.
//!
//! There is no global allocator. Code that needs memory takes an
//! `&dyn Allocator` parameter and handles [`OutOfMemory`]:
//!
//! ```
//! use phoenix_core::alloc::{Allocator, AllocatorExt, FixedBufferAllocator};
//! let mut backing = [0u8; 1024];
//! let fba = FixedBufferAllocator::new(&mut backing);
//! let a: &mut [u32] = fba.alloc_slice(16, 0).unwrap();
//! let b: &mut [u32] = fba.alloc_slice(16, 7).unwrap(); // a and b coexist
//! a[0] = b[0];
//! ```
//!
//! * [`FixedBufferAllocator`] — bump allocation over a borrowed byte buffer;
//!   frees and resizes the most recent allocation in place; `reset` and
//!   [`scope`](FixedBufferAllocator::scope) reclaim everything at once.
//! * [`FailingAllocator`] — fails after N allocations (test every error path).
//! * [`CountingAllocator`] — counts allocations, bytes and the peak.
//! * [`ArrayList`] — a growable list whose growing operations take the
//!   allocator explicitly.
//!
//! This is the only module of the engine with `unsafe`: turning raw bytes
//! into typed slices cannot be expressed otherwise. Every block states the
//! invariant it relies on. Only `Copy` types are allocated, so no destructor
//! can ever be skipped by a reset.
#![allow(unsafe_code)]

use core::cell::Cell;
use core::marker::PhantomData;
use core::ptr::NonNull;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

/// A source of raw memory.
///
/// # Safety
/// Implementors promise that a block returned by `raw_alloc` is valid for
/// reads and writes of `size` bytes, aligned to `align`, and does not
/// overlap any other live block, for as long as the allocator is borrowed
/// (blocks may only be reclaimed through `&mut self` methods or `raw_free`).
pub unsafe trait Allocator {
    fn raw_alloc(&self, size: usize, align: usize) -> Result<NonNull<u8>, OutOfMemory>;

    /// Returns a block. May be a no-op.
    ///
    /// # Safety
    /// `ptr` came from `raw_alloc(size, align)` on this allocator and no
    /// reference into the block is used afterwards.
    unsafe fn raw_free(&self, ptr: NonNull<u8>, size: usize, align: usize);

    /// A point to come back to with [`rewind`](Self::rewind) (arena
    /// allocators); others return 0 and never rewind.
    fn mark(&self) -> usize {
        0
    }

    /// Frees everything allocated after `mark` at once. The caller must
    /// have dropped everything allocated after `mark` (the app does it when
    /// a match ends, after dropping the session).
    fn rewind(&self, _mark: usize) {}

    /// Tries to grow or shrink a block in place.
    ///
    /// Returns `Some(resized)` when the block now has `new_size` bytes at the
    /// same address, where `resized` is valid for reads and writes of
    /// `new_size` bytes. Returns `None` and leaves the block unchanged
    /// otherwise.
    ///
    /// Implementations must return a pointer derived from their own backing
    /// allocation, not merely echo `ptr`: callers may use the returned pointer
    /// beyond `old_size` (after growing) and pointer provenance must cover the
    /// new range.
    ///
    /// # Safety
    /// Same as `raw_free` for `(ptr, old_size, align)`.
    unsafe fn raw_resize(
        &self,
        ptr: NonNull<u8>,
        old_size: usize,
        new_size: usize,
        align: usize,
    ) -> Option<NonNull<u8>> {
        let _ = (ptr, old_size, new_size, align);
        None
    }
}

/// Typed, safe allocation on top of any [`Allocator`].
pub trait AllocatorExt: Allocator {
    /// Allocates one value.
    fn create<T: Copy>(&self, value: T) -> Result<&mut T, OutOfMemory> {
        let s = self.alloc_slice(1, value)?;
        Ok(&mut s[0])
    }

    /// Allocates `n` values, each set to `fill`.
    ///
    /// The returned `&mut` aliases memory owned by the allocator, not by
    /// `&self`; the caller must uphold the [`Allocator`] contract (no two
    /// live slices from the same block).
    #[allow(clippy::mut_from_ref)]
    fn alloc_slice<T: Copy>(&self, n: usize, fill: T) -> Result<&mut [T], OutOfMemory> {
        let size = core::mem::size_of::<T>()
            .checked_mul(n)
            .ok_or(OutOfMemory)?;
        let ptr = if size == 0 {
            NonNull::<T>::dangling()
        } else {
            self.raw_alloc(size, core::mem::align_of::<T>())?
                .cast::<T>()
        };
        // SAFETY: the block holds `n` properly aligned `T`s and is exclusively
        // ours while `self` is borrowed (Allocator contract). Every element is
        // written before the slice is created, so no uninit memory is read.
        unsafe {
            for i in 0..n {
                ptr.as_ptr().add(i).write(fill);
            }
            Ok(core::slice::from_raw_parts_mut(ptr.as_ptr(), n))
        }
    }

    /// Allocates a copy of `src`.
    fn dupe<T: Copy>(&self, src: &[T]) -> Result<&mut [T], OutOfMemory> {
        let Some(first) = src.first() else {
            return Ok(&mut []);
        };
        let dst = self.alloc_slice(src.len(), *first)?;
        dst.copy_from_slice(src);
        Ok(dst)
    }

    /// Allocates a copy of a string.
    fn dupe_str(&self, s: &str) -> Result<&str, OutOfMemory> {
        let bytes = self.dupe(s.as_bytes())?;
        // The bytes were copied from a valid `str`.
        Ok(core::str::from_utf8(bytes).unwrap_or(""))
    }
}

impl<A: Allocator + ?Sized> AllocatorExt for A {}

fn align_up(addr: usize, align: usize) -> Option<usize> {
    debug_assert!(align.is_power_of_two());
    addr.checked_add(align - 1).map(|a| a & !(align - 1))
}

/// Bump allocator over a borrowed byte buffer (Zig's `FixedBufferAllocator`).
pub struct FixedBufferAllocator<'b> {
    base: NonNull<u8>,
    len: usize,
    end: Cell<usize>,
    peak: Cell<usize>,
    _buf: PhantomData<&'b mut [u8]>,
}

impl<'b> FixedBufferAllocator<'b> {
    pub fn new(buffer: &'b mut [u8]) -> Self {
        let len = buffer.len();
        FixedBufferAllocator {
            base: NonNull::from(buffer).cast::<u8>(),
            len,
            end: Cell::new(0),
            peak: Cell::new(0),
            _buf: PhantomData,
        }
    }

    pub fn capacity(&self) -> usize {
        self.len
    }

    /// Bytes in use (alignment padding included).
    pub fn used(&self) -> usize {
        self.end.get()
    }

    /// Most bytes ever in use at once.
    pub fn peak(&self) -> usize {
        self.peak.get()
    }

    /// Frees everything. Needs `&mut self`, so no allocation is still borrowed.
    pub fn reset(&mut self) {
        self.end.set(0);
    }

    /// Runs `f` and frees everything it allocated. The closure cannot return
    /// a reference into that memory (it only sees a short-lived borrow).
    pub fn scope<R>(&mut self, f: impl FnOnce(&Self) -> R) -> R {
        let mark = self.end.get();
        let r = f(self);
        self.end.set(mark);
        r
    }

    fn offset_of(&self, ptr: NonNull<u8>) -> usize {
        ptr.as_ptr() as usize - self.base.as_ptr() as usize
    }
}

// SAFETY: blocks are carved from `[end, len)` and `end` only moves back via
// `raw_free`/`raw_resize` of the last block (whose owner gave it up) or via
// `reset`/`scope`, which need `&mut self` (no outstanding borrows).
unsafe impl Allocator for FixedBufferAllocator<'_> {
    fn raw_alloc(&self, size: usize, align: usize) -> Result<NonNull<u8>, OutOfMemory> {
        let base = self.base.as_ptr() as usize;
        let start = align_up(base + self.end.get(), align).ok_or(OutOfMemory)? - base;
        let new_end = start.checked_add(size).ok_or(OutOfMemory)?;
        if new_end > self.len {
            return Err(OutOfMemory);
        }
        self.end.set(new_end);
        if new_end > self.peak.get() {
            self.peak.set(new_end);
        }
        // SAFETY: start < len, so the pointer stays inside the buffer.
        Ok(unsafe { NonNull::new_unchecked(self.base.as_ptr().add(start)) })
    }

    fn mark(&self) -> usize {
        self.end.get()
    }

    fn rewind(&self, mark: usize) {
        if mark <= self.end.get() {
            self.end.set(mark);
        }
    }

    unsafe fn raw_free(&self, ptr: NonNull<u8>, size: usize, _align: usize) {
        let start = self.offset_of(ptr);
        if start + size == self.end.get() {
            self.end.set(start);
        }
    }

    unsafe fn raw_resize(
        &self,
        ptr: NonNull<u8>,
        old_size: usize,
        new_size: usize,
        _align: usize,
    ) -> Option<NonNull<u8>> {
        let start = self.offset_of(ptr);
        if start + old_size != self.end.get() {
            if new_size > old_size {
                return None;
            }
            // SAFETY: shrinking a block that is not at the top leaves it in
            // place; `start + new_size <= start + old_size <= len`.
            return Some(unsafe { NonNull::new_unchecked(self.base.as_ptr().add(start)) });
        }
        match start.checked_add(new_size) {
            Some(e) if e <= self.len => {
                self.end.set(e);
                if e > self.peak.get() {
                    self.peak.set(e);
                }
                // SAFETY: `start + new_size <= len`, so the pointer stays
                // inside the backing buffer; it is derived from `self.base`
                // so its provenance covers the new size.
                Some(unsafe { NonNull::new_unchecked(self.base.as_ptr().add(start)) })
            }
            _ => None,
        }
    }
}

/// Fails every allocation after the first `allow` (Zig's testing
/// `FailingAllocator`): run a function with allow = 0, 1, 2... to cover every
/// out-of-memory path.
pub struct FailingAllocator<'p> {
    parent: &'p dyn Allocator,
    allow: Cell<usize>,
}

impl<'p> FailingAllocator<'p> {
    pub fn new(parent: &'p dyn Allocator, allow: usize) -> Self {
        FailingAllocator {
            parent,
            allow: Cell::new(allow),
        }
    }
}

// SAFETY: forwards to the parent, which upholds the contract.
unsafe impl Allocator for FailingAllocator<'_> {
    fn raw_alloc(&self, size: usize, align: usize) -> Result<NonNull<u8>, OutOfMemory> {
        if self.allow.get() == 0 {
            return Err(OutOfMemory);
        }
        self.allow.set(self.allow.get() - 1);
        self.parent.raw_alloc(size, align)
    }
    unsafe fn raw_free(&self, ptr: NonNull<u8>, size: usize, align: usize) {
        // SAFETY: same block, same contract.
        unsafe { self.parent.raw_free(ptr, size, align) }
    }
    unsafe fn raw_resize(
        &self,
        ptr: NonNull<u8>,
        old: usize,
        new: usize,
        align: usize,
    ) -> Option<NonNull<u8>> {
        // SAFETY: same block, same contract.
        unsafe { self.parent.raw_resize(ptr, old, new, align) }
    }
}

/// Counts what goes through it.
pub struct CountingAllocator<'p> {
    parent: &'p dyn Allocator,
    pub allocations: Cell<usize>,
    pub frees: Cell<usize>,
    pub live_bytes: Cell<usize>,
    pub peak_bytes: Cell<usize>,
}

impl<'p> CountingAllocator<'p> {
    pub fn new(parent: &'p dyn Allocator) -> Self {
        CountingAllocator {
            parent,
            allocations: Cell::new(0),
            frees: Cell::new(0),
            live_bytes: Cell::new(0),
            peak_bytes: Cell::new(0),
        }
    }

    fn grow(&self, by: usize) {
        let v = self.live_bytes.get() + by;
        self.live_bytes.set(v);
        if v > self.peak_bytes.get() {
            self.peak_bytes.set(v);
        }
    }
}

// SAFETY: forwards to the parent, which upholds the contract.
unsafe impl Allocator for CountingAllocator<'_> {
    fn raw_alloc(&self, size: usize, align: usize) -> Result<NonNull<u8>, OutOfMemory> {
        let p = self.parent.raw_alloc(size, align)?;
        self.allocations.set(self.allocations.get() + 1);
        self.grow(size);
        Ok(p)
    }
    unsafe fn raw_free(&self, ptr: NonNull<u8>, size: usize, align: usize) {
        self.frees.set(self.frees.get() + 1);
        self.live_bytes
            .set(self.live_bytes.get().saturating_sub(size));
        // SAFETY: same block, same contract.
        unsafe { self.parent.raw_free(ptr, size, align) }
    }
    unsafe fn raw_resize(
        &self,
        ptr: NonNull<u8>,
        old: usize,
        new: usize,
        align: usize,
    ) -> Option<NonNull<u8>> {
        // SAFETY: same block, same contract.
        let resized = unsafe { self.parent.raw_resize(ptr, old, new, align) };
        if resized.is_some() {
            if new > old {
                self.grow(new - old);
            } else {
                self.live_bytes
                    .set(self.live_bytes.get().saturating_sub(old - new));
            }
        }
        resized
    }
}

/// A growable list. Operations that may allocate take the allocator, which
/// must be the same one every time (checked).
pub struct ArrayList<'a, T: Copy + Default> {
    items: &'a mut [T],
    len: usize,
    owner: Option<NonNull<u8>>,
}

impl<'a, T: Copy + Default> Default for ArrayList<'a, T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, T: Copy + Default> ArrayList<'a, T> {
    pub fn new() -> Self {
        ArrayList {
            items: &mut [],
            len: 0,
            owner: None,
        }
    }

    pub fn with_capacity(alloc: &'a dyn Allocator, n: usize) -> Result<Self, OutOfMemory> {
        let mut l = Self::new();
        l.ensure_unused(alloc, n)?;
        Ok(l)
    }

    fn id(alloc: &dyn Allocator) -> *const u8 {
        alloc as *const dyn Allocator as *const u8
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn capacity(&self) -> usize {
        self.items.len()
    }

    pub fn as_slice(&self) -> &[T] {
        &self.items[..self.len]
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.items[..self.len]
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Shortens the list to `len` items (no-op if it is shorter).
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(self.items[self.len])
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.as_mut_slice().last_mut()
    }

    /// Makes room for `extra` more items (amortised doubling).
    pub fn ensure_unused(
        &mut self,
        alloc: &'a dyn Allocator,
        extra: usize,
    ) -> Result<(), OutOfMemory> {
        let need = self.len.checked_add(extra).ok_or(OutOfMemory)?;
        if need <= self.items.len() {
            return Ok(());
        }
        if let Some(o) = self.owner {
            assert!(
                core::ptr::eq(o.as_ptr(), Self::id(alloc)),
                "ArrayList: grown with a different allocator"
            );
        }
        let new_cap = need.max(self.items.len() * 2).max(8);
        let size = core::mem::size_of::<T>();
        let align = core::mem::align_of::<T>();
        let old_cap = self.items.len();
        let old_bytes = core::mem::size_of_val(self.items);
        let new_bytes = size * new_cap;
        if old_cap > 0 && size > 0 {
            let ptr = NonNull::from(&mut *self.items).cast::<u8>();
            // SAFETY: `items` came from this allocator (owner checked) and is
            // only accessed through `self`.
            if let Some(grown) = unsafe { alloc.raw_resize(ptr, old_bytes, new_bytes, align) } {
                // SAFETY: `grown` is valid for `new_bytes` bytes (`new_cap` Ts)
                // with provenance covering the new range. The old elements stay
                // initialized; the new tail is written before the slice covers it.
                unsafe {
                    let p = grown.cast::<T>().as_ptr();
                    for i in old_cap..new_cap {
                        p.add(i).write(T::default());
                    }
                    self.items = core::slice::from_raw_parts_mut(p, new_cap);
                }
                return Ok(());
            }
        }
        let fresh = alloc.alloc_slice(new_cap, T::default())?;
        fresh[..self.len].copy_from_slice(&self.items[..self.len]);
        let old = core::mem::replace(&mut self.items, fresh);
        if old_cap > 0 && size > 0 {
            // SAFETY: `old` came from this allocator and is not used again.
            unsafe { alloc.raw_free(NonNull::from(old).cast::<u8>(), old_bytes, align) };
        }
        self.owner = NonNull::new(Self::id(alloc) as *mut u8);
        Ok(())
    }

    /// Makes room and returns the next `n` slots for the caller to write.
    pub fn grow(&mut self, alloc: &'a dyn Allocator, n: usize) -> Result<&mut [T], OutOfMemory> {
        self.ensure_unused(alloc, n)?;
        let start = self.len;
        self.len += n;
        Ok(&mut self.items[start..start + n])
    }

    pub fn push(&mut self, alloc: &'a dyn Allocator, v: T) -> Result<(), OutOfMemory> {
        self.ensure_unused(alloc, 1)?;
        self.items[self.len] = v;
        self.len += 1;
        Ok(())
    }

    /// Pushes without allocating; fails when the capacity is used up.
    pub fn push_within(&mut self, v: T) -> Result<(), OutOfMemory> {
        if self.len == self.items.len() {
            return Err(OutOfMemory);
        }
        self.items[self.len] = v;
        self.len += 1;
        Ok(())
    }

    pub fn extend_from_slice(
        &mut self,
        alloc: &'a dyn Allocator,
        src: &[T],
    ) -> Result<(), OutOfMemory> {
        self.ensure_unused(alloc, src.len())?;
        self.items[self.len..self.len + src.len()].copy_from_slice(src);
        self.len += src.len();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fba_alignment_and_exhaustion() {
        let mut backing = [0u8; 64];
        let fba = FixedBufferAllocator::new(&mut backing);
        let a = fba.create(1u8).unwrap();
        let b = fba.create(2u64).unwrap();
        assert_eq!((b as *mut u64 as usize) % core::mem::align_of::<u64>(), 0);
        *a = 9;
        assert_eq!((*a, *b), (9, 2));
        assert!(fba.alloc_slice(1000, 0u8).is_err());
        assert!(
            fba.alloc_slice(usize::MAX / 2, 0u64).is_err(),
            "overflow is an error, not UB"
        );
        assert!(fba.used() <= 64);
    }

    #[test]
    fn fba_frees_last_and_scopes() {
        let mut backing = [0u8; 256];
        let mut fba = FixedBufferAllocator::new(&mut backing);
        fba.alloc_slice(10, 0u8).unwrap();
        let used = fba.used();
        let inner = fba.scope(|a| {
            a.alloc_slice(100, 1u8).unwrap();
            a.used()
        });
        assert!(inner > used);
        assert_eq!(fba.used(), used, "scope gives its memory back");
        let s = fba.dupe_str("héllo").unwrap();
        assert_eq!(s, "héllo");
        assert!(fba.peak() >= inner);
        fba.reset();
        assert_eq!(fba.used(), 0);
    }

    #[test]
    fn array_list_grows_in_place_and_by_copy() {
        let mut backing = [0u8; 4096];
        let fba = FixedBufferAllocator::new(&mut backing);
        let mut l: ArrayList<u32> = ArrayList::new();
        for i in 0..100 {
            l.push(&fba, i).unwrap();
        }
        assert_eq!(l.len(), 100);
        assert_eq!(l.as_slice()[99], 99);
        let used_in_place = fba.used();
        assert_eq!(
            used_in_place,
            l.capacity() * 4,
            "last-block growth happens in place"
        );
        // Another allocation in between forces a copy.
        let other = fba.create(5u32).unwrap();
        for i in 100..300 {
            l.push(&fba, i).unwrap();
        }
        assert_eq!(*other, 5);
        assert_eq!(l.as_slice().iter().copied().sum::<u32>(), (0..300).sum());
        assert_eq!(l.pop(), Some(299));
        let mut tiny: ArrayList<u8> = ArrayList::with_capacity(&fba, 2).unwrap();
        let cap = tiny.capacity();
        for _ in 0..cap {
            tiny.push_within(1).unwrap();
        }
        assert_eq!(tiny.push_within(1), Err(OutOfMemory));
    }

    #[test]
    #[should_panic(expected = "different allocator")]
    fn array_list_rejects_a_second_allocator() {
        let mut b1 = [0u8; 256];
        let mut b2 = [0u8; 256];
        let a1 = FixedBufferAllocator::new(&mut b1);
        let a2 = FixedBufferAllocator::new(&mut b2);
        let mut l: ArrayList<u8> = ArrayList::new();
        l.push(&a1, 1).unwrap();
        l.extend_from_slice(&a2, &[0; 64]).unwrap();
    }

    #[test]
    fn every_out_of_memory_path_is_handled() {
        // Zig-style: rerun the operation allowing 0, 1, 2... allocations.
        let mut backing = [0u8; 8192];
        let mut fba = FixedBufferAllocator::new(&mut backing);
        let mut succeeded = false;
        for allow in 0..20 {
            let ok = fba.scope(|a| {
                let failing = FailingAllocator::new(a, allow);
                let mut l: ArrayList<u16> = ArrayList::new();
                (0..200).try_for_each(|i| l.push(&failing, i)).is_ok()
            });
            if ok {
                succeeded = true;
                break;
            }
        }
        assert!(succeeded);
    }

    #[test]
    fn counting_tracks_bytes() {
        let mut backing = [0u8; 1024];
        let fba = FixedBufferAllocator::new(&mut backing);
        let c = CountingAllocator::new(&fba);
        let mut l: ArrayList<u32> = ArrayList::new();
        for i in 0..20 {
            l.push(&c, i).unwrap();
        }
        assert!(c.allocations.get() >= 1);
        assert!(c.peak_bytes.get() >= 80);
        assert!(c.live_bytes.get() >= 80);
    }
}
