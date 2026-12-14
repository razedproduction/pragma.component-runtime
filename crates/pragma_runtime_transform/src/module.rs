//! `TransformModule`: the hierarchy steps and propagation in the frame (DECISIONS #21, #47).

use crate::core::pragma_ecs::Events;
use crate::core::{BuildCx, Module, Phase, RuntimeError};
use crate::hierarchy::{
    CommandCursor, HierarchyCommand, HierarchyDirty, HierarchyEvent, HierarchyStep, TransformConfig,
};
use crate::propagate::{Propagation, TransformReport};

/// The module of the transform hierarchy, named [`TransformModule::NAME`].
///
/// At `build` it inserts the [`TransformConfig`] and [`TransformReport`] resources and the
/// event types [`HierarchyCommand`] and [`HierarchyEvent`], and registers:
///
/// - `pragma.transform/hierarchy`, a [`HierarchyStep`] at the end of **every** phase (after
///   every fixed step in `FixedUpdate`): hierarchy commands sent by systems take effect at the
///   end of the phase they were sent in;
/// - `pragma.transform/propagate`, the [`Propagation`] at the end of `PostUpdate`, after that
///   phase's hierarchy step: `GlobalTransform` is current from `Extract` on, in every frame.
///
/// Modules that read `GlobalTransform` in `PostUpdate` exclusive steps or write `Transform`
/// there should depend on it, so their steps are registered after its own.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_transform::core::pragma_ecs::{EcsError, EventWriter, Query, Res, World};
/// use pragma_runtime_transform::core::{BuildCx, Dependency, Module, Phase, RuntimeError, StartCx};
/// use pragma_runtime_transform::math::Vec3;
/// use pragma_runtime_transform::{GlobalTransform, Transform, TransformModule, set_parent};
/// # use pragma_runtime_transform::core::pragma_core::prelude::*;
///
/// // Used through the app (`pragma_runtime_app`); here the module is built by hand.
/// let mut registry = pragma_runtime_transform::core::Registry::new();
/// let mut world = World::new();
/// let mut module = TransformModule::default();
/// module.build(&mut BuildCx::new(pragma_runtime_transform::core::ModuleId::new(0), TransformModule::NAME, &mut registry, &mut world))?;
/// let registered = registry.build()?;
/// assert_eq!(registered.steps.get(Phase::PostUpdate).len(), 2); // hierarchy, propagate
/// assert_eq!(registered.steps.get(Phase::Update).len(), 1);     // hierarchy
/// # Ok::<(), RuntimeError>(())
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct TransformModule {
    config: TransformConfig,
}

impl TransformModule {
    /// The module's name, for dependencies: `Dependency::required(TransformModule::NAME)`.
    pub const NAME: &'static str = "pragma.transform";

    /// The module with `config`.
    ///
    /// ```
    /// use pragma_runtime_transform::{TransformConfig, TransformModule};
    /// let module = TransformModule::new(TransformConfig::default().with_max_depth(32));
    /// assert_eq!(module.config().max_depth(), 32);
    /// ```
    #[must_use]
    pub const fn new(config: TransformConfig) -> Self {
        Self { config }
    }

    /// The module's settings.
    ///
    /// ```
    /// use pragma_runtime_transform::TransformModule;
    /// assert_eq!(TransformModule::default().config().max_depth(), 256);
    /// ```
    #[must_use]
    pub const fn config(&self) -> &TransformConfig {
        &self.config
    }
}

impl Module for TransformModule {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        self.config.validate()?;
        let world = cx.world();
        world.insert_resource(self.config);
        world.insert_resource(TransformReport::default());
        if !world.contains_resource::<HierarchyDirty>() {
            world.insert_resource(HierarchyDirty::default());
        }
        if !world.contains_resource::<CommandCursor>() {
            world.insert_resource(CommandCursor::default());
        }
        if !world.contains_resource::<Events<HierarchyCommand>>() {
            world.insert_resource(Events::<HierarchyCommand>::new());
        }
        if !world.contains_resource::<Events<HierarchyEvent>>() {
            world.insert_resource(Events::<HierarchyEvent>::new());
        }
        for phase in Phase::ALL {
            cx.add_exclusive_step(phase, "hierarchy", HierarchyStep::new())?;
            if phase == Phase::PostUpdate {
                cx.add_exclusive_step(phase, "propagate", Propagation::new(self.config))?;
            }
        }
        Ok(())
    }
}
