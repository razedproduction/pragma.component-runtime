//! The pragma runtime application.
//!
//! **Status: M1, the loop.** [`App`] is the single owner of the engine — the pool, the executor,
//! the `World` and the modules (DECISIONS #2, #7). An [`AppBuilder`] validates the module graph
//! once ([`graph::module_order`]: names, duplicates, missing dependencies, cycles) and builds
//! every module and every phase schedule (`docs/architecture.md` §3, §5).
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
pub use config::AppConfig;
pub use fixed::{FixedStep, StepPlan};
pub use runner::{HeadlessRunner, RunSummary, Runner};

/// The runtime core: the module contract, errors, phases (`pragma_runtime_core`).
pub use pragma_runtime_core as core;
