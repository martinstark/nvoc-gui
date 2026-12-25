use std::{collections::VecDeque, time::Duration};

/// How far back the charts go.
pub const WINDOW: Duration = Duration::from_secs(120);

/// How far labels are apart at least, from one to the next, in pixels at 100%.
const APART: f64 = 14.;

/// When a reading was taken. All times are on a clock that also runs during suspend.
#[derive(Debug, Clone, Copy)]
pub struct Poll {
    pub at: Duration,
    /// How long nvoc ran, without suspend.
    pub took: Duration,
    /// The longest interval in force since the previous poll.
    pub every: Duration,
}

impl Poll {
    /// The previous reading may be this old before the time in between counts as missing.
    fn reach(&self) -> Duration {
        self.every * 2 + self.took
    }
}

#[derive(Debug)]
struct Point {
    at: Duration,
    value: Option<f64>,
    /// Follows the previous reading without a gap.
    joined: bool,
}

#[derive(Debug, Default)]
pub struct History(VecDeque<Point>);

impl History {
    pub fn push(&mut self, value: Option<f64>, poll: Poll) {
        let joined = self
            .0
            .back()
            .is_some_and(|p| p.value.is_some() && poll.at.saturating_sub(p.at) <= poll.reach());
        self.0.push_back(Point { at: poll.at, value, joined });
        // The newest expired point stays: its line enters the chart from the left.
        while self.0.get(1).is_some_and(|p| p.at + WINDOW <= poll.at) {
            self.0.pop_front();
        }
    }

    pub fn is_blank(&self, now: Duration) -> bool {
        !self.0.iter().any(|p| p.value.is_some() && p.at + WINDOW > now)
    }

