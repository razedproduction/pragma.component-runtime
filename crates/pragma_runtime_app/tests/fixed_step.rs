//! The fixed-step accumulator against an exact rational oracle, for every overrun policy
//! (DECISIONS #12, #40; roadmap M1).
//!
//! The oracle keeps time as exact rationals of seconds (numerator in nanoseconds over 10^9,
//! with the slowdown as an exact fraction), runs the fixed steps by repeated subtraction, and
//! checks the accumulator's plan frame by frame: the steps, the virtual delta, the dropped and
//! clamped time, the backlog and `alpha`, and that no time is created or lost
//! (`Σ delta = steps × dt + Σ dropped + accumulated`).
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

use std::time::Duration;

use pragma_runtime_app::FixedStep;
use pragma_runtime_app::core::{OverrunPolicy, TimeConfig, TimeControl};
use proptest::prelude::*;

/// An exact non-negative rational `num / den`.
#[derive(Debug, Clone, Copy)]
struct Q {
    num: u128,
    den: u128,
}

impl Q {
    fn ns(ns: u128) -> Self {
        Self { num: ns, den: 1 }
    }
    fn add(self, o: Self) -> Self {
        Self {
            num: self.num * o.den + o.num * self.den,
            den: self.den * o.den,
        }
    }
    fn sub(self, o: Self) -> Self {
        Self {
            num: self.num * o.den - o.num * self.den,
            den: self.den * o.den,
        }
    }
    fn ge(self, o: Self) -> bool {
        self.num * o.den >= o.num * self.den
    }
    fn min(self, o: Self) -> Self {
        if self.ge(o) { o } else { self }
    }
    fn floor(self) -> u128 {
        self.num / self.den
    }
    fn reduce(self) -> Self {
        let g = gcd(self.num, self.den).max(1);
        Self {
            num: self.num / g,
            den: self.den / g,
        }
    }
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The oracle's state.
struct Oracle {
    dt: Q,
    max_steps: u32,
    policy: OverrunPolicy,
    percent: u128,
    max_delta: Q,
    acc: Q,
    slowing: bool,
}

struct Expected {
    delta: u128,
    clamped: u128,
    steps: u32,
    dropped: Q,
    backlog: Q,
    /// `alpha` as the exact fraction left over `dt`.
    alpha: Q,
    slowed: bool,
}

impl Oracle {
    fn frame(&mut self, real: u128, scale_num: u128, scale_den: u128, paused: bool) -> Expected {
        let real = Q::ns(real);
        let base = if paused {
            Q::ns(0)
        } else if self.policy == OverrunPolicy::Strict {
            real
        } else {
            real.min(self.max_delta)
        };
        let clamped = if paused { Q::ns(0) } else { real.sub(base) };
        // Scales in the test are binary fractions, exact in f64; rounding to a nanosecond is
        // half away from zero, as `f64::round`.
        let scaled = Q {
            num: base.num * scale_num,
            den: base.den * scale_den,
        };
        let mut delta = (scaled.num * 2 + scaled.den) / (scaled.den * 2);
        let slowed = self.slowing && self.policy == OverrunPolicy::SlowDown;
        if slowed {
            delta = delta * self.percent / 100;
        }
        self.acc = self.acc.add(Q::ns(delta)).reduce();
        let mut steps = 0;
        while self.acc.ge(self.dt) && steps < self.max_steps {
            self.acc = self.acc.sub(self.dt).reduce();
            steps += 1;
        }
        let mut whole = 0_u128;
        let mut rest = self.acc;
        while rest.ge(self.dt) {
            rest = rest.sub(self.dt).reduce();
            whole += 1;
        }
        let keep_whole = match self.policy {
            OverrunPolicy::DropTime => 0,
            OverrunPolicy::SlowDown => whole.min(u128::from(self.max_steps)),
            _ => whole,
        };
        let dropped = Q {
            num: (whole - keep_whole) * self.dt.num,
            den: self.dt.den,
        };
        self.acc = self.acc.sub(dropped).reduce();
        self.slowing = self.policy == OverrunPolicy::SlowDown && self.acc.ge(self.dt);
        Expected {
            delta,
            clamped: clamped.floor(),
            steps,
            dropped,
            backlog: Q {
                num: keep_whole * self.dt.num,
                den: self.dt.den,
            },
            alpha: Q {
                num: rest.num * self.dt.den,
                den: rest.den * self.dt.num,
            }
            .reduce(),
            slowed,
        }
    }
}

fn policy() -> impl Strategy<Value = OverrunPolicy> {
    prop_oneof![
        Just(OverrunPolicy::DropTime),
        Just(OverrunPolicy::SlowDown),
        Just(OverrunPolicy::Strict),
    ]
}

/// A frame: real delta (mostly short, sometimes a hitch), scale as a binary fraction, paused.
fn frame() -> impl Strategy<Value = (u64, (u128, u128), bool)> {
    (
        prop_oneof![
            8 => 0_u64..40_000_000,
            2 => 40_000_000_u64..400_000_000,
            1 => Just(0_u64),
        ],
        prop_oneof![
            6 => Just((1, 1)),
            1 => Just((1, 2)),
            1 => Just((2, 1)),
            1 => Just((3, 4)),
            1 => Just((0, 1)),
        ],
        prop::bool::weighted(0.05),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn the_accumulator_matches_the_rational_oracle(
        dt in prop_oneof![Just(16_666_667_u64), 1_000_000_u64..50_000_000, Just(999_999_u64)],
        max_steps in 1_u32..6,
        policy in policy(),
        percent in 1_u8..100,
        max_delta in prop_oneof![Just(250_000_000_u64), 1_000_000_u64..500_000_000],
        frames in prop::collection::vec(frame(), 1..120),
    ) {
        let config = TimeConfig::default()
            .with_fixed_dt(Duration::from_nanos(dt))
            .with_max_steps_per_frame(max_steps)
            .with_overrun(policy)
            .with_slowdown_percent(percent)
            .with_max_delta(Duration::from_nanos(max_delta));
        let mut fixed = FixedStep::new(config).unwrap();
        let mut oracle = Oracle {
            dt: Q::ns(u128::from(dt)),
            max_steps,
            policy,
            percent: u128::from(percent),
            max_delta: Q::ns(u128::from(max_delta)),
            acc: Q::ns(0),
            slowing: false,
        };
        let (mut total_delta, mut total_steps, mut total_dropped) = (0_u128, 0_u128, 0_u128);
        for (real, (num, den), paused) in frames {
            let mut control = TimeControl::default();
            control.scale = num as f64 / den as f64;
            control.paused = paused;
            let plan = fixed.advance(Duration::from_nanos(real), control);
            let expected = oracle.frame(u128::from(real), num, den, paused);

            prop_assert_eq!(plan.delta.as_nanos(), expected.delta);
            prop_assert_eq!(plan.clamped.as_nanos(), expected.clamped);
            prop_assert_eq!(plan.steps, expected.steps);
            prop_assert!(plan.steps <= max_steps);
            prop_assert_eq!(plan.dropped.as_nanos(), expected.dropped.floor());
            prop_assert_eq!(plan.backlog.as_nanos(), expected.backlog.floor());
            prop_assert_eq!(plan.slowed, expected.slowed);
            let alpha = expected.alpha.num as f64 / expected.alpha.den as f64;
            prop_assert!(alpha < 1.0);
            prop_assert!(plan.alpha >= 0.0 && plan.alpha < 1.0);
            prop_assert!((f64::from(plan.alpha) - alpha).abs() <= 1e-6, "{} vs {alpha}", plan.alpha);
            if policy == OverrunPolicy::DropTime {
                prop_assert_eq!(plan.backlog, Duration::ZERO);
            }
            if policy == OverrunPolicy::Strict {
                prop_assert_eq!(plan.dropped, Duration::ZERO);
            }
            if policy != OverrunPolicy::Strict {
                prop_assert!(plan.delta.as_nanos() <= u128::from(max_delta) * 2);
            }

            total_delta += plan.delta.as_nanos();
            total_steps += u128::from(plan.steps);
            total_dropped += plan.dropped.as_nanos();
            // Conservation: no time is created or lost.
            prop_assert_eq!(
                total_delta,
                total_steps * u128::from(dt) + total_dropped + fixed.accumulated().as_nanos()
            );
        }
    }
}

#[test]
fn slow_down_slows_the_virtual_clock_until_the_backlog_is_consumed() {
    let config = TimeConfig::default()
        .with_fixed_dt(Duration::from_millis(10))
        .with_max_steps_per_frame(2)
        .with_overrun(OverrunPolicy::SlowDown);
    let mut fixed = FixedStep::new(config).unwrap();
    let play = TimeControl::default();
    // A 50 ms frame: 2 steps run, 3 steps are left and 1 of them dropped (at most 2 kept).
    let plan = fixed.advance(Duration::from_millis(50), play);
    assert_eq!((plan.steps, plan.dropped), (2, Duration::from_millis(10)));
    assert_eq!(plan.backlog, Duration::from_millis(20));
    // The next frames run at half speed until the backlog is gone.
    let plan = fixed.advance(Duration::from_millis(10), play);
    assert!(plan.slowed);
    assert_eq!(plan.delta, Duration::from_millis(5));
    assert_eq!(plan.steps, 2);
    let plan = fixed.advance(Duration::from_millis(10), play);
    assert!(
        !plan.slowed,
        "the backlog was consumed by the previous frame"
    );
    assert_eq!(plan.delta, Duration::from_millis(10));
}

#[test]
fn max_delta_clamps_except_in_strict() {
    let config = TimeConfig::default()
        .with_fixed_dt(Duration::from_millis(10))
        .with_max_delta(Duration::from_millis(100));
    let mut drop = FixedStep::new(config).unwrap();
    let plan = drop.advance(Duration::from_secs(3), TimeControl::default());
    assert_eq!(plan.delta, Duration::from_millis(100));
    assert_eq!(plan.clamped, Duration::from_millis(2900));
    let mut strict = FixedStep::new(config.with_overrun(OverrunPolicy::Strict)).unwrap();
    let plan = strict.advance(Duration::from_secs(3), TimeControl::default());
    assert_eq!(
        (plan.delta, plan.clamped),
        (Duration::from_secs(3), Duration::ZERO)
    );
    assert_eq!(plan.backlog, Duration::from_millis(2960));
}

#[test]
fn alpha_stays_below_one_for_a_long_step() {
    let config = TimeConfig::default().with_fixed_dt(Duration::from_secs(1000));
    let mut fixed = FixedStep::new(config.with_overrun(OverrunPolicy::Strict)).unwrap();
    let plan = fixed.advance(
        Duration::from_nanos(999_999_999_999),
        TimeControl::default(),
    );
    assert_eq!(plan.steps, 0);
    assert!(plan.alpha < 1.0);
}
