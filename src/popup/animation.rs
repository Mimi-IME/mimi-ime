use std::time::{Duration, Instant};

/// A small scalar transition used for popup opacity and candidate highlight.
#[derive(Debug, Clone, Copy)]
pub struct ScalarAnimation {
    from: f32,
    to: f32,
    started_at: Instant,
    duration: Duration,
    easing: Easing,
}

#[derive(Debug, Clone, Copy)]
pub enum Easing {
    EaseOutCubic,
    EaseInOutCubic,
}

impl ScalarAnimation {
    pub fn new(from: f32, to: f32, duration: Duration, easing: Easing) -> Self {
        Self {
            from,
            to,
            started_at: Instant::now(),
            duration: duration.max(Duration::from_millis(1)),
            easing,
        }
    }

    pub fn sample(self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f32();
        let duration = self.duration.as_secs_f32();
        let t = (elapsed / duration).clamp(0.0, 1.0);
        let eased = match self.easing {
            Easing::EaseOutCubic => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOutCubic => {
                if t < 0.5 {
                    4.0 * t.powi(3)
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
        };
        self.from + (self.to - self.from) * eased
    }

    pub fn finished(self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) >= self.duration
    }

    pub fn target(self) -> f32 {
        self.to
    }
}

#[cfg(test)]
mod tests {
    use super::{Easing, ScalarAnimation};
    use std::time::{Duration, Instant};

    #[test]
    fn animation_reaches_target() {
        let animation = ScalarAnimation::new(
            0.0,
            1.0,
            Duration::from_millis(100),
            Easing::EaseOutCubic,
        );

        let end = Instant::now() + Duration::from_millis(100);

        assert_eq!(animation.sample(end), 1.0);
        assert!(animation.finished(end));
    }

    #[test]
    fn animation_starts_at_origin() {
        let start = Instant::now();
        let animation =
            ScalarAnimation::new(2.0, 6.0, Duration::from_millis(100), Easing::EaseInOutCubic);
        assert_eq!(animation.sample(start), 2.0);
    }
}
