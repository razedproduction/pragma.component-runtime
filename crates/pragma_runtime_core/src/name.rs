//! [`Name`]: a human-readable name of an entity.

use core::fmt;
use core::ops::Deref;

/// A human-readable name of an entity, for the editor's hierarchy, logs and lookups by tools. Not
/// unique and not an identity: entities are found by `Entity`, names are for people.
///
/// Reflected as a string under the stable name `"pragma.Name"` (`pragma_runtime_reflect`).
///
/// ```
/// use pragma_runtime_core::Name;
/// use pragma_runtime_core::pragma_ecs::World;
///
/// let mut world = World::new();
/// let player = world.spawn_bundle((Name::new("player"),))?;
/// assert_eq!(world.get::<Name>(player).map(Name::as_str), Some("player"));
/// # Ok::<(), pragma_runtime_core::pragma_ecs::EcsError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(String);

impl Name {
    /// A name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// The name as a `&str`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Replaces the name.
    pub fn set(&mut self, name: impl Into<String>) {
        self.0 = name.into();
    }

    /// The name as a `String`.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Name {
    fn from(name: &str) -> Self {
        Self(name.to_owned())
    }
}

impl From<String> for Name {
    fn from(name: String) -> Self {
        Self(name)
    }
}
