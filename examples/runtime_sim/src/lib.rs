//! The vertical slice of pragma.component-runtime (roadmap M1): a small game of five modules run
//! through the whole frame loop on a manual clock, with a hash of the world after every frame.
//!
//! | Module | Criticality | Phases | What it does |
//! |---|---|---|---|
//! | `sim.world` | essential | `start` | spawns the bodies (position, velocity, health) in a grid |
//! | `sim.ai` | optional, after `sim.combat` if present | `PreUpdate` | steers every body around the center, in parallel |
//! | `sim.physics` | needs `sim.world` | `FixedUpdate` | integrates in parallel, bounces off the walls and sends a `WallHit` event per bounce |
//! | `sim.combat` | needs `sim.physics` | `Update` | regenerates health in parallel; an exclusive step reads the `WallHit`s and damages, despawns and respawns bodies by `Entity` |
//! | `sim.stats` | needs `sim.world` | `Extract`, render stage, `Last` | a census into a render buffer, a render task that consumes it, the world hash |
//!
//! Frames have irregular deltas from the seed (jitter, short frames with no fixed step, hitches
//! over `max_delta`), so a frame runs 0..4 fixed steps and the overrun policy acts. Events
//! written in fixed steps are read by an exclusive step in `Update` (DECISIONS #34).
//!
//! The determinism contract (DECISIONS #28): the same scenario gives the same hash after every
//! frame on any number of workers, on Windows and Linux; [`compare`] checks it and the golden file
//! pins the history of every scenario of [`suite`].
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pragma_runtime::pragma_core::prelude::Grain;
use pragma_runtime::pragma_ecs::{EventCursor, Events};
use pragma_runtime::prelude::*;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a over the bytes of `word`.
fn fnv(hash: u64, word: u64) -> u64 {
    word.to_le_bytes()
        .iter()
        .fold(hash, |h, b| (h ^ u64::from(*b)).wrapping_mul(FNV_PRIME))
}

/// SplitMix64: a deterministic stream of numbers from a seed.
fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A number in `[-1, 1)` from a seed, exactly representable (24 bits).
fn unit(seed: u64) -> f32 {
    let bits = (mix(seed) >> 40) as u32; // 24 bits
    (bits as f32 / 8_388_608.0) - 1.0
}

/// The arena's half size.
const HALF: f32 = 100.0;

/// A body's position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
}

/// A body's velocity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Velocity {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
}

/// A body's health.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Health(pub f32);

/// A body hit a wall (sent in fixed steps, read in `Update`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WallHit(pub Entity);

/// Bodies despawned and respawned so far.
#[derive(Debug, Default)]
pub struct Respawns(pub u64);

/// The world hash after the last frame.
#[derive(Debug, Default)]
pub struct WorldHash(pub u64);

/// The render buffer of the census.
#[derive(Debug, Default)]
pub struct Census {
    /// Living bodies.
    pub alive: u64,
    /// Their total health, as bits of an `f32` sum in iteration order.
    pub health_bits: u32,
}

fn velocity(seed: u64) -> Velocity {
    Velocity {
        x: unit(seed) * 40.0,
        y: unit(seed ^ 0x5555) * 40.0,
    }
}

/// `sim.world`: spawns the bodies.
struct WorldModule {
    entities: usize,
    seed: u64,
}

impl Module for WorldModule {
    fn name(&self) -> &'static str {
        "sim.world"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.world().insert_resource(Respawns::default());
        Ok(())
    }
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        let side = (1..).find(|s: &usize| s.saturating_mul(*s) >= self.entities);
        let side = side.unwrap_or(1).max(1);
        let spacing = 2.0 * HALF / side as f32;
        for i in 0..self.entities {
            let (row, column) = (i.checked_div(side), i.checked_rem(side));
            let (row, column) = (row.unwrap_or(0), column.unwrap_or(0));
            let seed = self.seed ^ (i as u64);
            cx.world().spawn_bundle((
                Position {
                    x: -HALF + spacing * (column as f32 + 0.5),
                    y: -HALF + spacing * (row as f32 + 0.5),
                },
                velocity(seed),
                Health(50.0 + 50.0 * unit(seed ^ 0xaaaa).abs()),
            ))?;
        }
        Ok(())
    }
}

/// `sim.ai`: steering around the center, with a swirl that turns every 120 frames.
struct AiModule;

