//! The components of the hierarchy (DECISIONS #21, #47).

use std::slice;

use crate::core::pragma_ecs::Entity;
use crate::math::{self, Affine3, Mat4, Quat, Vec3};
use crate::reflect::Reflect;

/// The local transform of an entity: translation, rotation and scale relative to its parent (or
/// to the world for a root). Applied as scale, then rotation, then translation.
///
/// The one component gameplay, physics writebacks and the editor write. Its layout and
/// composition are `pragma_math`'s [`Transform`](crate::math::Transform) (`From` both ways).
///
/// ```
/// use pragma_runtime_transform::Transform;
/// use pragma_runtime_transform::math::{Quat, Vec3};
///
/// let t = Transform::from_xyz(1.0, 2.0, 3.0).with_scale(Vec3::splat(2.0));
/// assert_eq!(t.transform_point3(Vec3::ONE), Vec3::new(3.0, 4.0, 5.0));
/// assert_eq!(Transform::default(), Transform::IDENTITY);
/// let _ = Transform::from_rotation(Quat::from_rotation_y(0.5));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(name = "pragma.Transform")]
pub struct Transform {
    /// The translation, applied last.
    pub translation: Vec3,
    /// The rotation (unit length), applied after the scale.
    pub rotation: Quat,
    /// The scale along the local axes, applied first.
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// No translation, no rotation, a scale of one.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::IDENTITY.transform_point3(Vec3::X), Vec3::X);
    /// ```
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// A translation.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::from_translation(Vec3::Y).translation, Vec3::Y);
    /// ```
    #[must_use]
    pub const fn from_translation(translation: Vec3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }

    /// A translation by `(x, y, z)`.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::from_xyz(1.0, 2.0, 3.0).translation, Vec3::new(1.0, 2.0, 3.0));
    /// ```
    #[must_use]
    pub const fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self::from_translation(Vec3::new(x, y, z))
    }

    /// A rotation.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Quat;
    /// assert_eq!(Transform::from_rotation(Quat::IDENTITY), Transform::IDENTITY);
    /// ```
    #[must_use]
    pub const fn from_rotation(rotation: Quat) -> Self {
        Self {
            rotation,
            ..Self::IDENTITY
        }
    }

    /// A scale.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::from_scale(Vec3::splat(3.0)).scale, Vec3::splat(3.0));
    /// ```
    #[must_use]
    pub const fn from_scale(scale: Vec3) -> Self {
        Self {
            scale,
            ..Self::IDENTITY
        }
    }

    /// This transform with another translation.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::IDENTITY.with_translation(Vec3::Z).translation, Vec3::Z);
    /// ```
    #[must_use]
    pub const fn with_translation(self, translation: Vec3) -> Self {
        Self {
            translation,
            ..self
        }
    }

    /// This transform with another rotation.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Quat;
    /// let r = Quat::from_rotation_x(1.0);
    /// assert_eq!(Transform::IDENTITY.with_rotation(r).rotation, r);
    /// ```
    #[must_use]
    pub const fn with_rotation(self, rotation: Quat) -> Self {
        Self { rotation, ..self }
    }

    /// This transform with another scale.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::IDENTITY.with_scale(Vec3::splat(2.0)).scale, Vec3::splat(2.0));
    /// ```
    #[must_use]
    pub const fn with_scale(self, scale: Vec3) -> Self {
        Self { scale, ..self }
    }

    /// The `pragma_math` transform with the same values.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// assert_eq!(Transform::IDENTITY.to_math(), pragma_runtime_transform::math::Transform::IDENTITY);
    /// ```
    #[must_use]
    pub const fn to_math(self) -> math::Transform {
        math::Transform {
            translation: self.translation,
            rotation: self.rotation,
            scale: self.scale,
        }
    }

    /// The exact affine form (`pragma_math`'s `Transform::to_affine`): what propagation
    /// composes.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::{Affine3, Vec3};
    /// assert_eq!(Transform::from_translation(Vec3::X).to_affine(), Affine3::from_translation(Vec3::X));
    /// ```
    #[must_use]
    pub fn to_affine(self) -> Affine3 {
        self.to_math().to_affine()
    }

    /// Transforms a point from this transform's space into its parent's.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::from_xyz(0.0, 1.0, 0.0).transform_point3(Vec3::X), Vec3::new(1.0, 1.0, 0.0));
    /// ```
    #[must_use]
    pub fn transform_point3(self, point: Vec3) -> Vec3 {
        self.to_math().transform_point3(point)
    }

    /// Transforms a direction (no translation) from this transform's space into its parent's.
    ///
    /// ```
    /// use pragma_runtime_transform::Transform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(Transform::from_xyz(5.0, 0.0, 0.0).transform_vector3(Vec3::Y), Vec3::Y);
    /// ```
    #[must_use]
    pub fn transform_vector3(self, vector: Vec3) -> Vec3 {
        self.to_math().transform_vector3(vector)
    }
}

