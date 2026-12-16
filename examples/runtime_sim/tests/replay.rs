//! Record a `runtime_sim` session and replay it: every hash comes back (DECISIONS #28).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use std::time::Duration;

use pragma_runtime::app::core::ControlEvent;
use pragma_runtime::scene::{Recorder, Recording};
use runtime_sim::{SimConfig, SimError, frame_delta, run, run_with};

fn config(workers: usize) -> SimConfig {
    SimConfig {
        entities: 500,
        frames: 120,
        workers,
        ..SimConfig::default()
    }
}

/// The scripted part: the control events a player would cause.
fn script(frame: u64) -> Option<ControlEvent> {
    match frame {
        30 => Some(ControlEvent::SetTimeScale(0.5)),
        60 => Some(ControlEvent::SetTimeScale(2.0)),
        90 => Some(ControlEvent::SetTimeScale(1.0)),
        _ => None,
    }
}

fn record(workers: usize, recorder: &mut Recorder) -> runtime_sim::SimReport {
    let cfg = config(workers);
    let mut now = Duration::ZERO;
    run_with(&cfg, |frame, input| {
        now += frame_delta(cfg.seed, frame);
        input.now = now;
        input.control.extend(script(frame));
        recorder
            .record(input, Vec::new())
            .map_err(|e| SimError::Invalid(e.to_string()))
    })
    .unwrap()
}

#[test]
fn a_recorded_session_replays_to_the_same_hashes() {
    let mut recorder = Recorder::new(1000);
    let recorded = record(2, &mut recorder);
    // The script changed the run: it differs from an unscripted one.
    assert_ne!(recorded.hashes, run(&config(2)).unwrap().hashes);

    // Through the text file and back, on other worker counts.
    let text = recorder.recording().to_text();
    let recording = Recording::from_text(&text).unwrap();
    assert_eq!(recording, recorder.recording());
    for workers in [1, 4] {
        let mut replayer = recording.replayer();
        let replayed = run_with(&config(workers), |_, input| {
            replayer
                .next_into(input)
                .map(|_| ())
                .ok_or_else(|| SimError::Invalid("recording ended".into()))
        })
        .unwrap();
        assert_eq!(replayed.hashes, recorded.hashes, "{workers} workers");
        assert_eq!(replayed.presented, recorded.presented);
        assert_eq!(replayer.remaining(), 0);
    }
}

#[test]
fn the_ring_keeps_the_last_frames_and_the_file_all_of_them() {
    let dir = std::env::temp_dir().join(format!("pragma-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.preplay");
    let mut recorder = Recorder::with_file(10, &path).unwrap();
    let recorded = record(1, &mut recorder);
    assert_eq!(recorder.recorded(), 120);
    let ring = recorder.recording();
    assert_eq!((ring.first_frame, ring.frames.len()), (110, 10));
    // The file has every frame.
    let from_file = Recording::from_text(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!((from_file.first_frame, from_file.frames.len()), (0, 120));
    let mut replayer = from_file.replayer();
    let replayed = run_with(&config(1), |_, input| {
        replayer
            .next_into(input)
            .map(|_| ())
            .ok_or_else(|| SimError::Invalid("ended".into()))
    })
    .unwrap();
    assert_eq!(replayed.history(), recorded.history());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bad_recordings_are_errors() {
    assert!(Recording::from_text("nope").is_err());
    assert!(Recording::from_text("pragma-replay 1\nframe 0 (now: 1)\n").is_err());
    assert!(Recording::from_text("pragma-replay 2\n").is_err());
}