impl Module for AiModule {
    fn name(&self) -> &'static str {
        "sim.ai"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::optional("sim.combat")];
        DEPENDENCIES
    }
    fn criticality(&self) -> Criticality {
        Criticality::Optional
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::PreUpdate,
            "steer",
            |mut bodies: View<(&Position, &mut Velocity)>,
             time: Res<FrameTime>|
             -> Result<(), EcsError> {
                let dt = time.delta_secs();
                let turn = if (time.frame.get() / 120).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                bodies.par_for_each_mut(Grain::Auto, |(position, mut velocity)| {
                    velocity.x += (-position.y * 0.3 * turn - position.x * 0.05) * dt;
                    velocity.y += (position.x * 0.3 * turn - position.y * 0.05) * dt;
                    let speed2 = velocity.x * velocity.x + velocity.y * velocity.y;
                    if speed2 > 3600.0 {
                        velocity.x *= 0.75;
                        velocity.y *= 0.75;
                    }
                })
            },
        )?;
        Ok(())
    }
}

/// `sim.physics`: the fixed step.
struct PhysicsModule;

impl Module for PhysicsModule {
    fn name(&self) -> &'static str {
        "sim.physics"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required("sim.world")];
        DEPENDENCIES
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::FixedUpdate,
            "integrate",
            |mut bodies: View<(&mut Position, &Velocity)>,
             fixed: Res<FixedTime>|
             -> Result<(), EcsError> {
                let dt = fixed.dt_secs();
                bodies.par_for_each_mut(Grain::Auto, |(mut position, velocity)| {
                    position.x += velocity.x * dt;
                    position.y += velocity.y * dt;
                })
            },
        )?;
        cx.add_system_with(
            Phase::FixedUpdate,
            "bounce",
            |mut bodies: View<(Entity, &mut Position, &mut Velocity)>,
             mut hits: EventWriter<WallHit>|
             -> Result<(), EcsError> {
                for (entity, mut position, mut velocity) in bodies.iter_mut()? {
                    let mut hit = false;
                    if position.x.abs() > HALF {
                        position.x = position.x.signum() * 2.0 * HALF - position.x;
                        velocity.x = -velocity.x;
                        hit = true;
                    }
                    if position.y.abs() > HALF {
                        position.y = position.y.signum() * 2.0 * HALF - position.y;
                        velocity.y = -velocity.y;
                        hit = true;
                    }
                    if hit {
                        hits.send(WallHit(entity))?;
                    }
                }
                Ok(())
            },
            |order| order.after("integrate"),
        )?;
        Ok(())
    }
}

/// `sim.combat`: regeneration, and wall damage by `Entity` in an exclusive step.
struct CombatModule {
    seed: u64,
}

impl Module for CombatModule {
    fn name(&self) -> &'static str {
        "sim.combat"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required("sim.physics")];
        DEPENDENCIES
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::Update,
            "regenerate",
            |mut bodies: View<&mut Health>, time: Res<FrameTime>| -> Result<(), EcsError> {
                let amount = 2.0 * time.delta_secs();
                bodies.par_for_each_mut(Grain::Auto, |mut health| {
                    health.0 = (health.0 + amount).min(100.0);
                })
            },
        )?;
        let seed = self.seed;
        let mut cursor = EventCursor::<WallHit>::default();
        let mut hit: Vec<Entity> = Vec::new();
        cx.add_exclusive_step(
            Phase::Update,
            "wear",
            move |world: &mut World, _: &ThreadPool| {
                hit.clear();
                if let Some(events) = world.resource::<Events<WallHit>>() {
                    hit.extend(cursor.read(&events).map(|h| h.0));
                }
                let frame = world.resource::<FrameTime>().map_or(0, |t| t.frame.get());
                let mut respawned = 0_u64;
                for (n, &entity) in hit.iter().enumerate() {
                    let Some(health) = world.get_mut::<Health>(entity) else {
                        continue; // despawned by an earlier hit this frame
                    };
                    health.0 -= 30.0;
                    if health.0 > 0.0 {
                        continue;
                    }
                    world.despawn(entity)?;
                    let seed = mix(seed ^ frame.rotate_left(20) ^ (n as u64));
                    world.spawn_bundle((
                        Position { x: 0.0, y: 0.0 },
                        velocity(seed),
                        Health(100.0),
                    ))?;
                    respawned = respawned.saturating_add(1);
                }
                if let Some(respawns) = world.resource_mut::<Respawns>() {
                    respawns.0 = respawns.0.saturating_add(respawned);
                }
                Ok(())
            },
        )?;
        Ok(())
    }
}

