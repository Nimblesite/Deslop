//! Generic stack-inline-first vector that spills transparently to a heap `Vec`
//! past `N` elements, shared by [`crate::DisjointSets`], [`crate::PostingBucket`],
//! and [`crate::fnv::SmallMap`].

/// Stack-inline-first storage backed by a fixed array up to `N` elements and a
/// heap `Vec` beyond `N`.
#[derive(Debug, Clone)]
pub(crate) enum InlineVec<T, const N: usize> {
    /// Fixed stack buffer; only `..len` is active.
    Inline {
        /// Stack storage array.
        buf: [T; N],
        /// Active element count (`<= N`).
        len: usize,
    },
    /// Heap vector once the collection grows past `N`.
    #[cfg(not(kani))]
    Heap(Vec<T>),
}

impl<T, const N: usize> InlineVec<T, N> {
    /// Constructs an inline vector from a pre-initialized array and active length.
    pub(crate) const fn from_array(buf: [T; N], len: usize) -> Self {
        Self::Inline { buf, len }
    }

    /// Allocates heap storage directly from a `Vec` (used when initial length `> N`).
    #[cfg(not(kani))]
    pub(crate) fn from_vec(vec: Vec<T>) -> Self {
        Self::Heap(vec)
    }

    /// Under Kani, exceeding inline capacity `N` fails verification rather than
    /// symbolically expanding dynamic heap allocation.
    #[cfg(kani)]
    pub(crate) fn overflow_in_kani(fallback: [T; N]) -> Self {
        kani::assert(false, "Kani harness exceeded InlineVec inline capacity");
        Self::Inline {
            buf: fallback,
            len: 0,
        }
    }

    /// Active element count.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Inline { len, .. } => *len,
            #[cfg(not(kani))]
            Self::Heap(vec) => vec.len(),
        }
    }

    /// True when the vector holds zero active elements.
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Active elements as a contiguous slice.
    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Inline { buf, len } => buf.get(..*len).unwrap_or(&[]),
            #[cfg(not(kani))]
            Self::Heap(vec) => vec.as_slice(),
        }
    }

    /// Active elements as a contiguous mutable slice.
    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        match self {
            Self::Inline { buf, len } => buf.get_mut(..*len).unwrap_or(&mut []),
            #[cfg(not(kani))]
            Self::Heap(vec) => vec.as_mut_slice(),
        }
    }

    /// Appends `value`, spilling from inline storage to a heap `Vec` past `N`.
    pub(crate) fn push(&mut self, value: T) {
        match self {
            Self::Inline { buf, len } => {
                if let Some(slot) = buf.get_mut(*len) {
                    *slot = value;
                    *len = len.saturating_add(1);
                    return;
                }
                self.spill_and_push(value);
            }
            #[cfg(not(kani))]
            Self::Heap(vec) => vec.push(value),
        }
    }

    /// Moves active inline items into a heap `Vec` and appends `value`.
    #[cfg(not(kani))]
    fn spill_and_push(&mut self, value: T) {
        let mut vec = Vec::with_capacity(N.saturating_mul(2).max(1));
        if let Self::Inline { buf, len } = std::mem::replace(self, Self::Heap(Vec::new())) {
            vec.extend(buf.into_iter().take(len));
        }
        vec.push(value);
        *self = Self::Heap(vec);
    }

    /// Under Kani, spilling past `N` fails verification.
    #[cfg(kani)]
    fn spill_and_push(&mut self, _value: T) {
        kani::assert(false, "Kani harness exceeded InlineVec inline capacity");
    }
}

impl<U, const N: usize> InlineVec<Option<U>, N> {
    /// Creates an empty inline vector of `Option<U>` with zero initialization loop.
    pub(crate) const fn new_none() -> Self {
        Self::Inline {
            buf: [const { None }; N],
            len: 0,
        }
    }

    /// Drains all `Some` items out of the inline vector.
    #[cfg(not(kani))]
    pub(crate) fn into_some_iter(self) -> impl Iterator<Item = U> {
        match self {
            Self::Inline { buf, len } => buf.into_iter().take(len).flatten().collect::<Vec<_>>(),
            Self::Heap(vec) => vec.into_iter().flatten().collect::<Vec<_>>(),
        }
        .into_iter()
    }
}
