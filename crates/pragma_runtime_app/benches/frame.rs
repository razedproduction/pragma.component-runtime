//! The runtime's own cost per frame (`docs/performance.md`, roadmap M1): an app without modules,
//! an app with a no-op system in every phase (the target: ≤ 20 µs on 8 cores, ≤ 40 µs on 1
//! worker), and the cost of each additional fixed step of a no-op `FixedUpdate` (≤ 3 µs).
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
use pragma_runtime_app::core::pragma_ecs::World;
use pragma_runtime_app::core::{BuildCx, FrameInput, Module, Phase, RuntimeError, TimeConfig};
use pragma_runtime_app::{App, AppConfig};

const DT: Duration = Duration::from_millis(10);

/// A no-op system in every phase, and one exclusive step.
struct AllPhases;

impl Module for AllPhases {
    fn name(&self) -> &'static str {
        "bench"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        for phase in Phase::ALL {
            cx.add_system(phase, "noop", || {})?;
        }
        cx.add_exclusive_step(
            Phase::PostUpdate,
            "noop",
            |_: &mut World, _: &ThreadPool| Ok(()),
        )?;
        Ok(())
    }
}

fn app(workers: usize, modules: bool) -> App {
    let config = AppConfig::default().with_workers(workers).with_time(
        TimeConfig::default()
            .with_fixed_dt(DT)
            .with_max_steps_per_frame(8),
    );
    let mut builder = App::builder(config).unwrap();
    if modules {
        builder.add_module(AllPhases).unwrap();
    }
    let mut app = builder.build().unwrap();
    app.start().unwrap();
    app
}

/// Runs frames of `steps` fixed steps each.
fn bench_frames(c: &mut Criterion, name: &str, mut app: App, steps: u32) {
    let mut input = FrameInput::new();
    let mut now = Duration::ZERO;
    c.bench_function(name, |b| {
        b.iter(|| {
            now += DT * steps;
            input.clear();
            input.now = now;
            app.frame(black_box(&mut input)).unwrap();
        });
    });
}

fn frame(c: &mut Criterion) {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1));
    bench_frames(c, "frame/no_modules/0_steps", app(1, false), 0);
    bench_frames(c, "frame/all_phases/0_steps/1_worker", app(1, true), 0);
    bench_frames(
        c,
        &format!("frame/all_phases/0_steps/{n}_workers"),
        app(n, true),
        0,
    );
    bench_frames(c, "frame/all_phases/1_step/1_worker", app(1, true), 1);
    bench_frames(c, "frame/all_phases/4_steps/1_worker", app(1, true), 4);
    bench_frames(
        c,
        &format!("frame/all_phases/4_steps/{n}_workers"),
        app(n, true),
        4,
    );
}

criterion_group!(benches, frame);
criterion_main!(benches);