/// `sim.stats`: a census through the render stage and the world hash.
struct StatsModule {
    presented: Arc<AtomicU64>,
}

impl Module for StatsModule {
    fn name(&self) -> &'static str {
        "sim.stats"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required("sim.world")];
        DEPENDENCIES
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.world().insert_resource(WorldHash::default());
        cx.add_render_buffer::<Census>()?;
        cx.add_system(
            Phase::Extract,
            "census",
            |mut bodies: View<&Health>, mut census: ResMut<Census>| -> Result<(), EcsError> {
                let mut alive = 0_u64;
                let mut health = 0.0_f32;
                for h in bodies.iter()? {
                    alive = alive.saturating_add(1);
                    health += h.0;
                }
                census.alive = alive;
                census.health_bits = health.to_bits();
                Ok(())
            },
        )?;
        let presented = Arc::clone(&self.presented);
        cx.add_render_task("present", move |_: &ThreadPool, input: &mut RenderInput| {
            let Some(census) = input.get::<Census>() else {
                return Ok(RenderOutcome::Skipped);
            };
            let folded = fnv(
                presented.load(Ordering::Relaxed),
                census.alive ^ u64::from(census.health_bits) << 32,
            );
            presented.store(folded, Ordering::Relaxed);
            Ok(RenderOutcome::Presented)
        })?;
        cx.add_system(
            Phase::Last,
            "hash",
            |mut bodies: View<(Entity, &Position, &Velocity, &Health)>,
             time: Res<FrameTime>,
             fixed: Res<FixedTime>,
             respawns: Res<Respawns>,
             mut hash: ResMut<WorldHash>|
             -> Result<(), EcsError> {
                let mut h = fnv(FNV_OFFSET, time.frame.get());
                h = fnv(h, fixed.step.get());
                for (entity, position, velocity, health) in bodies.iter()? {
                    h = fnv(h, entity.to_bits());
                    h = fnv(
                        h,
                        u64::from(position.x.to_bits()) << 32 | u64::from(position.y.to_bits()),
                    );
                    h = fnv(
                        h,
                        u64::from(velocity.x.to_bits()) << 32 | u64::from(velocity.y.to_bits()),
                    );
                    h = fnv(h, u64::from(health.0.to_bits()));
                }
                hash.0 = fnv(h, respawns.0);
                Ok(())
            },
        )?;
        Ok(())
    }
}

/// A run's configuration.
///
/// ```
/// let config = runtime_sim::SimConfig::default();
/// assert_eq!(config.entities, 100_000);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimConfig {
    /// Bodies.
    pub entities: usize,
    /// Frames.
    pub frames: u64,
    /// Pool workers.
    pub workers: usize,
    /// The seed of the bodies and of the frame deltas.
    pub seed: u64,
    /// The fixed step's overrun policy.
    pub overrun: OverrunPolicy,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            entities: 100_000,
            frames: 300,
            workers: default_workers(),
            seed: 1,
            overrun: OverrunPolicy::DropTime,
        }
    }
}

/// The number of workers that does not oversubscribe the machine (cores − 1, at least 1).
///
/// ```
/// assert!(runtime_sim::default_workers() >= 1);
/// ```
#[must_use]
pub fn default_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get().saturating_sub(1))
        .max(1)
}

/// The real delta of frame `frame`: 60 Hz with ±4 ms of jitter, a 1 ms frame (no fixed step)
/// every 53 frames and a 300 ms hitch (over `max_delta`) every 97 frames.
///
/// ```
/// use std::time::Duration;
/// assert_eq!(runtime_sim::frame_delta(1, 96), Duration::from_millis(300));
/// ```
#[must_use]
pub fn frame_delta(seed: u64, frame: u64) -> Duration {
    if frame % 97 == 96 {
        return Duration::from_millis(300);
    }
    if frame % 53 == 52 {
        return Duration::from_millis(1);
    }
    let jitter = mix(seed ^ frame.wrapping_mul(0x1234_5678_9abc)) % 8_000_000;
    Duration::from_nanos(
        16_666_667_u64
            .saturating_add(jitter)
            .saturating_sub(4_000_000),
    )
}

