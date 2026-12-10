//! The module contract (DECISIONS #9, #10).

use std::any::Any;
use std::fmt;
use std::panic::{self, AssertUnwindSafe};

use crate::context::{BuildCx, StartCx, StopCx};
use crate::error::{Callback, RuntimeError};

/// A part of an engine: registers systems, exclusive steps, render tasks and resources at
/// `build`, acquires what it needs at `start` and releases it at `stop` (DECISIONS #9, #10).
///
/// Modules are static Rust values linked into the game. The app validates their graph once
/// (names, dependencies, cycles), orders them by a stable topological sort and calls
/// [`build`](Self::build) and [`start`](Self::start) in that order and [`stop`](Self::stop) in
/// reverse. A panic in any callback is caught and becomes an error of the module
/// ([`RuntimeError::ModulePanicked`]). Built-in modules have exactly the access a third-party
/// module has.
///
/// ```
/// use pragma_runtime_core::pragma_ecs::{EcsError, ResMut};
/// use pragma_runtime_core::{BuildCx, Dependency, Module, Phase, RuntimeError};
///
/// #[derive(Default)]
/// struct Score(u64);
///
/// struct ScoreModule;
///
/// impl Module for ScoreModule {
///     fn name(&self) -> &'static str {
///         "game.score"
///     }
///     fn dependencies(&self) -> &[Dependency] {
///         const DEPENDENCIES: &[Dependency] = &[Dependency::optional("game.audio")];
///         DEPENDENCIES
///     }
///     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
///         cx.world().insert_resource(Score::default());
///         cx.add_system(Phase::Update, "count", |mut score: ResMut<Score>| -> Result<(), EcsError> {
///             score.0 += 1;
///             Ok(())
///         })?;
///         Ok(())
///     }
/// }
/// # let _ = ScoreModule;
/// ```
pub trait Module: Send + 'static {
    /// The stable, unique name: `"pragma.physics"`, `"game.combat"`. Not empty, without `/`;
    /// it prefixes the names of the module's systems, steps and render tasks.
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Module, RuntimeError};
    /// struct Hud;
    /// impl Module for Hud {
    ///     fn name(&self) -> &'static str { "game.hud" }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// }
    /// assert_eq!(Hud.name(), "game.hud");
    /// ```
    fn name(&self) -> &'static str;

    /// The modules this one depends on, by name; checked and ordered at build. A module is
    /// built and started after its dependencies and stopped before them.
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Dependency, Module, RuntimeError};
    /// struct Combat;
    /// impl Module for Combat {
    ///     fn name(&self) -> &'static str { "game.combat" }
    ///     fn dependencies(&self) -> &[Dependency] {
    ///         const DEPENDENCIES: &[Dependency] = &[Dependency::required("game.physics")];
    ///         DEPENDENCIES
    ///     }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// }
    /// assert_eq!(Combat.dependencies()[0].name(), "game.physics");
    /// ```
    fn dependencies(&self) -> &[Dependency] {
        &[]
    }

    /// Whether the app can run without the module: an [`Essential`](Criticality::Essential)
    /// module that fails to start stops the app, an [`Optional`](Criticality::Optional) one is
    /// left out (DECISIONS #10, #16).
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Criticality, Module, RuntimeError};
    /// struct Analytics;
    /// impl Module for Analytics {
    ///     fn name(&self) -> &'static str { "game.analytics" }
    ///     fn criticality(&self) -> Criticality { Criticality::Optional }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// }
    /// assert_eq!(Analytics.criticality(), Criticality::Optional);
    /// ```
    fn criticality(&self) -> Criticality {
        Criticality::Essential
    }

    /// Registration: systems into phases, exclusive steps, render tasks and their buffers,
    /// resources. No I/O: a failing build leaves nothing to release.
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Module, RuntimeError};
    /// struct Config(u32);
    /// struct ConfigModule;
    /// impl Module for ConfigModule {
    ///     fn name(&self) -> &'static str { "game.config" }
    ///     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
    ///         cx.world().insert_resource(Config(3));
    ///         Ok(())
    ///     }
    /// }
    /// # let _ = ConfigModule;
    /// ```
    ///
    /// # Errors
    ///
    /// Any error ends the build of the app with [`RuntimeError::ModuleFailed`].
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError>;

    /// Acquisition: devices, files, the network, initial entities. May fail.
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Module, RuntimeError, StartCx};
    /// struct Level;
    /// impl Module for Level {
    ///     fn name(&self) -> &'static str { "game.level" }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    ///     fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
    ///         cx.world().spawn()?;
    ///         Ok(())
    ///     }
    /// }
    /// # let _ = Level;
    /// ```
    ///
    /// # Errors
    ///
    /// An essential module's error stops the modules already started, in reverse order, and is
    /// returned by the app's `start`; an optional module's error leaves it out.
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        let _ = cx;
        Ok(())
    }

    /// Release, in reverse dependency order. Always called for a started module.
    ///
    /// ```
    /// # use pragma_runtime_core::{BuildCx, Module, RuntimeError, StopCx};
    /// struct Save;
    /// impl Module for Save {
    ///     fn name(&self) -> &'static str { "game.save" }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    ///     fn stop(&mut self, cx: &mut StopCx<'_>) -> Result<(), RuntimeError> {
    ///         let _saved = cx.world().contains_resource::<u32>();
    ///         Ok(())
    ///     }
    /// }
    /// # let _ = Save;
    /// ```
    ///
    /// # Errors
    ///
    /// Reported; the other modules are stopped all the same.
    fn stop(&mut self, cx: &mut StopCx<'_>) -> Result<(), RuntimeError> {
        let _ = cx;
        Ok(())
    }
}

