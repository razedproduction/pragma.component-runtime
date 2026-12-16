//! `SceneId` and `SceneModule`.

use pragma_runtime_core::{BuildCx, Module, Phase, RuntimeError};
use pragma_runtime_reflect::{Reflect, ReflectError, TypeRegistry};

/// The scene-local id an entity got from a scene (`pragma.SceneId`).
///
/// [`instantiate`](crate::instantiate) attaches it to every entity it spawns, and saving keeps
/// it, so a scene that is loaded and saved again keeps its ids and a text diff stays small.
/// Entities that have none get fresh ids when saved. Read-only for tools: only the scene code
/// writes it.
///
/// ```
/// use pragma_runtime_scene::SceneId;
/// assert_eq!(SceneId(4).get(), 4);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Reflect)]
#[reflect(name = "pragma.SceneId", read_only)]
pub struct SceneId(pub u64);

impl SceneId {
    /// The id.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The components of a scene entity whose types are not registered (a scene from a newer build,
/// a module that is not loaded), kept as data so saving the scene again does not lose them.
/// Entity references inside are live entities, remapped like those of registered components.
///
/// Not a reflected type: tools do not see it, only the scene code reads and writes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OpaqueComponents(pub Vec<crate::SceneComponent>);

/// The stable name of [`SceneId`].
pub const SCENE_ID_NAME: &str = "pragma.SceneId";

/// Registers [`SceneId`] (and the core types) in `types`.
///
/// # Errors
///
/// [`ReflectError::DuplicateName`] if another type holds the name.
pub fn register_types(types: &mut TypeRegistry) -> Result<(), ReflectError> {
    types.register_core_types();
    types.register_component::<SceneId>()
}

/// The module that registers [`SceneId`] in the world's type registry at `build`. Scenes
/// themselves are plain functions ([`save_to_string`](crate::save_to_string),
/// [`load_from_str`](crate::load_from_str), [`Snapshot`](crate::Snapshot)): the editor and the
/// player call them from exclusive steps or between frames.
#[derive(Debug, Clone, Copy, Default)]
pub struct SceneModule;

impl SceneModule {
    /// The module's name.
    pub const NAME: &'static str = "pragma.scene";
}

impl Module for SceneModule {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        TypeRegistry::update(cx.world(), register_types)?;
        let world = cx.world();
        if !world.contains_resource::<crate::SceneLoader>() {
            world.insert_resource(crate::SceneLoader::default());
        }
        if !world.contains_resource::<crate::SceneQueue>() {
            world.insert_resource(crate::SceneQueue::default());
        }
        if !world.contains_resource::<crate::Checkpoints>() {
            world.insert_resource(crate::Checkpoints::default());
        }
        cx.add_exclusive_step(Phase::PreUpdate, "instantiate", crate::SceneStep)?;
        Ok(())
    }
}
