//! Auto scrolling advances one step at a time. It never tries to force a
//! disconnected page past a gap or continuously scroll a page at its end.
#[derive(Default, Debug)]
pub struct AutoScroll {
    sent_at: Option<usize>,
    idle_ticks: u8,
}
#[derive(Debug, PartialEq)]
pub enum Step {
    Wait,
    Scroll(i32),
    Pause,
}
impl AutoScroll {
    /// Called every 300 ms, with the height of the confirmed document.
    pub fn next_step(&mut self, height: usize, viewport: f64) -> Step {
        if height == 0 {
            return Step::Wait;
        }
        if self.sent_at == Some(height) {
            self.idle_ticks += 1;
            if self.idle_ticks >= 6 {
                return Step::Pause;
            }
            if self.idle_ticks != 3 {
                return Step::Wait;
            }
        } else {
            self.sent_at = Some(height);
            self.idle_ticks = 0;
        }
        Step::Scroll(-(viewport * 0.22).clamp(8., 180.).round() as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waits_for_first_frame_and_stops_at_bottom() {
        let mut p = AutoScroll::default();
        assert_eq!(p.next_step(0, 500.), Step::Wait);
        assert_eq!(p.next_step(500, 500.), Step::Scroll(-110));
        assert_eq!(p.next_step(500, 500.), Step::Wait);
        assert_eq!(p.next_step(625, 500.), Step::Scroll(-110));
        for step in [
            Step::Wait,
            Step::Wait,
            Step::Scroll(-110),
            Step::Wait,
            Step::Wait,
            Step::Pause,
        ] {
            assert_eq!(p.next_step(625, 500.), step)
        }
    }
}