/// Whether a failure of a module stops the app (DECISIONS #10, #16).
///
/// ```
/// use pragma_runtime_core::Criticality;
///
/// assert_eq!(Criticality::default(), Criticality::Essential);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Criticality {
    /// The app cannot run without it: a failing `start` stops the app.
    #[default]
    Essential,
    /// The app runs without it: a failing `start` leaves it out.
    Optional,
}

/// Where a module is in its lifecycle (DECISIONS #10).
///
/// ```
/// use pragma_runtime_core::ModuleState;
///
/// assert!(ModuleState::Running.is_running());
/// assert!(!ModuleState::Failed.is_running());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ModuleState {
    /// Built; not started yet.
    Built,
    /// Started: its systems, exclusive steps and render tasks run.
    Running,
    /// An optional module whose `start` failed: it was not started, its exclusive steps and
    /// render tasks are skipped, and `stop` is not called (DECISIONS #40).
    Failed,
    /// Stopped.
    Stopped,
}

impl ModuleState {
    /// Whether the module was started and not stopped.
    ///
    /// ```
    /// assert!(!pragma_runtime_core::ModuleState::Built.is_running());
    /// ```
    #[must_use]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }
}

/// Whether a dependency must be present.
///
/// ```
/// use pragma_runtime_core::{Dependency, DependencyKind};
///
/// assert_eq!(Dependency::optional("x").kind(), DependencyKind::Optional);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DependencyKind {
    /// Must be registered; [`RuntimeError::MissingDependency`] otherwise.
    Required,
    /// Orders this module after the other one if it is registered.
    Optional,
}

/// A dependency of a module on another module, by name (DECISIONS #9).
///
/// The constructors are `const`, so [`Module::dependencies`] can return a `const` slice.
///
/// ```
/// use pragma_runtime_core::Dependency;
///
/// const DEPENDENCIES: &[Dependency] =
///     &[Dependency::required("pragma.physics"), Dependency::optional("pragma.audio")];
/// assert!(DEPENDENCIES[0].is_required());
/// assert!(!DEPENDENCIES[1].is_required());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Dependency {
    name: &'static str,
    kind: DependencyKind,
}

impl Dependency {
    /// A dependency that must be registered.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::Dependency::required("a").name(), "a");
    /// ```
    #[must_use]
    pub const fn required(name: &'static str) -> Self {
        Self {
            name,
            kind: DependencyKind::Required,
        }
    }

    /// A dependency that orders the module after `name` if it is registered and is ignored
    /// otherwise.
    ///
    /// ```
    /// assert!(!pragma_runtime_core::Dependency::optional("a").is_required());
    /// ```
    #[must_use]
    pub const fn optional(name: &'static str) -> Self {
        Self {
            name,
            kind: DependencyKind::Optional,
        }
    }

    /// The name of the module depended on.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::Dependency::optional("ui").name(), "ui");
    /// ```
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Whether it is required or optional.
    ///
    /// ```
    /// use pragma_runtime_core::{Dependency, DependencyKind};
    ///
    /// assert_eq!(Dependency::required("a").kind(), DependencyKind::Required);
    /// ```
    #[must_use]
    pub const fn kind(&self) -> DependencyKind {
        self.kind
    }

    /// Whether it is required.
    ///
    /// ```
    /// assert!(pragma_runtime_core::Dependency::required("a").is_required());
    /// ```
    #[must_use]
    pub const fn is_required(&self) -> bool {
        matches!(self.kind, DependencyKind::Required)
    }
}

/// A module's id in an app: its position in the app's module order (build and start order).
///
/// ```
/// use pragma_runtime_core::ModuleId;
///
/// let id = ModuleId::new(2);
/// assert_eq!(id.index(), 2);
/// assert_eq!(id.to_string(), "#2");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleId(u32);

impl ModuleId {
    /// The id of the module at `index` in the module order.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::ModuleId::new(0).index(), 0);
    /// ```
    #[must_use]
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// The position in the module order.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::ModuleId::new(5).index(), 5);
    /// ```
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Calls a module callback, turning an error into [`RuntimeError::ModuleFailed`] and a panic
/// into [`RuntimeError::ModulePanicked`] (DECISIONS #9): a panic in `build`, `start` or `stop`
/// never leaves the app.
///
/// Catching needs `panic = "unwind"` (`docs/fault-tolerance.md` RT1).
///
/// ```
/// use pragma_runtime_core::{Callback, RuntimeError, call_module};
///
/// let ok = call_module("game.a", Callback::Start, || Ok(7));
/// assert_eq!(ok, Ok(7));
///
/// let panicked = call_module("game.a", Callback::Start, || -> Result<(), RuntimeError> {
///     panic!("no device")
/// });
/// assert!(matches!(
///     panicked,
///     Err(RuntimeError::ModulePanicked { module: "game.a", callback: Callback::Start, ref message })
///         if message == "no device"
/// ));
/// ```
///
/// # Errors
///
/// As described: the callback's error, wrapped with the module and the callback, or the panic.
pub fn call_module<R>(
    module: &'static str,
    callback: Callback,
    f: impl FnOnce() -> Result<R, RuntimeError>,
) -> Result<R, RuntimeError> {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(source)) => Err(RuntimeError::ModuleFailed {
            module,
            callback,
            source: Box::new(source),
        }),
        Err(payload) => Err(RuntimeError::ModulePanicked {
            module,
            callback,
            message: panic_message(payload.as_ref()),
        }),
    }
}

/// The message of a panic payload: the `&str` or `String` it carries.
///
/// ```
/// use pragma_runtime_core::panic_message;
///
/// let payload = std::panic::catch_unwind(|| panic!("boom {}", 1)).unwrap_err();
/// assert_eq!(panic_message(payload.as_ref()), "boom 1");
/// ```
#[must_use]
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        String::from("<non-string panic payload>")
    }
}