impl From<math::Transform> for Transform {
    fn from(t: math::Transform) -> Self {
        Self {
            translation: t.translation,
            rotation: t.rotation,
            scale: t.scale,
        }
    }
}

impl From<Transform> for math::Transform {
    fn from(t: Transform) -> Self {
        t.to_math()
    }
}

/// The world transform of an entity, derived by propagation: the parent's `GlobalTransform`
/// times the entity's [`Transform`] (DECISIONS #21). Written only by the propagation step;
/// systems read it (rendering, audio, physics queries).
///
/// Propagation inserts it on every entity with a `Transform` that lacks one, so spawning a
/// `Transform` is enough.
///
/// ```
/// use pragma_runtime_transform::{GlobalTransform, Transform};
/// use pragma_runtime_transform::math::Vec3;
///
/// let parent = GlobalTransform::from(Transform::from_xyz(1.0, 0.0, 0.0).to_affine());
/// let child = parent.mul_transform(Transform::from_xyz(0.0, 2.0, 0.0));
/// assert_eq!(child.translation(), Vec3::new(1.0, 2.0, 0.0));
/// assert_eq!(GlobalTransform::default(), GlobalTransform::IDENTITY);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(name = "pragma.GlobalTransform", read_only)]
pub struct GlobalTransform(Affine3);

impl Default for GlobalTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl GlobalTransform {
    /// The world origin.
    ///
    /// ```
    /// use pragma_runtime_transform::GlobalTransform;
    /// use pragma_runtime_transform::math::Vec3;
    /// assert_eq!(GlobalTransform::IDENTITY.translation(), Vec3::ZERO);
    /// ```
    pub const IDENTITY: Self = Self(Affine3::IDENTITY);

    /// A world transform from an affine transform.
    ///
    /// ```
    /// use pragma_runtime_transform::GlobalTransform;
    /// use pragma_runtime_transform::math::{Affine3, Vec3};
    /// let g = GlobalTransform::from_affine(Affine3::from_translation(Vec3::Z));
    /// assert_eq!(g.translation(), Vec3::Z);
    /// ```
    #[must_use]
    pub const fn from_affine(affine: Affine3) -> Self {
        Self(affine)
    }

    /// The affine transform from the entity's space into the world.
    ///
    /// ```
    /// use pragma_runtime_transform::GlobalTransform;
    /// use pragma_runtime_transform::math::Affine3;
    /// assert_eq!(GlobalTransform::IDENTITY.affine(), Affine3::IDENTITY);
    /// ```
    #[must_use]
    pub const fn affine(&self) -> Affine3 {
        self.0
    }

    /// The position in the world.
    ///
    /// ```
    /// use pragma_runtime_transform::{GlobalTransform, Transform};
    /// let g = GlobalTransform::IDENTITY.mul_transform(Transform::from_xyz(1.0, 2.0, 3.0));
    /// assert_eq!(g.translation().to_array(), [1.0, 2.0, 3.0]);
    /// ```
    #[must_use]
    pub const fn translation(&self) -> Vec3 {
        self.0.translation
    }

    /// The world transform of a child with the local transform `local`: `self * local`.
    ///
    /// ```
    /// use pragma_runtime_transform::{GlobalTransform, Transform};
    /// use pragma_runtime_transform::math::Vec3;
    /// let parent = GlobalTransform::IDENTITY.mul_transform(Transform::from_scale(Vec3::splat(2.0)));
    /// let child = parent.mul_transform(Transform::from_xyz(1.0, 0.0, 0.0));
    /// assert_eq!(child.translation(), Vec3::new(2.0, 0.0, 0.0));
    /// ```
    #[must_use]
    pub fn mul_transform(&self, local: Transform) -> Self {
        Self(self.0.mul_affine(local.to_affine()))
    }

    /// Transforms a point from the entity's space into the world.
    ///
    /// ```
    /// use pragma_runtime_transform::{GlobalTransform, Transform};
    /// use pragma_runtime_transform::math::Vec3;
    /// let g = GlobalTransform::IDENTITY.mul_transform(Transform::from_xyz(0.0, 0.0, 1.0));
    /// assert_eq!(g.transform_point3(Vec3::X), Vec3::new(1.0, 0.0, 1.0));
    /// ```
    #[must_use]
    pub fn transform_point3(&self, point: Vec3) -> Vec3 {
        self.0.transform_point3(point)
    }

    /// Transforms a direction (no translation) from the entity's space into the world.
    ///
    /// ```
    /// use pragma_runtime_transform::{GlobalTransform, Transform};
    /// use pragma_runtime_transform::math::Vec3;
    /// let g = GlobalTransform::IDENTITY.mul_transform(Transform::from_xyz(0.0, 0.0, 1.0));
    /// assert_eq!(g.transform_vector3(Vec3::X), Vec3::X);
    /// ```
    #[must_use]
    pub fn transform_vector3(&self, vector: Vec3) -> Vec3 {
        self.0.transform_vector3(vector)
    }

