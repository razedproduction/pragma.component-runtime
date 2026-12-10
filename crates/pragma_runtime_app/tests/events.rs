//! Events are updated once per frame (DECISIONS #34): an event written in any phase or fixed step
//! is read exactly once by every reader that runs between its publication and the end of the
//! next frame, whatever the number of fixed steps (0..k) per frame (roadmap M1).
//!
//! Every phase has a writer and a reader. The oracle replays the frame's timeline (the phase runs,
//! `FixedUpdate` as many times as the report says): an event is published at the sync point of
//! the run that wrote it and dropped by the event update at the end of the next frame, so a reader
//! must see it exactly once if it runs at least once in that window and never otherwise.
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::time::Duration;

use pragma_runtime_app::core::pragma_ecs::{EcsError, EventReader, EventWriter, Res, ResMut};
use pragma_runtime_app::core::{
    BuildCx, FixedTime, FrameInput, FrameTime, Module, Phase, RuntimeError, TimeConfig,
};
use pragma_runtime_app::{App, AppConfig};
use proptest::prelude::*;

/// An event: the frame, phase and (in `FixedUpdate`) fixed step that wrote it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ev {
    frame: u64,
    phase: usize,
    step: u64,
}

/// What the reader of phase `P` read, in order.
#[derive(Default)]
struct ReadLog<const P: usize>(Vec<Ev>);

struct Events;

fn register<const P: usize>(cx: &mut BuildCx<'_>, phase: Phase) -> Result<(), RuntimeError> {
    cx.world().insert_resource(ReadLog::<P>::default());
    cx.add_system(
        phase,
        "write",
        move |time: Res<FrameTime>,
              fixed: Res<FixedTime>,
              mut out: EventWriter<Ev>|
              -> Result<(), EcsError> {
            out.send(Ev {
                frame: time.frame.get(),
                phase: P,
                step: if phase == Phase::FixedUpdate {
                    fixed.step.get()
                } else {
                    0
                },
            })
        },
    )?;
    cx.add_system(
        phase,
        "read",
        |mut events: EventReader<Ev>, mut log: ResMut<ReadLog<P>>| {
            log.0.extend(events.read().copied());
        },
    )?;
    Ok(())
}

impl Module for Events {
    fn name(&self) -> &'static str {
        "events"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        register::<0>(cx, Phase::First)?;
        register::<1>(cx, Phase::PreUpdate)?;
        register::<2>(cx, Phase::FixedUpdate)?;
        register::<3>(cx, Phase::Update)?;
        register::<4>(cx, Phase::PostUpdate)?;
        register::<5>(cx, Phase::Extract)?;
        register::<6>(cx, Phase::Last)?;
        Ok(())
    }
}

fn read_log(app: &App, phase: usize) -> Vec<Ev> {
    let world = app.world();
    match phase {
        0 => world.resource::<ReadLog<0>>().unwrap().0.clone(),
        1 => world.resource::<ReadLog<1>>().unwrap().0.clone(),
        2 => world.resource::<ReadLog<2>>().unwrap().0.clone(),
        3 => world.resource::<ReadLog<3>>().unwrap().0.clone(),
        4 => world.resource::<ReadLog<4>>().unwrap().0.clone(),
        5 => world.resource::<ReadLog<5>>().unwrap().0.clone(),
        _ => world.resource::<ReadLog<6>>().unwrap().0.clone(),
    }
}

/// One run of a phase schedule in the timeline.
#[derive(Debug, Clone, Copy)]
struct Run {
    frame: u64,
    phase: usize,
    step: u64,
}

/// The expected reads of every phase's reader, from the timeline.
fn oracle(runs: &[Run]) -> Vec<Vec<Ev>> {
    let mut expected = vec![Vec::new(); Phase::COUNT];
    for (i, writer) in runs.iter().enumerate() {
        let event = Ev {
            frame: writer.frame,
            phase: writer.phase,
            step: writer.step,
        };
        // Readable by runs after the publishing one, up to the end of the next frame.
        for (phase, reads) in expected.iter_mut().enumerate() {
            let sees = runs[i + 1..]
                .iter()
                .take_while(|r| r.frame <= writer.frame + 1)
                .any(|r| r.phase == phase);
            if sees {
                reads.push(event);
            }
        }
    }
    expected
}

fn run_frames(deltas: &[u64], workers: usize) -> (Vec<Vec<Ev>>, Vec<Run>) {
    let config = AppConfig::default().with_workers(workers).with_time(
        TimeConfig::default()
            .with_fixed_dt(Duration::from_millis(10))
            .with_max_steps_per_frame(4),
    );
    let mut app = App::builder(config)
        .unwrap()
        .module(Events)
        .unwrap()
        .build()
        .unwrap();
    app.start().unwrap();
    let mut runs = Vec::new();
    let mut input = FrameInput::new();
    let mut now = Duration::ZERO;
    let mut step = 0;
    for (frame, delta) in deltas.iter().enumerate() {
        now += Duration::from_millis(*delta);
        input.clear();
        input.now = now;
        app.frame(&mut input).unwrap();
        let report = app.report().unwrap();
        assert!(report.faults.is_empty(), "{:?}", report.faults);
        let frame = frame as u64;
        for phase in Phase::ALL {
            if phase == Phase::FixedUpdate {
                for _ in 0..report.fixed_steps {
                    runs.push(Run {
                        frame,
                        phase: phase.index(),
                        step,
                    });
                    step += 1;
                }
            } else {
                runs.push(Run {
                    frame,
                    phase: phase.index(),
                    step: 0,
                });
            }
        }
    }
    let reads = (0..Phase::COUNT).map(|p| read_log(&app, p)).collect();
    (reads, runs)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn every_event_is_read_exactly_once_for_0_to_k_fixed_steps(
        deltas in prop::collection::vec(prop_oneof![0_u64..12, 12_u64..60], 1..40),
        workers in 1_usize..4,
    ) {
        let (reads, runs) = run_frames(&deltas, workers);
        let expected = oracle(&runs);
        for phase in 0..Phase::COUNT {
            let mut got = reads[phase].clone();
            got.sort_unstable();
            let mut unique = got.clone();
            unique.dedup();
            prop_assert_eq!(&got, &unique, "phase {} read an event twice", phase);
            let mut want = expected[phase].clone();
            want.sort_unstable();
            prop_assert_eq!(got, want, "phase {}", phase);
        }
    }
}

#[test]
fn events_of_early_fixed_steps_reach_update() {
    // Four fixed steps in one frame: all four events reach Update in that frame, and nothing is
    // dropped before every reader of the frame and the next one ran.
    let (reads, _) = run_frames(&[40, 0, 0], 1);
    let fixed_seen_by_update: Vec<u64> = reads[Phase::Update.index()]
        .iter()
        .filter(|e| e.phase == Phase::FixedUpdate.index())
        .map(|e| e.step)
        .collect();
    assert_eq!(fixed_seen_by_update, [0, 1, 2, 3]);
    // The fixed reader read its own earlier steps, but no event of the frames without steps.
    assert!(
        reads[Phase::FixedUpdate.index()]
            .iter()
            .all(|e| e.frame == 0)
    );
}
