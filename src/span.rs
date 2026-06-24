//! Source spans: compact, half-open byte ranges into the original source text.
//!
//! A [`Span`] records `start..end` byte offsets. All construction and
//! composition is saturating and order-preserving so that span arithmetic can
//! never overflow or invert, even when fed externally supplied offsets. Span
//! rendering ([`crate::diagnostic`]) clamps spans against the actual source
//! length rather than trusting them.

/// A half-open byte range `[start, end)` into the source text.
///
/// Invariants maintained by every constructor and combinator:
/// - `start <= end`;
/// - for accepted ASCII input the offsets fall on character boundaries
///   (trivially true byte-by-byte);
/// - joining spans never overflows or inverts the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
}

impl Span {
    /// Creates a span covering `[start, end)`.
    ///
    /// If the arguments are reversed they are swapped so the invariant
    /// `start <= end` always holds.
    #[must_use]
    pub fn new(start: usize, end: usize) -> Self {
        if start <= end {
            Self { start, end }
        } else {
            Self {
                start: end,
                end: start,
            }
        }
    }

    /// Creates a zero-width span at `offset`.
    #[must_use]
    pub fn point(offset: usize) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    /// The stable zero-width span used for synthetic end-of-input tokens.
    #[must_use]
    pub fn eof(len: usize) -> Self {
        Self::point(len)
    }

    /// The number of bytes the span covers.
    #[must_use]
    pub fn len(self) -> usize {
        self.end - self.start
    }

    /// Whether the span covers zero bytes.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// Returns the smallest span that covers both `self` and `other`.
    ///
    /// The result starts at the earlier start and ends at the later end, so it
    /// can never invert and never overflows.
    #[must_use]
    pub fn join(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// Clamps the span to `[0, len]`, preserving `start <= end`.
    ///
    /// Used before rendering so an out-of-range span produced by an internal
    /// API can never index outside the source slice.
    #[must_use]
    pub fn clamp_to(self, len: usize) -> Span {
        let start = self.start.min(len);
        let end = self.end.min(len).max(start);
        Span { start, end }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_orders_offsets() {
        assert_eq!(Span::new(5, 2), Span { start: 2, end: 5 });
        assert_eq!(Span::new(2, 5), Span { start: 2, end: 5 });
    }

    #[test]
    fn point_and_eof_are_zero_width() {
        assert!(Span::point(7).is_empty());
        assert_eq!(Span::eof(10), Span { start: 10, end: 10 });
    }

    #[test]
    fn join_covers_both() {
        let a = Span::new(2, 4);
        let b = Span::new(8, 10);
        assert_eq!(a.join(b), Span { start: 2, end: 10 });
        assert_eq!(b.join(a), Span { start: 2, end: 10 });
    }

    #[test]
    fn clamp_never_exceeds_len() {
        let s = Span::new(3, 100).clamp_to(10);
        assert_eq!(s, Span { start: 3, end: 10 });
        let past = Span::new(50, 60).clamp_to(10);
        assert_eq!(past, Span { start: 10, end: 10 });
    }

    #[test]
    fn len_matches_range() {
        assert_eq!(Span::new(4, 9).len(), 5);
    }
}
