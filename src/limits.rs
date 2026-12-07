//! Per-app rate limits, shared by every feature.

use std::{num::NonZeroU32, time::Duration};

use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};

pub type AppLimiter = DefaultKeyedRateLimiter<String>;

/// A keyed (per app) limiter: `per_sec` steady rate with `burst` on top.
pub fn per_app(per_sec: u32, burst: u32) -> AppLimiter {
    let per_sec = NonZeroU32::new(per_sec).unwrap_or(NonZeroU32::MIN);
    let burst = NonZeroU32::new(burst).unwrap_or(per_sec);
    RateLimiter::keyed(Quota::per_second(per_sec).allow_burst(burst))
}

/// A keyed (per app) daily cap: at most `per_day` at once, refilled evenly over
/// 24 hours. Bounds how much one app (or a leaked token) can add to storage.
pub fn per_app_daily(per_day: u32) -> AppLimiter {
    per_app_window(per_day, Duration::from_secs(86_400))
}

/// A keyed (per app) hourly cap, refilled evenly over the hour.
pub fn per_app_hourly(per_hour: u32) -> AppLimiter {
    per_app_window(per_hour, Duration::from_secs(3_600))
}

fn per_app_window(n: u32, window: Duration) -> AppLimiter {
    let n = NonZeroU32::new(n).unwrap_or(NonZeroU32::MIN);
    let period = window / n.get();
    let quota = Quota::with_period(period.max(Duration::from_nanos(1)))
        .unwrap_or_else(|| Quota::per_second(NonZeroU32::MIN))
        .allow_burst(n);
    RateLimiter::keyed(quota)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_cap_allows_the_day_then_refuses() {
        let l = per_app_daily(3);
        let app = "a".to_owned();
        assert!((0..3).all(|_| l.check_key(&app).is_ok()));
        assert!(l.check_key(&app).is_err());
        assert!(l.check_key(&"b".to_owned()).is_ok());
    }
}