    /// Unbroken stretches of `(age in seconds, value)`, oldest first.
    pub fn runs(&self, now: Duration) -> Vec<Vec<(f64, f64)>> {
        let mut runs: Vec<Vec<_>> = vec![];
        for p in &self.0 {
            let Some(value) = p.value else { continue };
            let point = (now.saturating_sub(p.at).as_secs_f64(), value);
            match runs.last_mut() {
                Some(run) if p.joined => run.push(point),
                _ => runs.push(vec![point]),
            }
        }
        runs
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Scale {
    /// Two to four round steps that hold all values. `smallest` keeps noise from filling the chart.
    pub fn fit(values: impl Iterator<Item = f64> + Clone, smallest: f64) -> Self {
        let low = values.clone().fold(f64::INFINITY, f64::min);
        let high = values.fold(f64::NEG_INFINITY, f64::max);
        if low > high {
            return Self { min: 0., max: smallest * 2., step: smallest };
        }
        // A step far smaller than the values would get lost in rounding.
        let smallest = smallest.max(high.abs() * 1e-6);
        let bounds = |step: f64| ((low / step).floor() * step, (high / step).ceil() * step);
        let step = (0..300)
            .flat_map(|i| [1., 2., 5.].map(|m| m * smallest * 10f64.powi(i)))
            .find(|&step| bounds(step).1 - bounds(step).0 <= step * 4.)
            .unwrap_or(f64::MAX);
        let (mut min, mut max) = bounds(step);
        // A flat line spans no step, or one.
        for _ in 0..2 {
            if max - min >= step * 2. {
                break;
            }
            // Grow where the values are closest to the edge, but not below zero.
            if max - high <= low - min || min < step { max += step } else { min -= step }
        }
        Self { min, max, step }
    }

    /// From 0 at the bottom to 1 at the top.
    pub fn place(&self, value: f64) -> f64 {
        (value - self.min) / (self.max - self.min)
    }

    /// The ticks that get a label on a plot of this height, in pixels at 100%. Between the ends
    /// only as many as fit.
    pub fn labels(&self, height: f64) -> Vec<f64> {
        let ticks: Vec<_> = self.ticks().collect();
        let steps = ticks.len() - 1;
        let fits = |every: &usize| {
            steps.is_multiple_of(*every) && height / steps as f64 * *every as f64 >= APART
        };
        let every = (1..=steps).find(fits).unwrap_or(steps);
        ticks.into_iter().step_by(every).collect()
    }

    pub fn ticks(&self) -> impl Iterator<Item = f64> + use<> {
        let Self { min, max, step } = *self;
        (0..=((max - min) / step).round() as u32).map(move |i| min + f64::from(i) * step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    /// `(at, took, every, value)`, all in seconds.
    fn history(points: &[(f64, f64, f64, Option<f64>)]) -> History {
        let mut h = History::default();
        for &(at, took, every, value) in points {
            h.push(value, Poll { at: secs(at), took: secs(took), every: secs(every) });
        }
        h
    }

    #[test]
    fn places_readings_by_time() {
        let h = history(&[(10., 0., 1., Some(1.)), (11.5, 0., 1., Some(2.))]);
        assert_eq!(h.runs(secs(12.)), [vec![(2., 1.), (0.5, 2.)]]);
    }

    #[test]
    fn breaks_at_a_missing_reading() {
        let h = history(&[
            (1., 0., 1., Some(1.)),
            (2., 0., 1., None),
            (3., 0., 1., Some(3.)),
            (4., 0., 1., Some(4.)),
        ]);
        assert_eq!(h.runs(secs(4.)), [vec![(3., 1.)], vec![(1., 3.), (0., 4.)]]);
    }

    #[test]
    fn breaks_when_nothing_was_read_for_a_while() {
        let h = history(&[(1., 0., 1., Some(1.)), (60., 0., 1., Some(2.))]);
        assert_eq!(h.runs(secs(60.)).len(), 2);
    }

    #[test]
    fn slow_reads_and_slow_polling_are_not_gaps() {
        let slow = history(&[(1., 0., 1., Some(1.)), (5., 4., 1., Some(2.))]);
        assert_eq!(slow.runs(secs(5.)), [vec![(4., 1.), (0., 2.)]]);
        let hidden = history(&[(1., 0., 1., Some(1.)), (6., 0., 5., Some(2.))]);
        assert_eq!(hidden.runs(secs(6.)).len(), 1);
    }

    #[test]
    fn forgets_what_left_the_window_but_keeps_its_line() {
        let mut h = History::default();
        for i in 0..500 {
            h.push(Some(f64::from(i)), Poll { at: SEC * i, took: secs(0.), every: SEC });
        }
        let runs = h.runs(SEC * 499);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len(), 121);
        assert_eq!(runs[0][0], (120., 379.));
    }

    #[test]
    fn is_blank_without_a_reading_in_the_window() {
        assert!(History::default().is_blank(SEC));
        assert!(history(&[(1., 0., 1., None)]).is_blank(SEC));
        let h = history(&[(1., 0., 1., Some(1.)), (2., 0., 1., None)]);
        assert!(!h.is_blank(SEC * 120));
        assert!(h.is_blank(SEC * 121));
    }

    #[test]
    fn scales_any_flat_line() {
        for value in [0., 1e15, 1e18, 3e19, 1e100, f64::MAX / 4.] {
            let s = Scale::fit([value].into_iter(), 20.);
            assert!((0. ..=1.).contains(&s.place(value)), "{value}: {s:?}");
            assert!((2..=5).contains(&s.ticks().count()), "{value}: {s:?}");
        }
    }

    #[test]
    fn labels_have_room() {
        let labels = |max: f64, height| Scale { min: 0., max, step: 1. }.labels(height);
        assert_eq!(labels(4., 56.), [0., 1., 2., 3., 4.]);
        assert_eq!(labels(4., 55.), [0., 2., 4.]);
        assert_eq!(labels(4., 27.), [0., 4.]);
        assert_eq!(labels(3., 42.), [0., 1., 2., 3.]);
        // Two of three steps would leave out the highest.
        assert_eq!(labels(3., 41.), [0., 3.]);
        assert_eq!(labels(2., 27.), [0., 2.]);
        assert_eq!(labels(2., 0.), [0., 2.]);
    }

    #[test]
    fn scales_to_round_steps() {
        let fit = |values: &[f64], smallest| {
            let s = Scale::fit(values.iter().copied(), smallest);
            (s.min, s.max, s.step)
        };
        assert_eq!(fit(&[210., 2850.], 500.), (0., 3000., 1000.));
        assert_eq!(fit(&[2850.], 500.), (2500., 3500., 500.));
        assert_eq!(fit(&[45., 45.], 5.), (40., 50., 5.));
        assert_eq!(fit(&[0.], 50.), (0., 100., 50.));
        assert_eq!(fit(&[34., 590.], 20.), (0., 600., 200.));
        assert_eq!(fit(&[], 5.), (0., 10., 5.));
        let s = Scale::fit([210., 2850.].into_iter(), 500.);
        assert_eq!(s.ticks().collect::<Vec<_>>(), [0., 1000., 2000., 3000.]);
        assert_eq!(s.place(1500.), 0.5);
    }
}
