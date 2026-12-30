//! A vertical scrollbar exposes a fraction, not the number of document
//! pixels. Calibrate with the actual growth of the stitched image.
#[derive(Default, Debug)]
pub struct AutoScroll {
    sent_at: Option<usize>,
    fraction: f64,
    idle_ticks: u8,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Wait,
    Scroll(f64),
    Pause,
}

impl AutoScroll {
    /// Called every 300 ms. Both dimensions are in captured pixels.
    pub fn next_step(&mut self, height: usize, viewport: f64) -> Step {
        if height == 0 {
            return Step::Wait;
        }
        if let Some(last) = self.sent_at {
            if height == last {
                self.idle_ticks += 1;
                return match self.idle_ticks {
                    3 => Step::Scroll(self.fraction),
                    6.. => Step::Pause,
                    _ => Step::Wait,
                };
            }
            let growth = height.saturating_sub(last).max(1) as f64;
            // Never accelerate by more than 3x after a tiny or late update.
            self.fraction =
                (self.fraction * (viewport * 0.20 / growth).min(3.)).clamp(0.000_001, 0.20);
        } else {
            self.fraction = 0.004;
        }
        self.sent_at = Some(height);
        self.idle_ticks = 0;
        Step::Scroll(self.fraction)
    }
}

/// Only advance a valid vertical scrollbar, stopping at the end of its range.
pub fn advance(value: f64, min: f64, max: f64, fraction: f64) -> Option<f64> {
    if ![value, min, max, fraction].iter().all(|v| v.is_finite())
        || !(min..max).contains(&value)
        || !(0.0..=0.2).contains(&fraction)
    {
        return None;
    }
    let next = (value + (max - min) * fraction).min(max);
    (next > value).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waits_for_first_frame_and_stops_at_bottom() {
        let mut p = AutoScroll::default();
        assert_eq!(p.next_step(0, 500.), Step::Wait);
        assert_eq!(p.next_step(500, 500.), Step::Scroll(0.004));
        assert_eq!(p.next_step(500, 500.), Step::Wait);
        let step = p.next_step(600, 500.);
        assert_eq!(step, Step::Scroll(0.004));
        for expected in [
            Step::Wait,
            Step::Wait,
            step,
            Step::Wait,
            Step::Wait,
            Step::Pause,
        ] {
            assert_eq!(p.next_step(600, 500.), expected)
        }
    }

    #[test]
    fn adapts_to_measured_scroll_distance_without_overshooting_bounds() {
        let mut p = AutoScroll::default();
        p.next_step(1000, 1000.);
        assert_eq!(p.next_step(1400, 1000.), Step::Scroll(0.002));
        assert_eq!(p.next_step(1401, 1000.), Step::Scroll(0.006));
        assert_eq!(advance(2., 0., 100., 0.05), Some(7.));
        assert_eq!(advance(0.99, 0., 1., 0.05), Some(1.));
        assert_eq!(advance(1., 0., 1., 0.05), None);
        assert_eq!(advance(f64::NAN, 0., 1., 0.05), None);
        assert_eq!(advance(-2., 0., 1., 0.05), None);
    }
}