    /// The 4×4 matrix, for GPU upload.
    ///
    /// ```
    /// use pragma_runtime_transform::GlobalTransform;
    /// use pragma_runtime_transform::math::Mat4;
    /// assert_eq!(GlobalTransform::IDENTITY.to_mat4(), Mat4::IDENTITY);
    /// ```
    #[must_use]
    pub fn to_mat4(&self) -> Mat4 {
        self.0.to_mat4()
    }

    /// Scale, rotation and translation, or `None` if the transform has a shear or is singular
    /// (`pragma_math`'s `Transform::try_from_affine`).
    ///
    /// ```
    /// use pragma_runtime_transform::{GlobalTransform, Transform};
    /// let t = Transform::from_xyz(1.0, 2.0, 3.0);
    /// assert_eq!(GlobalTransform::IDENTITY.mul_transform(t).to_transform(), Some(t));
    /// ```
    #[must_use]
    pub fn to_transform(&self) -> Option<Transform> {
        math::Transform::try_from_affine(self.0).map(Transform::from)
    }
}

impl From<Affine3> for GlobalTransform {
    fn from(affine: Affine3) -> Self {
        Self(affine)
    }
}

impl From<GlobalTransform> for Affine3 {
    fn from(global: GlobalTransform) -> Self {
        global.0
    }
}

/// The parent of an entity in the hierarchy.
///
/// It has no public constructor: it is set only by the hierarchy commands
/// ([`set_parent`](crate::set_parent), [`HierarchyCommand`](crate::HierarchyCommand)), which
/// reject cycles and depths over the limit, so a hierarchy cannot be corrupted by inserting it
/// directly (DECISIONS #21).
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{Parent, set_parent};
///
/// let mut world = World::new();
/// let (parent, child) = (world.spawn()?, world.spawn()?);
/// set_parent(&mut world, child, parent)?;
/// assert_eq!(world.get::<Parent>(child).map(Parent::get), Some(parent));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(name = "pragma.Parent", read_only)]
pub struct Parent(pub(crate) Entity);

impl Parent {
    /// The parent entity.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Parent, set_parent};
    /// # let mut world = World::new();
    /// # let (parent, child) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, child, parent)?;
    /// assert_eq!(world.get::<Parent>(child).unwrap().get(), parent);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn get(&self) -> Entity {
        self.0
    }
}

/// The children of an entity, in the order they were attached (`set_parent`).
///
/// It has no public constructor; the hierarchy commands keep it equal to the set of entities
/// whose [`Parent`] names this entity (DECISIONS #21).
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{Children, set_parent};
///
/// let mut world = World::new();
/// let root = world.spawn()?;
/// let (a, b) = (world.spawn()?, world.spawn()?);
/// set_parent(&mut world, a, root)?;
/// set_parent(&mut world, b, root)?;
/// let children = world.get::<Children>(root).ok_or("no children")?;
/// assert_eq!(children.as_slice(), [a, b]);
/// assert!(children.contains(b));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Reflect)]
#[reflect(name = "pragma.Children", read_only)]
pub struct Children(pub(crate) Vec<Entity>);

impl Children {
    /// The children, in attachment order.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Children, set_parent};
    /// # let mut world = World::new();
    /// # let (root, a) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, a, root)?;
    /// assert_eq!(world.get::<Children>(root).map(Children::as_slice), Some(&[a][..]));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn as_slice(&self) -> &[Entity] {
        &self.0
    }

    /// Iterates the children in attachment order.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Children, set_parent};
    /// # let mut world = World::new();
    /// # let (root, a) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, a, root)?;
    /// assert_eq!(world.get::<Children>(root).map(|c| c.iter().count()), Some(1));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn iter(&self) -> slice::Iter<'_, Entity> {
        self.0.iter()
    }

    /// The number of children.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Children, set_parent};
    /// # let mut world = World::new();
    /// # let (root, a) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, a, root)?;
    /// assert_eq!(world.get::<Children>(root).map(Children::len), Some(1));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no children (the list stays after the last child leaves).
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Children, remove_parent, set_parent};
    /// # let mut world = World::new();
    /// # let (root, a) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, a, root)?;
    /// remove_parent(&mut world, a)?;
    /// assert_eq!(world.get::<Children>(root).map(Children::is_empty), Some(true));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `entity` is a child.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// # use pragma_runtime_transform::{Children, set_parent};
    /// # let mut world = World::new();
    /// # let (root, a) = (world.spawn()?, world.spawn()?);
    /// set_parent(&mut world, a, root)?;
    /// assert_eq!(world.get::<Children>(root).map(|c| c.contains(a)), Some(true));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn contains(&self, entity: Entity) -> bool {
        self.0.contains(&entity)
    }
}

impl<'a> IntoIterator for &'a Children {
    type Item = &'a Entity;
    type IntoIter = slice::Iter<'a, Entity>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}
