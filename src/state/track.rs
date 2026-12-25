//! Where everything stands on a slider.

use std::ops::RangeInclusive;

/// How close to a mark the handle is caught by it, and how wide a step has to be to do without
/// that. In pixels at 100%.
const CATCH: f64 = 6.;
const WIDE: f64 = 3.;

/// A stretch of the slider, from 0 at the low end to 1 at the high one.
pub type Span = (f32, f32);

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub range: RangeInclusive<i64>,
    /// Where the handle is. This and `applied` stay inside the range.
    pub value: f64,
    /// What nvoc reports.
    pub applied: f64,
    /// Without any tuning.
    pub stock: i64,
}

impl Track {
    pub fn new(range: RangeInclusive<i64>, value: f64, applied: f64, stock: i64) -> Self {
        let inside = |v: f64| v.clamp(*range.start() as f64, *range.end() as f64);
        Self { value: inside(value), applied: inside(applied), stock, range }
    }

    /// Computed like the place of the slider's own handle.
    fn place(&self, value: f64) -> f32 {
        let (low, high) = (*self.range.start() as f32, *self.range.end() as f32);
        (value as f32 - low) / (high - low)
    }

    pub fn handle(&self) -> f32 {
        self.place(self.value)
    }

    pub fn stock_mark(&self) -> Option<f32> {
        self.range.contains(&self.stock).then(|| self.place(self.stock as f64))
    }

    /// Where the applied value is, if the handle is elsewhere.
    pub fn applied_mark(&self) -> Option<f32> {
        (self.value != self.applied).then(|| self.place(self.applied))
    }

    /// What Apply would change, on whichever side of the handle it is.
    pub fn change(&self) -> Option<Span> {
        self.applied_mark().map(|applied| ordered(applied, self.handle()))
    }

    /// The tuning that stays: from the stock value, or the end that is closest to it, to the
    /// handle or to the applied value, whichever comes first.
    pub fn fill(&self) -> Option<Span> {
        let stock = self.stock.clamp(*self.range.start(), *self.range.end()) as f64;
        let [applied, value] = [self.applied, self.value].map(|v| v - stock);
        let kept = if applied * value <= 0. {
            return None;
        } else if applied.abs() < value.abs() {
            self.applied
        } else {
            self.value
        };
        Some(ordered(self.place(stock), self.place(kept)))
    }

    /// The value for a mouse at `at`, on a slider of `width` pixels at 100%. Counts in `step`s from
    /// 0. The ends, the stock value and the applied one can be reached whatever they are.
    pub fn snap(&self, at: f32, width: f32, step: i64) -> f64 {
        let (low, high) = (*self.range.start() as f64, *self.range.end() as f64);
        let (step, pixels) = (step as f64, f64::from(width) / (high - low));
        let value = low + f64::from(at) * (high - low);
        let stock = Some(self.stock as f64).filter(|s| (low..=high).contains(s));
        let marks = [Some(self.applied), stock].into_iter().flatten();
        // The mouse can be beyond an end, but not beyond a mark next to it.
        if at <= 0. {
            return low;
        }
        if at >= 1. {
            return high;
        }
        let nearest = |values: &mut dyn Iterator<Item = f64>| {
            values.min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs())).unwrap_or(value)
        };
        let mark = nearest(&mut marks.clone());
        if step * pixels < WIDE && (mark - value).abs() * pixels <= CATCH {
            return mark;
        }
        // Without a negative zero.
        let round = ((value / step).round() * step).clamp(low, high) + 0.;
        nearest(&mut [round, low, high].into_iter().chain(marks))
    }
}

fn ordered(a: f32, b: f32) -> Span {
    (a.min(b), a.max(b))
}