/// What a run did.
///
/// ```
/// let config = runtime_sim::SimConfig { entities: 10, frames: 5, workers: 1, ..Default::default() };
/// let report = runtime_sim::run(&config)?;
/// assert_eq!(report.hashes.len(), 5);
/// # Ok::<(), runtime_sim::SimError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimReport {
    /// The world hash after every frame.
    pub hashes: Vec<u64>,
    /// The fold of everything the render task consumed.
    pub presented: u64,
    /// The wall time of the frames.
    pub elapsed: Duration,
    /// Fixed steps run.
    pub fixed_steps: u64,
    /// Virtual time the overrun policy dropped.
    pub dropped: Duration,
    /// Bodies respawned.
    pub respawns: u64,
    /// Faults the frames contained (the simulation has none).
    pub faults: u64,
}

impl SimReport {
    /// The hash of the whole history: every frame's hash and the render stage's fold.
    ///
    /// ```
    /// let config = runtime_sim::SimConfig { entities: 1, frames: 2, workers: 1, ..Default::default() };
    /// let report = runtime_sim::run(&config)?;
    /// assert_ne!(report.history(), 0);
    /// # Ok::<(), runtime_sim::SimError>(())
    /// ```
    #[must_use]
    pub fn history(&self) -> u64 {
        let h = self
            .hashes
            .iter()
            .fold(FNV_OFFSET, |h, &frame| fnv(h, frame));
        fnv(h, self.presented)
    }
}

/// An error of the simulation.
///
/// ```
/// let config = runtime_sim::SimConfig { workers: 0, ..Default::default() };
/// assert!(runtime_sim::run(&config).is_err());
/// ```
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SimError {
    /// The runtime failed (the app did not build or start).
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    /// A frame contained faults; the simulation must have none.
    #[error("frame {frame}: {count} faults, the first: {first}")]
    Faults {
        /// The frame.
        frame: u64,
        /// How many.
        count: usize,
        /// The first one.
        first: String,
    },
    /// An invalid configuration or golden file.
    #[error("{0}")]
    Invalid(String),
}

/// The app of a configuration and its render fold.
fn app(config: &SimConfig) -> Result<(App, Arc<AtomicU64>), SimError> {
    if config.workers == 0 {
        return Err(SimError::Invalid("workers must be at least 1".to_owned()));
    }
    let presented = Arc::new(AtomicU64::new(FNV_OFFSET));
    let time = TimeConfig::default().with_overrun(config.overrun);
    let app = App::builder(
        AppConfig::default()
            .with_workers(config.workers)
            .with_time(time),
    )?
    // Registered in an order the graph has to fix.
    .module(StatsModule {
        presented: Arc::clone(&presented),
    })?
    .module(AiModule)?
    .module(CombatModule { seed: config.seed })?
    .module(PhysicsModule)?
    .module(WorldModule {
        entities: config.entities,
        seed: config.seed,
    })?
    .build()?;
    Ok((app, presented))
}

/// Runs a configuration: `frames` frames on a manual clock with [`frame_delta`].
///
/// # Errors
///
/// [`SimError::Runtime`] if the app does not build or start, [`SimError::Faults`] if a frame
/// contained a fault, [`SimError::Invalid`] for zero workers.
pub fn run(config: &SimConfig) -> Result<SimReport, SimError> {
    let mut now = Duration::ZERO;
    run_with(config, |frame, input| {
        now = now.saturating_add(frame_delta(config.seed, frame));
        input.now = now;
        Ok(())
    })
}

/// Runs a configuration with the frames' inputs given by `source`: it is called before every
/// frame with the frame number and a cleared [`FrameInput`] to fill (the time, and whatever a
/// recording or a scripted session supplies). [`run`] is this with the manual clock of
/// [`frame_delta`]; a recorder wraps the source to record what it supplies, a replay's source
/// reads it back.
///
/// # Errors
///
/// As [`run`], and whatever `source` returns.
pub fn run_with(
    config: &SimConfig,
    mut source: impl FnMut(u64, &mut FrameInput) -> Result<(), SimError>,
) -> Result<SimReport, SimError> {
    let (mut app, presented) = app(config)?;
    app.start()?;
    let mut hashes = Vec::with_capacity(usize::try_from(config.frames).unwrap_or(0));
    let mut input = FrameInput::new();
    let started = Instant::now();
    for frame in 0..config.frames {
        input.clear();
        source(frame, &mut input)?;
        app.frame(&mut input)?;
        if let Some(report) = app.report()
            && let Some(first) = report.faults.first()
        {
            return Err(SimError::Faults {
                frame,
                count: report.faults.len(),
                first: first.error.to_string(),
            });
        }
        hashes.push(app.world().resource::<WorldHash>().map_or(0, |h| h.0));
    }
    let elapsed = started.elapsed();
    let respawns = app.world().resource::<Respawns>().map_or(0, |r| r.0);
    let (fixed_steps, dropped, faults) = app.report().map_or((0, Duration::ZERO, 0), |r| {
        (r.totals.fixed_steps, r.totals.dropped, r.totals.faults)
    });
    app.stop()?;
    Ok(SimReport {
        hashes,
        presented: presented.load(Ordering::Relaxed),
        elapsed,
        fixed_steps,
        dropped,
        respawns,
        faults,
    })
}

