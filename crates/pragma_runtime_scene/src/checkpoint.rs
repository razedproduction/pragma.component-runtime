//! Recovery checkpoints (fault-tolerance §3.7).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use pragma_runtime_core::pragma_ecs::World;
use pragma_runtime_reflect::TypeRegistry;

use crate::{Capture, RestoreReport, SceneError, Snapshot, all_entities, save_to_file};

/// Limits of [`Checkpoints`].
///
/// ```
/// use pragma_runtime_scene::CheckpointConfig;
/// assert_eq!(CheckpointConfig::default().max_checkpoints(), 4);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointConfig {
    max_checkpoints: usize,
    max_recovery_entities: usize,
}

impl Default for CheckpointConfig {
    fn default() -> Self {
        Self {
            max_checkpoints: 4,
            max_recovery_entities: 200_000,
        }
    }
}

impl CheckpointConfig {
    /// The checkpoints kept in memory; the oldest is dropped.
    #[must_use]
    pub const fn max_checkpoints(&self) -> usize {
        self.max_checkpoints
    }

    /// A different number of checkpoints kept.
    #[must_use]
    pub const fn with_max_checkpoints(mut self, max: usize) -> Self {
        self.max_checkpoints = max;
        self
    }

    /// A different bound on the entities of a recovery file: the bound on the time the
    /// best-effort write at a fault may take.
    #[must_use]
    pub const fn with_max_recovery_entities(mut self, max: usize) -> Self {
        self.max_recovery_entities = max;
        self
    }
}

/// A snapshot with the label it was requested under (`"level 3"`, `"periodic"`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Checkpoint {
    /// The label.
    pub label: String,
    /// The state.
    pub snapshot: Snapshot,
}

/// A bounded ring of snapshots a game requests at state boundaries and periodically, which
/// safe mode and the editor restore, and the writer of the recovery file. A resource
/// (inserted by [`SceneModule`](crate::SceneModule)).
///
/// ```
/// use pragma_runtime_scene::Checkpoints;
/// use pragma_runtime_scene::app::core::{Name, pragma_ecs::World};
/// use pragma_runtime_scene::reflect::TypeRegistry;
/// use pragma_runtime_scene::transform;
///
/// let mut world = World::new();
/// TypeRegistry::update(&mut world, |t| { transform::register_types(t)?; pragma_runtime_scene::register_types(t) })?;
/// let types = TypeRegistry::from_world(&world);
/// let hero = world.spawn_bundle((Name::new("Hero"),))?;
///
/// let mut checkpoints = Checkpoints::default();
/// checkpoints.push(&world, &types, "level 1")?;
/// world.insert(hero, Name::new("Broken"))?;
/// checkpoints.restore_latest(&mut world, &types)?;
/// assert_eq!(world.get::<Name>(hero).map(|n| n.as_str()), Some("Hero"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct Checkpoints {
    config: CheckpointConfig,
    ring: VecDeque<Checkpoint>,
}

impl Checkpoints {
    /// Checkpoints with `config`.
    #[must_use]
    pub fn new(config: CheckpointConfig) -> Self {
        Self {
            config,
            ring: VecDeque::new(),
        }
    }

    /// Takes a snapshot of the world under `label`, dropping the oldest if the ring is full.
    ///
    /// # Errors
    ///
    /// The errors of [`Snapshot::capture`].
    pub fn push(
        &mut self,
        world: &World,
        types: &TypeRegistry,
        label: impl Into<String>,
    ) -> Result<(), SceneError> {
        let snapshot = Snapshot::capture(world, types)?;
        while self.ring.len() >= self.config.max_checkpoints.max(1) {
            self.ring.pop_front();
        }
        self.ring.push_back(Checkpoint {
            label: label.into(),
            snapshot,
        });
        Ok(())
    }

    /// The kept checkpoints, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Checkpoint> {
        self.ring.iter()
    }

    /// The number of checkpoints kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ring.len()
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// The newest checkpoint.
    #[must_use]
    pub fn latest(&self) -> Option<&Checkpoint> {
        self.ring.back()
    }

    /// Restores the newest checkpoint ([`Snapshot::restore`]); `None` if there is none.
    ///
    /// # Errors
    ///
    /// The errors of [`Snapshot::restore`].
    pub fn restore_latest(
        &self,
        world: &mut World,
        types: &TypeRegistry,
    ) -> Result<Option<RestoreReport>, SceneError> {
        match self.latest() {
            Some(c) => c.snapshot.restore(world, types).map(Some),
            None => Ok(None),
        }
    }

    /// Writes the world as a scene to `<dir>/<name>.recovery.pscene`, best effort and bounded
    /// by [`CheckpointConfig::with_max_recovery_entities`]: the file a supervisor writes before
    /// an orderly shutdown caused by a fault, so progress survives an engine fault. The name
    /// is a plain file stem and the extension is fixed, so it can never be a save game's file
    /// when `dir` is the recovery directory.
    ///
    /// # Errors
    ///
    /// [`SceneError::RecoveryTooLarge`], [`SceneError::InvalidRecoveryName`],
    /// [`SceneError::Io`], and the errors of [`save_to_file`].
    pub fn write_recovery_file(
        &self,
        world: &World,
        types: &TypeRegistry,
        dir: &Path,
        name: &str,
    ) -> Result<PathBuf, SceneError> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(SceneError::InvalidRecoveryName {
                name: name.to_owned(),
            });
        }
        let entities = all_entities(world)?.len();
        if entities > self.config.max_recovery_entities {
            return Err(SceneError::RecoveryTooLarge {
                entities,
                max: self.config.max_recovery_entities,
            });
        }
        std::fs::create_dir_all(dir).map_err(|e| SceneError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let path = dir.join(format!("{name}.recovery.pscene"));
        save_to_file(world, types, Capture::World, &path)?;
        Ok(path)
    }
}
