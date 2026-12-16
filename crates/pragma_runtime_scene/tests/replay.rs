//! Recordings: text round trip with every control event and extras, ring and errors.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use pragma_runtime_scene::app::core::{ControlEvent, FrameInput};
use pragma_runtime_scene::reflect::Value;
use pragma_runtime_scene::{Recorder, Recording};
use proptest::prelude::*;

fn control() -> impl Strategy<Value = ControlEvent> {
    prop_oneof![
        Just(ControlEvent::Exit),
        Just(ControlEvent::Suspend),
        Just(ControlEvent::Resume),
        any::<bool>().prop_map(ControlEvent::SetPaused),
        any::<u32>().prop_map(ControlEvent::Step),
        (-1e6..1e6_f64).prop_map(ControlEvent::SetTimeScale),
    ]
}

proptest! {
    #[test]
    fn recordings_round_trip(
        frames in prop::collection::vec((0..u64::MAX / 2, prop::collection::vec(control(), 0..4), "[a-z]{0,6}"), 0..20),
        capacity in 1..30_usize,
    ) {
        let mut recorder = Recorder::new(capacity);
        for (nanos, events, extra) in &frames {
            let mut input = FrameInput::at(Duration::from_nanos(*nanos));
            input.control.extend(events.iter().copied());
            recorder.record(&input, vec![(extra.clone(), Value::from(extra.as_str()))]).unwrap();
        }
        let recording = recorder.recording();
        prop_assert_eq!(recording.frames.len(), frames.len().min(capacity));
        let back = Recording::from_text(&recording.to_text()).unwrap();
        prop_assert_eq!(back, recording);
    }
}

#[test]
fn replayer_refills_the_input() {
    let mut recorder = Recorder::new(8);
    let mut input = FrameInput::at(Duration::from_millis(5));
    input.control.push(ControlEvent::Step(3));
    recorder
        .record(&input, vec![("scene".into(), Value::from("src"))])
        .unwrap();
    let recording = recorder.recording();
    let mut replayer = recording.replayer();
    let mut fresh = FrameInput::new();
    let record = replayer.next_into(&mut fresh).unwrap();
    assert_eq!(fresh.now, Duration::from_millis(5));
    assert_eq!(fresh.control, [ControlEvent::Step(3)]);
    assert_eq!(record.extras[0].0, "scene");
    assert!(replayer.next_into(&mut fresh).is_none());
}