/// Whether runs on several worker counts agree.
///
/// ```
/// assert_eq!(runtime_sim::Verdict::Same, runtime_sim::Verdict::Same);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Every frame's hash and the render fold are equal.
    Same,
    /// The run on `workers` first differs at `frame` (`frames` for the render fold).
    Differs {
        /// The worker count.
        workers: usize,
        /// The first frame that differs.
        frame: u64,
    },
}

/// Runs `config` on each worker count of `workers` and compares them with the first.
///
/// ```
/// use runtime_sim::{SimConfig, Verdict, compare};
///
/// let config = SimConfig { entities: 200, frames: 30, ..Default::default() };
/// let (verdict, reports) = compare(&config, &[1, 3])?;
/// assert_eq!(verdict, Verdict::Same);
/// assert_eq!(reports.len(), 2);
/// # Ok::<(), runtime_sim::SimError>(())
/// ```
///
/// # Errors
///
/// The errors of [`run`].
pub fn compare(
    config: &SimConfig,
    workers: &[usize],
) -> Result<(Verdict, Vec<SimReport>), SimError> {
    let mut reports = Vec::with_capacity(workers.len());
    let mut verdict = Verdict::Same;
    for &count in workers {
        let report = run(&SimConfig {
            workers: count,
            ..*config
        })?;
        if let (Verdict::Same, Some(first)) = (verdict, reports.first()) {
            let first: &SimReport = first;
            let differs = first
                .hashes
                .iter()
                .zip(&report.hashes)
                .position(|(a, b)| a != b);
            if let Some(frame) = differs {
                verdict = Verdict::Differs {
                    workers: count,
                    frame: frame as u64,
                };
            } else if first.presented != report.presented {
                verdict = Verdict::Differs {
                    workers: count,
                    frame: config.frames,
                };
            }
        }
        reports.push(report);
    }
    Ok((verdict, reports))
}

/// A scenario of the determinism suite.
///
/// ```
/// let suite = runtime_sim::suite(10, 1000);
/// assert!(suite.iter().all(|s| s.config.entities <= 1000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scenario {
    /// The name, its key in the golden file.
    pub name: &'static str,
    /// The configuration; `workers` is replaced by each worker count.
    pub config: SimConfig,
}

/// The determinism suite: `frames` frames of each scenario, with at most `max_entities` bodies.
/// Scenarios differ in seed, size (100 000, an odd count, one body, an empty world) and overrun
/// policy.
///
/// ```
/// let names: Vec<_> = runtime_sim::suite(1, usize::MAX).iter().map(|s| s.name).collect();
/// assert_eq!(names, ["default", "odd-count", "single", "empty", "slow-down", "strict"]);
/// ```
#[must_use]
pub fn suite(frames: u64, max_entities: usize) -> Vec<Scenario> {
    let base = SimConfig {
        frames,
        ..SimConfig::default()
    };
    let scenario = |name, entities: usize, seed, overrun| Scenario {
        name,
        config: SimConfig {
            entities: entities.min(max_entities),
            seed,
            overrun,
            ..base
        },
    };
    vec![
        scenario("default", 100_000, 1, OverrunPolicy::DropTime),
        scenario("odd-count", 33_333, 7, OverrunPolicy::DropTime),
        scenario("single", 1, 3, OverrunPolicy::DropTime),
        scenario("empty", 0, 4, OverrunPolicy::DropTime),
        scenario("slow-down", 20_000, 5, OverrunPolicy::SlowDown),
        scenario("strict", 20_000, 6, OverrunPolicy::Strict),
    ]
}

/// A line of the golden file: a scenario's size and history hash.
///
/// ```
/// let entries = runtime_sim::parse_golden("default 100 30 00000000000000ff\n")?;
/// assert_eq!(entries[0].history, 255);
/// # Ok::<(), runtime_sim::SimError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoldenEntry {
    /// The scenario.
    pub name: String,
    /// Its bodies.
    pub entities: usize,
    /// Its frames.
    pub frames: u64,
    /// The history hash ([`SimReport::history`]).
    pub history: u64,
}

