//! The pragma runtime application.
//!
//! **Status: 0.3.0 (M1, the loop, and E1 and E3 of the editor slice).** [`App`] is the single owner of the engine — the pool, the executor,
//! the `World` and the modules (DECISIONS #2, #7). An [`AppBuilder`] validates the module graph
//! once ([`graph::module_order`]: names, duplicates, missing dependencies, cycles) and builds
//! every module and every phase schedule (`docs/architecture.md` §3, §5).
//!
//! - **Lifecycle** (DECISIONS #10, #40): [`App::start`], [`App::stop`] (also on drop).
//! - **The frame** (DECISIONS #11, #33, #34, #41): [`App::frame`] applies a
//!   [`FrameInput`](core::FrameInput), runs `First`, `PreUpdate`, `FixedUpdate` 0..k times,
//!   `Update`, `PostUpdate`, `Extract` (each followed by its exclusive steps), the render stage
//!   and `Last`, updates every event type once and writes the
//!   [`RuntimeReport`](core::RuntimeReport). A warm frame allocates nothing.
//! - **Time** (DECISIONS #12, #13, #39): the one accumulator, [`FixedStep`].
//! - **Runners** (DECISIONS #36, #48): the [`Runner`] hook and [`HeadlessRunner`]; [`App::run`];
//!   the runner's events, suspend/resume ([`SuspendPolicy`]), single steps, the data directory.
//!
//! The supervisor (quarantine, recovery, hangs, crash reports) is M2.
//!
//! ```
//! use pragma_runtime_app::{App, AppConfig};
//! use pragma_runtime_app::core::{BuildCx, Module, Phase, RuntimeError};
//!
//! struct Game;
//! impl Module for Game {
//!     fn name(&self) -> &'static str { "game" }
//!     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
//!         cx.add_system(Phase::Update, "think", || {})?;
//!         Ok(())
//!     }
//! }
//!
//! let app = App::builder(AppConfig::default().with_workers(1))?.module(Game)?.build()?;
//! assert_eq!(app.systems().len(), 1);
//! # Ok::<(), RuntimeError>(())
//! ```
#![forbid(unsafe_code)]

mod app;
mod config;
mod fixed;
mod frame;
pub mod graph;
mod runner;

pub use app::{App, AppBuilder};
pub use config::{AppConfig, SuspendPolicy};
pub use fixed::{FixedStep, StepPlan};
pub use runner::{HeadlessRunner, RunSummary, Runner};

/// The runtime core: the module contract, errors, phases (`pragma_runtime_core`).
pub use pragma_runtime_core as core;
