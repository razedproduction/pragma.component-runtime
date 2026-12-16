//! [`TypeRegistry`]: registered types by stable name and `TypeId`, and component access by name.

use core::any::TypeId;
use core::fmt;
use std::collections::HashMap;
use std::sync::Arc;

use pragma_runtime_core::pragma_ecs::{Entity, World};

use crate::reflect::{FieldPath, apply_atomic, check_write, walk, walk_mut};
use crate::{Reflect, ReflectError, TypeInfo, Value};

/// How the registry reaches a component type in a `World`: monomorphized functions, so no
/// `unsafe` and no dynamic component API is needed from `pragma_ecs`.
#[derive(Clone, Copy)]
struct ComponentFns {
    get: fn(&World, Entity) -> Option<&dyn Reflect>,
    get_mut: fn(&mut World, Entity) -> Option<&mut dyn Reflect>,
    insert: fn(&mut World, Entity, &Value) -> Result<(), ReflectError>,
    remove: fn(&mut World, Entity) -> Result<Option<Value>, ReflectError>,
}

fn get_component<T: Reflect>(world: &World, entity: Entity) -> Option<&dyn Reflect> {
    world.get::<T>(entity).map(Reflect::as_reflect)
}

fn get_component_mut<T: Reflect>(world: &mut World, entity: Entity) -> Option<&mut dyn Reflect> {
    world.get_mut::<T>(entity).map(Reflect::as_reflect_mut)
}

fn insert_component<T: Reflect>(
    world: &mut World,
    entity: Entity,
    value: &Value,
) -> Result<(), ReflectError> {
    let component = T::from_value(value)?;
    world.insert(entity, component)?;
    Ok(())
}

fn remove_component<T: Reflect>(
    world: &mut World,
    entity: Entity,
) -> Result<Option<Value>, ReflectError> {
    Ok(world.remove::<T>(entity)?.map(|c| c.to_value()))
}

/// One registered type: its [`TypeInfo`] and, for a component, how to reach it in a world.
#[derive(Clone, Copy)]
pub struct TypeRegistration {
    info: TypeInfo,
    component: Option<ComponentFns>,
}

impl fmt::Debug for TypeRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypeRegistration")
            .field("name", &self.info.name())
            .field("type_name", &self.info.type_name())
            .field("component", &self.component.is_some())
            .finish()
    }
}

impl TypeRegistration {
    /// The type's information.
    #[must_use]
    pub const fn info(&self) -> &TypeInfo {
        &self.info
    }

    /// The stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.info.name()
    }

    /// Whether the type is registered as a component.
    #[must_use]
    pub const fn is_component(&self) -> bool {
        self.component.is_some()
    }
}

/// One migration step: the value of a type at version `from` becomes its value at `from + 1`.
pub type MigrationFn = fn(Value) -> Result<Value, ReflectError>;

#[derive(Clone, Default)]
struct Inner {
    migrations: HashMap<&'static str, Vec<(u32, MigrationFn)>>,
    entries: Vec<TypeRegistration>,
    by_id: HashMap<TypeId, usize>,
    by_name: HashMap<&'static str, usize>,
}

/// The registry of reflected types: stable name → type, `TypeId` → type, in registration
/// order; and, for the types registered as components, access to them on entities of a `World`
/// by name — what the inspector, undo and scenes use.
///
/// One mechanism for scenes, the editor's inspector and the UI property grid (DECISIONS #50).
/// Modules register their types in `build` with [`TypeRegistry::update`], which keeps the
/// registry as a world resource; tools take a cheap clone ([`TypeRegistry::from_world`], an
/// `Arc` inside) and use it together with `&mut World`.
///
/// ```
/// use pragma_runtime_reflect::{Reflect, TypeRegistry, Value};
/// use pragma_runtime_core::pragma_ecs::World;
///
/// #[derive(Reflect)]
/// #[reflect(name = "game.Health")]
/// struct Health {
///     #[reflect(min = 0, max = 100)]
///     hp: f32,
/// }
///
/// let mut world = World::new();
/// TypeRegistry::update(&mut world, |types| types.register_component::<Health>())?;
/// let types = TypeRegistry::from_world(&world);
///
/// let e = world.spawn_bundle((Health { hp: 50.0 },))?;
/// let names: Vec<_> = types.components_of(&world, e).map(|r| r.name()).collect();
/// assert_eq!(names, ["game.Health"]);
///
/// let old = types.write_field(&mut world, e, "game.Health", "hp", &Value::F32(75.0))?;
/// assert_eq!(old, Value::F32(50.0)); // the undo step: old and new value of the field
/// assert_eq!(types.read_field(&world, e, "game.Health", "hp")?, Value::F32(75.0));
/// assert!(types.write_field(&mut world, e, "game.Health", "hp", &Value::F32(-1.0)).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct TypeRegistry {
    inner: Arc<Inner>,
}