/// Parses a golden file: `name entities frames history` per line, `#` comments.
///
/// # Errors
///
/// [`SimError::Invalid`] naming the first malformed line.
pub fn parse_golden(text: &str) -> Result<Vec<GoldenEntry>, SimError> {
    let mut entries = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || {
            SimError::Invalid(format!(
                "golden file line {}: `{line}`",
                number.saturating_add(1)
            ))
        };
        let mut fields = line.split_whitespace();
        let mut next = || fields.next().ok_or_else(bad);
        let name = next()?.to_owned();
        let entities = next()?.parse().map_err(|_| bad())?;
        let frames = next()?.parse().map_err(|_| bad())?;
        let history = u64::from_str_radix(next()?, 16).map_err(|_| bad())?;
        entries.push(GoldenEntry {
            name,
            entities,
            frames,
            history,
        });
    }
    Ok(entries)
}

/// Formats golden entries with the file's header.
///
/// ```
/// use runtime_sim::{GoldenEntry, format_golden, parse_golden};
///
/// let entry = GoldenEntry { name: "x".into(), entities: 1, frames: 2, history: 3 };
/// assert_eq!(parse_golden(&format_golden(&[entry.clone()]))?, [entry]);
/// # Ok::<(), runtime_sim::SimError>(())
/// ```
#[must_use]
pub fn format_golden(entries: &[GoldenEntry]) -> String {
    let mut text = String::from(
        "# Golden history hashes of the runtime_sim determinism suite (DECISIONS #28, #43).\n\
         # Regenerate with `cargo run --release -p runtime_sim -- --suite --frames N --bless`;\n\
         # a change here means the simulation's behaviour changed: review it.\n\
         # name entities frames history\n",
    );
    for e in entries {
        text.push_str(&format!(
            "{} {} {} {:016x}\n",
            e.name, e.entities, e.frames, e.history
        ));
    }
    text
}

/// What the golden file says about a scenario's run.
///
/// ```
/// assert_ne!(runtime_sim::GoldenCheck::Matches, runtime_sim::GoldenCheck::Missing);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoldenCheck {
    /// The history matches.
    Matches,
    /// No entry for this scenario, size and frame count.
    Missing,
    /// The entry expects another history.
    Differs {
        /// The expected history.
        expected: u64,
    },
}

/// Checks a scenario's history against the golden entries.
///
/// ```
/// use runtime_sim::{GoldenCheck, GoldenEntry, check_golden};
///
/// let golden = [GoldenEntry { name: "x".into(), entities: 1, frames: 2, history: 3 }];
/// assert_eq!(check_golden(&golden, "x", 1, 2, 3), GoldenCheck::Matches);
/// assert_eq!(check_golden(&golden, "x", 1, 2, 4), GoldenCheck::Differs { expected: 3 });
/// assert_eq!(check_golden(&golden, "y", 1, 2, 3), GoldenCheck::Missing);
/// ```
#[must_use]
pub fn check_golden(
    golden: &[GoldenEntry],
    name: &str,
    entities: usize,
    frames: u64,
    history: u64,
) -> GoldenCheck {
    match golden
        .iter()
        .find(|e| e.name == name && e.entities == entities && e.frames == frames)
    {
        None => GoldenCheck::Missing,
        Some(e) if e.history == history => GoldenCheck::Matches,
        Some(e) => GoldenCheck::Differs {
            expected: e.history,
        },
    }
}

/// `golden` with the entry of `entry`'s key replaced (or added), sorted by name and size.
///
/// ```
/// use runtime_sim::{GoldenEntry, bless};
///
/// let old = GoldenEntry { name: "x".into(), entities: 1, frames: 2, history: 3 };
/// let new = GoldenEntry { history: 4, ..old.clone() };
/// assert_eq!(bless(&[old], &[new.clone()]), [new]);
/// ```
#[must_use]
pub fn bless(golden: &[GoldenEntry], new: &[GoldenEntry]) -> Vec<GoldenEntry> {
    let mut entries: Vec<GoldenEntry> = golden
        .iter()
        .filter(|old| {
            !new.iter()
                .any(|n| n.name == old.name && n.entities == old.entities && n.frames == old.frames)
        })
        .cloned()
        .collect();
    entries.extend(new.iter().cloned());
    entries.sort_by(|a, b| (a.frames, &a.name, a.entities).cmp(&(b.frames, &b.name, b.entities)));
    entries
}
