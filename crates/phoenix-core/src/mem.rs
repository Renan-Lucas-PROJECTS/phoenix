//! Inline, bounded containers: [`FixedVec`] and [`FixedStr`] keep their
//! storage inside the struct, so they need no allocator at all; pushing past
//! the capacity is a reported failure. For memory that comes from an
//! allocator, see [`crate::alloc`].

use core::fmt;

/// Error returned when a bounded container is full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

/// A vector with inline storage for `N` elements. Only the first `len`
/// slots are ever initialized: creating one costs nothing, whatever `N`
/// (a zeroed array of 1024 blocks was 94 KB of memset per frame on the
/// PS2).
#[derive(Clone, Copy)]
pub struct FixedVec<T: Copy + Default, const N: usize> {
    items: [core::mem::MaybeUninit<T>; N],
    len: usize,
}

impl<T: Copy + Default, const N: usize> Default for FixedVec<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const N: usize> FixedVec<T, N> {
    pub const fn new() -> Self {
        FixedVec {
            items: [const { core::mem::MaybeUninit::uninit() }; N],
            len: 0,
        }
    }

    pub fn push(&mut self, v: T) -> Result<(), Full> {
        if self.len == N {
            return Err(Full);
        }
        self.items[self.len] = core::mem::MaybeUninit::new(v);
        self.len += 1;
        Ok(())
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let v = self.as_slice()[self.len - 1];
        self.len -= 1;
        Some(v)
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn capacity(&self) -> usize {
        N
    }

    pub fn as_slice(&self) -> &[T] {
        // SAFETY: the first `len` items are initialized.
        #[allow(unsafe_code)]
        unsafe {
            core::slice::from_raw_parts(self.items.as_ptr() as *const T, self.len)
        }
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: the first `len` items are initialized.
        #[allow(unsafe_code)]
        unsafe {
            core::slice::from_raw_parts_mut(self.items.as_mut_ptr() as *mut T, self.len)
        }
    }

    pub fn get(&self, i: usize) -> Option<&T> {
        self.as_slice().get(i)
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.as_mut_slice().get_mut(i)
    }

    pub fn iter(&self) -> core::slice::Iter<'_, T> {
        self.as_slice().iter()
    }

    /// Removes element `i`, keeping the order of the others.
    pub fn remove(&mut self, i: usize) -> Option<T> {
        if i >= self.len {
            return None;
        }
        let v = self.as_slice()[i];
        let len = self.len;
        self.as_mut_slice().copy_within(i + 1..len, i);
        self.len -= 1;
        Some(v)
    }

    pub fn is_full(&self) -> bool {
        self.len == N
    }

    /// Keeps the items for which `keep` is true, in order.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let mut w = 0;
        let s = self.as_mut_slice();
        for r in 0..s.len() {
            if keep(&s[r]) {
                s[w] = s[r];
                w += 1;
            }
        }
        self.len = w;
    }
}

impl<T: Copy + Default, const N: usize> core::ops::Deref for FixedVec<T, N> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T: Copy + Default, const N: usize> core::ops::DerefMut for FixedVec<T, N> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

/// A UTF-8 string with inline storage for `N` bytes. Text that does not fit
/// is cut at a character boundary (and `push_str` reports it).
#[derive(Clone, Copy)]
pub struct FixedStr<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Default for FixedStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> FixedStr<N> {
    pub const fn new() -> Self {
        FixedStr {
            bytes: [0; N],
            len: 0,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        let mut f = Self::new();
        let _ = f.push_str(s);
        f
    }

    pub fn as_str(&self) -> &str {
        // Only whole characters are ever copied in, so this cannot fail; the
        // fallback keeps the function total without `unsafe`.
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn set(&mut self, s: &str) {
        self.clear();
        let _ = self.push_str(s);
    }

    pub fn push_str(&mut self, s: &str) -> Result<(), Full> {
        for ch in s.chars() {
            let mut buf = [0u8; 4];
            let enc = ch.encode_utf8(&mut buf).as_bytes();
            if self.len + enc.len() > N {
                return Err(Full);
            }
            self.bytes[self.len..self.len + enc.len()].copy_from_slice(enc);
            self.len += enc.len();
        }
        Ok(())
    }
}

impl<const N: usize> PartialEq for FixedStr<N> {
    fn eq(&self, o: &Self) -> bool {
        self.as_str() == o.as_str()
    }
}

impl<const N: usize> fmt::Write for FixedStr<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.push_str(s).map_err(|_| fmt::Error)
    }
}

impl<const N: usize> fmt::Debug for FixedStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

/// Formats an integer into a [`FixedStr`] (no `alloc::format!`).
pub fn fmt_int<const N: usize>(out: &mut FixedStr<N>, v: i64) {
    use core::fmt::Write;
    out.clear();
    let _ = write!(out, "{v}");
}

/// Formats `v` with `decimals` digits after the point, rounding half up
/// (Godot's `"%.2f" % v`).
pub fn fmt_fixed<const N: usize>(out: &mut FixedStr<N>, v: f32, decimals: u32) {
    use core::fmt::Write;
    out.clear();
    let mut scale = 1i64;
    for _ in 0..decimals {
        scale *= 10;
    }
    let neg = v < 0.0;
    let scaled = crate::math::round(crate::math::abs(v) * scale as f32) as i64;
    let (int, frac) = (scaled / scale, scaled % scale);
    if neg && scaled != 0 {
        let _ = out.push_str("-");
    }
    let _ = write!(out, "{int}");
    if decimals > 0 {
        let _ = write!(out, ".{:0width$}", frac, width = decimals as usize);
    }
}

/// 16-byte aligned data (baked blobs: the PS2 DMA reads them in place).
#[repr(C, align(16))]
pub struct Aligned<T: ?Sized>(pub T);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_vec_is_bounded() {
        let mut v: FixedVec<u8, 3> = FixedVec::new();
        assert!(v.push(1).is_ok() && v.push(2).is_ok() && v.push(3).is_ok());
        assert_eq!(v.push(4), Err(Full));
        assert_eq!(v.as_slice(), &[1, 2, 3]);
        assert_eq!(v.remove(0), Some(1));
        assert_eq!(v.as_slice(), &[2, 3]);
        assert_eq!(v.remove(5), None);
        assert_eq!(v.pop(), Some(3));
        v.clear();
        assert!(v.is_empty());
    }

    #[test]
    fn fixed_str_cuts_on_char_boundary() {
        let mut s: FixedStr<5> = FixedStr::new();
        assert_eq!(s.push_str("ab·c"), Ok(()));
        assert_eq!(s.as_str(), "ab·c");
        assert_eq!(s.push_str("d"), Err(Full));
        let t: FixedStr<3> = FixedStr::from_str("a··");
        assert_eq!(t.as_str(), "a·");
    }

    #[test]
    fn number_formatting() {
        let mut s: FixedStr<16> = FixedStr::new();
        fmt_fixed(&mut s, 0.4, 2);
        assert_eq!(s.as_str(), "0.40");
        fmt_fixed(&mut s, 2.0 / 3.0, 2);
        assert_eq!(s.as_str(), "0.67");
        fmt_fixed(&mut s, -1.005, 1);
        assert_eq!(s.as_str(), "-1.0");
        fmt_int(&mut s, -42);
        assert_eq!(s.as_str(), "-42");
    }
}
