//! The determinism suite in a debug build (DECISIONS #28, #43): every scenario gives the same hash
//! after every frame on 1, 2 and 3 workers and matches the golden file's 30-frame histories. The
//! full suite (300 frames) in release is `runtime_sim --verify 1,2,4` in CI.
// Test code: a panic is a test failure.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use runtime_sim::{
    GoldenCheck, SimConfig, SimError, Verdict, check_golden, compare, parse_golden, run, suite,
};

const GOLDEN: &str = include_str!("../golden.txt");

#[test]
fn every_scenario_is_deterministic_and_matches_the_golden_file() {
    let golden = parse_golden(GOLDEN).unwrap();
    let mut histories = Vec::new();
    for scenario in suite(30, usize::MAX) {
        let (verdict, reports) = compare(&scenario.config, &[1, 2, 3]).unwrap();
        assert_eq!(verdict, Verdict::Same, "{}", scenario.name);
        let history = reports[0].history();
        assert_eq!(
            check_golden(
                &golden,
                scenario.name,
                scenario.config.entities,
                30,
                history
            ),
            GoldenCheck::Matches,
            "{}: history {history:016x}",
            scenario.name
        );
        assert_eq!(reports[0].faults, 0);
        histories.push(history);
    }
    histories.sort_unstable();
    histories.dedup();
    assert_eq!(histories.len(), 6, "the scenarios really differ");
}

#[test]
fn the_simulation_exercises_the_fixed_step_events_and_exclusive_steps() {
    let report = run(&SimConfig {
        entities: 2_000,
        frames: 200,
        workers: 2,
        ..SimConfig::default()
    })
    .unwrap();
    assert!(
        report.hashes.windows(2).all(|w| w[0] != w[1]),
        "every frame changes the world"
    );
    assert!(
        report.respawns > 0,
        "wall hits from fixed steps reached the exclusive step"
    );
    assert!(
        report.dropped > std::time::Duration::ZERO,
        "hitches over max_delta dropped time"
    );
    let other = run(&SimConfig {
        entities: 2_000,
        frames: 200,
        workers: 2,
        seed: 9,
        ..SimConfig::default()
    })
    .unwrap();
    assert_ne!(other.history(), report.history());
}

#[test]
fn invalid_configurations_are_errors() {
    assert!(matches!(
        run(&SimConfig {
            workers: 0,
            ..SimConfig::default()
        }),
        Err(SimError::Invalid(_))
    ));
    assert!(parse_golden("default 1 x 00").is_err());
}
