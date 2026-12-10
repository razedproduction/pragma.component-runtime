//! The CLI of the pragma.component-runtime vertical slice.
//!
//! ```text
//! runtime_sim [--entities N] [--frames N] [--workers N] [--seed N]
//!             [--verify W1,W2,...] [--suite] [--bless] [--golden FILE]
//! ```
//!
//! Without `--verify` or `--suite`: one run, with its time per frame.
//!
//! `--verify W1,W2,...` (and `--suite`, on 1, 2 and N workers) runs every scenario of the
//! determinism suite ([`runtime_sim::suite`]) for `--frames` frames (default 300) on each worker
//! count: a scenario fails if the worker counts disagree on any frame's world hash or if its
//! history differs from (or is missing in) the golden file (`examples/runtime_sim/golden.txt`
//! unless `--golden` says otherwise). `--bless` writes this run's histories into the golden file
//! instead of comparing. Exit code 1 on any failure.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use runtime_sim::{
    GoldenCheck, GoldenEntry, SimConfig, SimError, Verdict, bless, check_golden, compare,
    default_workers, format_golden, parse_golden, run, suite,
};

/// The golden file next to this crate's manifest.
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/golden.txt");

const USAGE: &str = "usage: runtime_sim [--entities N] [--frames N] [--workers N] [--seed N] \
                     [--verify W1,W2,...] [--suite] [--bless] [--golden FILE]";

struct Args {
    config: SimConfig,
    frames_given: bool,
    verify: Vec<usize>,
    suite: bool,
    bless: bool,
    golden: PathBuf,
}

fn number<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Result<T, String> {
    let value = value.ok_or_else(|| format!("{flag}: missing value"))?;
    value
        .parse()
        .map_err(|_| format!("{flag}: `{value}` is not a number"))
}

fn parse() -> Result<Args, String> {
    let mut args = Args {
        config: SimConfig::default(),
        frames_given: false,
        verify: Vec::new(),
        suite: false,
        bless: false,
        golden: PathBuf::from(GOLDEN),
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--entities" => args.config.entities = number(&flag, it.next())?,
            "--frames" => {
                args.config.frames = number(&flag, it.next())?;
                args.frames_given = true;
            }
            "--workers" => args.config.workers = number(&flag, it.next())?,
            "--seed" => args.config.seed = number(&flag, it.next())?,
            "--verify" => {
                let list = it.next().ok_or("--verify: missing value")?;
                args.verify = list
                    .split(',')
                    .map(|w| number(&flag, Some(w.to_owned())))
                    .collect::<Result<_, _>>()?;
            }
            "--suite" => args.suite = true,
            "--bless" => args.bless = true,
            "--golden" => {
                args.golden = PathBuf::from(it.next().ok_or("--golden: missing value")?);
            }
            "--help" | "-h" => return Err(USAGE.to_owned()),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(args)
}

/// 1, 2 and N workers without duplicates.
fn suite_workers() -> Vec<usize> {
    let n = default_workers();
    let mut workers = vec![1, 2.min(n), n];
    workers.dedup();
    workers
}

/// Runs the suite; `Ok(false)` if a scenario failed.
fn verify(args: &Args) -> Result<bool, SimError> {
    let frames = if args.frames_given {
        args.config.frames
    } else {
        300
    };
    let workers = if args.verify.is_empty() {
        suite_workers()
    } else {
        args.verify.clone()
    };
    let text = std::fs::read_to_string(&args.golden).unwrap_or_default();
    let golden = parse_golden(&text)?;
    let mut ok = true;
    let mut blessed = Vec::new();
    for scenario in suite(frames, usize::MAX) {
        let (verdict, reports) = compare(&scenario.config, &workers)?;
        let Some(first) = reports.first() else {
            continue;
        };
        let history = first.history();
        let times: Vec<String> = reports
            .iter()
            .map(|r| {
                format!(
                    "{:.3} ms/frame",
                    r.elapsed.as_secs_f64() * 1e3 / frames.max(1) as f64
                )
            })
            .collect();
        println!(
            "[{}] {} bodies, {frames} frames, {} fixed steps, {:?} dropped, {} respawns, \
             history {history:016x}, {} on {workers:?} workers",
            scenario.name,
            scenario.config.entities,
            first.fixed_steps,
            first.dropped,
            first.respawns,
            times.join(" / "),
        );
        if let Verdict::Differs { workers, frame } = verdict {
            eprintln!(
                "MISMATCH: [{}] {workers} workers differ from the first run at frame {frame}",
                scenario.name
            );
            ok = false;
        }
        if args.bless {
            blessed.push(GoldenEntry {
                name: scenario.name.to_owned(),
                entities: scenario.config.entities,
                frames,
                history,
            });
            continue;
        }
        match check_golden(
            &golden,
            scenario.name,
            scenario.config.entities,
            frames,
            history,
        ) {
            GoldenCheck::Matches => {}
            GoldenCheck::Missing => {
                eprintln!(
                    "MISSING: [{}] has no golden history for {} bodies and {frames} frames in {} \
                     (run with --bless)",
                    scenario.name,
                    scenario.config.entities,
                    args.golden.display()
                );
                ok = false;
            }
            GoldenCheck::Differs { expected } => {
                eprintln!(
                    "GOLDEN: [{}] history {history:016x}, the golden file expects {expected:016x}",
                    scenario.name
                );
                ok = false;
            }
        }
    }
    if args.bless && ok {
        let text = format_golden(&bless(&golden, &blessed));
        if let Err(error) = std::fs::write(&args.golden, text) {
            eprintln!("error: writing {}: {error}", args.golden.display());
            return Ok(false);
        }
        println!("blessed {}", args.golden.display());
    }
    println!(
        "suite: {frames} frames, workers {workers:?}: {}",
        if ok { "ok" } else { "FAILED" }
    );
    Ok(ok)
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if args.suite || !args.verify.is_empty() || args.bless {
        return match verify(&args) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::from(1),
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::from(1)
            }
        };
    }
    match run(&args.config) {
        Ok(report) => {
            println!(
                "{} bodies, {} frames on {} workers: {:?}, {:.3} ms/frame, {} fixed steps, \
                 {} respawns, history {:016x}",
                args.config.entities,
                args.config.frames,
                args.config.workers,
                report.elapsed,
                report.elapsed.as_secs_f64() * 1e3 / args.config.frames.max(1) as f64,
                report.fixed_steps,
                report.respawns,
                report.history(),
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(1)
        }
    }
}