impl fmt::Debug for TypeRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.inner.entries.iter()).finish()
    }
}

fn validate_type_name(name: &str) -> Result<(), ReflectError> {
    if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '[' || c == ']') {
        return Err(ReflectError::InvalidTypeName {
            name: name.to_owned(),
        });
    }
    Ok(())
}

impl TypeRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with the types of this crate registered: the primitives, `String`,
    /// `Entity`, the `pragma_math` vectors, `Quat`, `Mat3`, `Affine3`, and the component
    /// `Name` ([`register_core_types`](Self::register_core_types)).
    #[must_use]
    pub fn with_core_types() -> Self {
        let mut registry = Self::new();
        registry.register_core_types();
        registry
    }

    /// Runs `f` on the world's registry (the `TypeRegistry` resource; created with
    /// [`register_core_types`](Self::register_core_types) if absent) and keeps it in the
    /// world. The way modules register their types in `build`.
    ///
    /// # Errors
    ///
    /// The error of `f`; the registry keeps what `f` registered before it.
    pub fn update<R>(
        world: &mut World,
        f: impl FnOnce(&mut TypeRegistry) -> Result<R, ReflectError>,
    ) -> Result<R, ReflectError> {
        let mut registry = world
            .remove_resource::<TypeRegistry>()
            .unwrap_or_else(Self::with_core_types);
        let result = f(&mut registry);
        world.insert_resource(registry);
        result
    }

    /// A clone of the world's registry (cheap: an `Arc`), or one with only the core types if
    /// the world has none. Use it alongside `&mut World`.
    #[must_use]
    pub fn from_world(world: &World) -> Self {
        world
            .resource::<TypeRegistry>()
            .map_or_else(Self::with_core_types, |registry| (*registry).clone())
    }

    /// Registers this crate's types (see [`with_core_types`](Self::with_core_types)).
    /// Idempotent.
    pub fn register_core_types(&mut self) {
        use pragma_math::{
            Affine3, DVec2, DVec3, DVec4, IVec2, IVec3, IVec4, Mat3, Quat, UVec2, UVec3, UVec4,
            Vec2, Vec3, Vec4,
        };
        // The names are fixed and distinct, so these cannot fail; an error would only mean a
        // second registration under the same name, which is ignored.
        let _ = self.register::<bool>();
        let _ = self.register::<i8>();
        let _ = self.register::<i16>();
        let _ = self.register::<i32>();
        let _ = self.register::<i64>();
        let _ = self.register::<isize>();
        let _ = self.register::<u8>();
        let _ = self.register::<u16>();
        let _ = self.register::<u32>();
        let _ = self.register::<u64>();
        let _ = self.register::<usize>();
        let _ = self.register::<f32>();
        let _ = self.register::<f64>();
        let _ = self.register::<String>();
        let _ = self.register::<Entity>();
        let _ = self.register::<Vec2>();
        let _ = self.register::<Vec3>();
        let _ = self.register::<Vec4>();
        let _ = self.register::<DVec2>();
        let _ = self.register::<DVec3>();
        let _ = self.register::<DVec4>();
        let _ = self.register::<IVec2>();
        let _ = self.register::<IVec3>();
        let _ = self.register::<IVec4>();
        let _ = self.register::<UVec2>();
        let _ = self.register::<UVec3>();
        let _ = self.register::<UVec4>();
        let _ = self.register::<Quat>();
        let _ = self.register::<Mat3>();
        let _ = self.register::<Affine3>();
        let _ = self.register_component::<pragma_runtime_core::Name>();
    }

    fn insert(
        &mut self,
        info: TypeInfo,
        component: Option<ComponentFns>,
    ) -> Result<(), ReflectError> {
        validate_type_name(info.name())?;
        if let Some(&index) = self.inner.by_id.get(&info.type_id()) {
            // Registering a type twice is allowed (two modules may both need `Vec3`); a
            // component registration upgrades a plain one.
            if component.is_some() {
                let inner = Arc::make_mut(&mut self.inner);
                if let Some(entry) = inner.entries.get_mut(index) {
                    entry.component = component;
                }
            }
            return Ok(());
        }
        if let Some(existing) = self
            .inner
            .by_name
            .get(info.name())
            .and_then(|&i| self.inner.entries.get(i))
        {
            return Err(ReflectError::DuplicateName {
                name: info.name(),
                existing: existing.info.type_name(),
            });
        }
        let inner = Arc::make_mut(&mut self.inner);
        let index = inner.entries.len();
        inner.entries.push(TypeRegistration { info, component });
        inner.by_id.insert(info.type_id(), index);
        inner.by_name.insert(info.name(), index);
        Ok(())
    }

    /// Registers `T` as a data type (a field type, a resource, a value an inspector edits).
    /// Registering the same type again is a no-op.
    ///
    /// # Errors
    ///
    /// [`ReflectError::InvalidTypeName`], [`ReflectError::DuplicateName`] (another type has
    /// the name). The registry is unchanged on an error.
    pub fn register<T: Reflect>(&mut self) -> Result<(), ReflectError> {
        self.insert(T::type_info(), None)
    }

    /// Registers `T` as a component: [`components_of`](Self::components_of) lists it and the
    /// field and component operations reach it by name. Upgrades an earlier
    /// [`register`](Self::register) of `T`.
    ///
    /// # Errors
    ///
    /// As [`register`](Self::register).
    pub fn register_component<T: Reflect>(&mut self) -> Result<(), ReflectError> {
        let fns = ComponentFns {
            get: get_component::<T>,
            get_mut: get_component_mut::<T>,
            insert: insert_component::<T>,
            remove: remove_component::<T>,
        };
        self.insert(T::type_info(), Some(fns))
    }

    /// Registers the step that turns a value of the type `name` saved at version `from` into
    /// its value at `from + 1` (a scene stores the version of each component; loading runs the
    /// chain `from .. current`). The type must be registered, `from` below its current version,
    /// and the step not yet registered.
    ///
    /// ```
    /// use pragma_runtime_reflect::{Reflect, TypeRegistry, Value};
    ///
    /// #[derive(Debug, PartialEq, Reflect)]
    /// #[reflect(name = "game.Hp", version = 2)]
    /// struct Hp { points: f32 }
    ///
    /// let mut types = TypeRegistry::new();
    /// types.register::<Hp>()?;
    /// // Version 1 stored `hp`; version 2 calls it `points`.
    /// types.add_migration("game.Hp", 1, |v| match v {
    ///     Value::Struct(f) => Ok(Value::Struct(
    ///         f.into_iter().map(|(n, v)| (if n == "hp" { "points".into() } else { n }, v)).collect(),
    ///     )),
    ///     other => Ok(other),
    /// })?;
    /// let old = Value::Struct(vec![("hp".into(), Value::F32(3.0))]);
    /// let new = types.migrate("game.Hp", 1, old)?;
    /// assert_eq!(Hp::from_value(&new)?, Hp { points: 3.0 });
    /// # Ok::<(), pragma_runtime_reflect::ReflectError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ReflectError::UnknownType`], [`ReflectError::InvalidMigration`].
    pub fn add_migration(
        &mut self,
        name: &str,
        from: u32,
        step: MigrationFn,
    ) -> Result<(), ReflectError> {
        let registration = self.get(name).ok_or_else(|| ReflectError::UnknownType {
            name: name.to_owned(),
        })?;
        let (key, current) = (registration.name(), registration.info().version());
        let invalid = |reason| ReflectError::InvalidMigration {
            name: name.to_owned(),
            from,
            reason,
        };
        if from >= current {
            return Err(invalid(
                "the version is not below the type's current version",
            ));
        }
        let inner = Arc::make_mut(&mut self.inner);
        let steps = inner.migrations.entry(key).or_default();
        if steps.iter().any(|(f, _)| *f == from) {
            return Err(invalid("the step is already registered"));
        }
        steps.push((from, step));
        Ok(())
    }

    /// Brings `value`, saved by the type `name` at version `from`, to its current version by
    /// running the registered steps in order. A `from` equal to the current version returns the
    /// value unchanged.
    ///
    /// # Errors
    ///
    /// [`ReflectError::UnknownType`], [`ReflectError::NewerVersion`],
    /// [`ReflectError::MissingMigration`], and what a step returns.
    pub fn migrate(&self, name: &str, from: u32, value: Value) -> Result<Value, ReflectError> {
        let registration = self.get(name).ok_or_else(|| ReflectError::UnknownType {
            name: name.to_owned(),
        })?;
        let current = registration.info().version();
        if from > current {
            return Err(ReflectError::NewerVersion {
                name: name.to_owned(),
                found: from,
                current,
            });
        }
        let steps = self.inner.migrations.get(registration.name());
        let mut value = value;
        for version in from..current {
            let step = steps
                .and_then(|s| s.iter().find(|(f, _)| *f == version))
                .map(|(_, f)| *f)
                .ok_or_else(|| ReflectError::MissingMigration {
                    name: name.to_owned(),
                    from: version,
                })?;
            value = step(value)?;
        }
        Ok(value)
    }

    /// The registration of the type with the stable `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&TypeRegistration> {
        self.inner
            .by_name
            .get(name)
            .and_then(|&i| self.inner.entries.get(i))
    }

    /// The registration of `type_id`.
    #[must_use]
    pub fn get_by_id(&self, type_id: TypeId) -> Option<&TypeRegistration> {
        self.inner
            .by_id
            .get(&type_id)
            .and_then(|&i| self.inner.entries.get(i))
    }

    /// The registration of `T`.
    #[must_use]
    pub fn get_of<T: 'static>(&self) -> Option<&TypeRegistration> {
        self.get_by_id(TypeId::of::<T>())
    }

    /// Every registration, in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &TypeRegistration> {
        self.inner.entries.iter()
    }

    /// The number of registered types.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.entries.len()
    }

    /// Whether nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.entries.is_empty()
    }

    fn component(
        &self,
        name: &str,
    ) -> Result<(&'static str, ComponentFns, TypeInfo), ReflectError> {
        let registration = self.get(name).ok_or_else(|| ReflectError::UnknownType {
            name: name.to_owned(),
        })?;
        let fns = registration.component.ok_or(ReflectError::NotAComponent {
            name: registration.name(),
        })?;
        Ok((registration.name(), fns, registration.info))
    }

    /// The registered components `entity` has, in registration order (empty if it is not
    /// alive). Components of unregistered types are not listed.
    pub fn components_of<'a>(
        &'a self,
        world: &'a World,
        entity: Entity,
    ) -> impl Iterator<Item = &'a TypeRegistration> + 'a {
        self.inner.entries.iter().filter(move |registration| {
            registration
                .component
                .is_some_and(|fns| (fns.get)(world, entity).is_some())
        })
    }

    /// The component `component` (a stable name) of `entity`.
    ///
    /// # Errors
    ///
    /// [`ReflectError::UnknownType`], [`ReflectError::NotAComponent`],
    /// [`ReflectError::NoSuchEntity`], [`ReflectError::MissingComponent`].
    pub fn reflect<'w>(
        &self,
        world: &'w World,
        entity: Entity,
        component: &str,
    ) -> Result<&'w dyn Reflect, ReflectError> {
        let (name, fns, _) = self.component(component)?;
        if !world.contains(entity) {
            return Err(ReflectError::NoSuchEntity { entity });
        }
        (fns.get)(world, entity).ok_or(ReflectError::MissingComponent {
            entity,
            component: name,
        })
    }

    /// The component `component` of `entity`, mutably. Raw access: field metadata is not
    /// enforced (use [`write_field`](Self::write_field)), but a read-only type is refused. The
    /// component counts as changed for `Changed<T>`.
    ///
    /// # Errors
    ///
    /// As [`reflect`](Self::reflect), and [`ReflectError::ReadOnly`].
    pub fn reflect_mut<'w>(
        &self,
        world: &'w mut World,
        entity: Entity,
        component: &str,
    ) -> Result<&'w mut dyn Reflect, ReflectError> {
        let (name, fns, info) = self.component(component)?;
        if info.is_read_only() {
            return Err(ReflectError::ReadOnly {
                path: String::new(),
            });
        }
        if !world.contains(entity) {
            return Err(ReflectError::NoSuchEntity { entity });
        }
        (fns.get_mut)(world, entity).ok_or(ReflectError::MissingComponent {
            entity,
            component: name,
        })
    }

    /// The field at `path` of the component `component` of `entity`, as a [`Value`] (the empty
    /// path reads the whole component).
    ///
    /// # Errors
    ///
    /// As [`reflect`](Self::reflect), and the path errors of
    /// [`ReflectPath`](crate::ReflectPath).
    pub fn read_field(
        &self,
        world: &World,
        entity: Entity,
        component: &str,
        path: &str,
    ) -> Result<Value, ReflectError> {
        let root = self.reflect(world, entity, component)?;
        walk(root, &FieldPath::parse(path)?).map(Reflect::to_value)
    }

    /// Writes `value` at `path` of the component `component` of `entity`, with the metadata
    /// enforced (read-only types and fields, ranges), and returns the previous value: an undo
    /// step is `(entity, component, path, old, new)`, undone by writing `old` back. Atomic: on
    /// an error the component is unchanged. Only a successful write marks the component
    /// changed.
    ///
    /// # Errors
    ///
    /// As [`reflect`](Self::reflect); [`ReflectError::ReadOnly`],
    /// [`ReflectError::OutOfRange`], the path errors and the errors of [`Reflect::apply`].
    pub fn write_field(
        &self,
        world: &mut World,
        entity: Entity,
        component: &str,
        path: &str,
        value: &Value,
    ) -> Result<Value, ReflectError> {
        let parsed = FieldPath::parse(path)?;
        // Validate against a shared borrow first, so a refused write does not mark the
        // component changed.
        {
            let root = self.reflect(world, entity, component)?;
            walk(root, &parsed)?;
        }
        let (_, fns, info) = self.component(component)?;
        if info.is_read_only() {
            return Err(ReflectError::ReadOnly {
                path: path.to_owned(),
            });
        }
        let root = (fns.get_mut)(world, entity).ok_or(ReflectError::MissingComponent {
            entity,
            component: info.name(),
        })?;
        let (target, meta) = walk_mut(root, &parsed)?;
        check_write(&meta, &parsed, value)?;
        apply_atomic(target, value)
    }

    /// Inserts the component `component`, built from `value`, into `entity`; returns the
    /// previous value if the entity had one (replaced).
    ///
    /// # Errors
    ///
    /// [`ReflectError::UnknownType`], [`ReflectError::NotAComponent`],
    /// [`ReflectError::ReadOnly`] (a read-only type such as `Parent`: use its commands),
    /// [`ReflectError::NoSuchEntity`], the errors of [`Reflect::from_value`],
    /// [`ReflectError::Ecs`].
    pub fn insert_component(
        &self,
        world: &mut World,
        entity: Entity,
        component: &str,
        value: &Value,
    ) -> Result<Option<Value>, ReflectError> {
        let (_, fns, info) = self.component(component)?;
        if info.is_read_only() {
            return Err(ReflectError::ReadOnly {
                path: String::new(),
            });
        }
        if !world.contains(entity) {
            return Err(ReflectError::NoSuchEntity { entity });
        }
        let previous = (fns.get)(world, entity).map(Reflect::to_value);
        (fns.insert)(world, entity, value)?;
        Ok(previous)
    }

    /// Removes the component `component` from `entity`; returns its value (`None` if the
    /// entity did not have it).
    ///
    /// # Errors
    ///
    /// As [`insert_component`](Self::insert_component).
    pub fn remove_component(
        &self,
        world: &mut World,
        entity: Entity,
        component: &str,
    ) -> Result<Option<Value>, ReflectError> {
        let (_, fns, info) = self.component(component)?;
        if info.is_read_only() {
            return Err(ReflectError::ReadOnly {
                path: String::new(),
            });
        }
        if !world.contains(entity) {
            return Err(ReflectError::NoSuchEntity { entity });
        }
        (fns.remove)(world, entity)
    }
}
