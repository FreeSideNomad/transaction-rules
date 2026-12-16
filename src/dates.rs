//! Date arithmetic for per-day vectors indexed by day offset.
use jiff::Span;
use jiff::civil::Date;

/// `d` plus `n` days, if representable.
pub fn add_days(d: Date, n: i64) -> Option<Date> {
    d.checked_add(Span::new().try_days(n).ok()?).ok()
}

/// `d` plus a day offset (an index into per-day vectors), if representable.
pub fn add_offset(d: Date, off: usize) -> Option<Date> {
    add_days(d, i64::try_from(off).ok()?)
}

/// The day offset of `to` from `from` as a per-day vector index. A date before `from` maps to
/// `usize::MAX`, past the end of any vector.
pub fn offset_from(from: Date, to: Date) -> usize {
    usize::try_from(days_from(from, to)).unwrap_or(usize::MAX)
}

/// Whole days from `from` to `to` (negative if `to` is earlier).
pub fn days_from(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}
