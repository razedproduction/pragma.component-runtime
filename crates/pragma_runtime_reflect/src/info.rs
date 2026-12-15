//! Type information: [`TypeInfo`], [`TypeKind`], [`FieldInfo`], [`VariantInfo`] and the
//! inspector metadata [`FieldMeta`].

use core::any::TypeId;
use core::fmt;

/// The primitive types, as the inspector shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PrimitiveKind {
    /// `bool`.
    Bool,
    /// `i8`.
    I8,
    /// `i16`.
    I16,
    /// `i32`.
    I32,
    /// `i64`.
    I64,
    /// `isize` (carried as 64 bits).
    Isize,
    /// `u8`.
    U8,
    /// `u16`.
    U16,
    /// `u32`.
    U32,
    /// `u64`.
    U64,
    /// `usize` (carried as 64 bits).
    Usize,
    /// `f32`.
    F32,
    /// `f64`.
    F64,
    /// `String` and string-like types (`Name`).
    String,
    /// `pragma_ecs::Entity`.
    Entity,
}

/// The shape of a type.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum TypeKind {
    /// A primitive: its value is one [`Value`](crate::Value) scalar.
    Primitive(PrimitiveKind),
    /// A struct (`tuple` for a tuple struct, whose fields are named `"0"`, `"1"`, …).
    Struct {
        /// The reflected fields in declaration order (skipped fields are absent).
        fields: &'static [FieldInfo],
        /// A tuple struct.
        tuple: bool,
    },
    /// An enum.
    Enum {
        /// The variants in declaration order.
        variants: &'static [VariantInfo],
    },
    /// `Vec<T>`.
    List {
        /// The element type.
        item: fn() -> TypeInfo,
    },
    /// `Option<T>`; the content of `Some` is the field `"0"`.
    Option {
        /// The content type.
        some: fn() -> TypeInfo,
    },
}

impl fmt::Debug for TypeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Primitive(p) => f.debug_tuple("Primitive").field(p).finish(),
            Self::Struct { fields, tuple } => f
                .debug_struct("Struct")
                .field("fields", fields)
                .field("tuple", tuple)
                .finish(),
            Self::Enum { variants } => f.debug_struct("Enum").field("variants", variants).finish(),
            Self::List { item } => f
                .debug_struct("List")
                .field("item", &item().name())
                .finish(),
            Self::Option { some } => f
                .debug_struct("Option")
                .field("some", &some().name())
                .finish(),
        }
    }
}

/// Everything reflection knows about a type: its stable name, version, shape and flags.
///
/// Built by [`Reflect::type_info`](crate::Reflect::type_info) (the derive macro writes it);
/// cheap to copy, the field and variant tables are `'static`.
///
/// ```
/// use pragma_runtime_reflect::{Reflect, TypeKind};
///
/// #[derive(Reflect)]
/// #[reflect(name = "game.Health", version = 2)]
/// struct Health {
///     #[reflect(min = 0, max = 100, step = 1)]
///     current: f32,
///     max: f32,
/// }
///
/// let info = Health::type_info();
/// assert_eq!(info.name(), "game.Health");
/// assert_eq!(info.version(), 2);
/// let names: Vec<_> = info.fields().iter().map(|f| f.name()).collect();
/// assert_eq!(names, ["current", "max"]);
/// assert_eq!(info.field("current").and_then(|f| f.meta().range()), Some((0.0, 100.0)));
/// assert!(matches!(info.kind(), TypeKind::Struct { tuple: false, .. }));
/// ```
#[derive(Debug, Clone, Copy)]
pub struct TypeInfo {
    name: &'static str,
    type_name: &'static str,
    type_id: TypeId,
    version: u32,
    read_only: bool,
    doc: Option<&'static str>,
    kind: TypeKind,
}

impl TypeInfo {
    /// The info of `T` under the stable `name`, version 1, writable, without documentation.
    #[must_use]
    pub fn new<T: 'static>(name: &'static str, kind: TypeKind) -> Self {
        Self {
            name,
            type_name: core::any::type_name::<T>(),
            type_id: TypeId::of::<T>(),
            version: 1,
            read_only: false,
            doc: None,
            kind,
        }
    }

    /// With a version (DECISIONS #23: scenes record it; migrations come with M4).
    #[must_use]
    pub const fn with_version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    /// Read-only: the registry refuses every write, insert and removal of the type (inspectors
    /// show it greyed out). For types only their own commands may change (`Parent`,
    /// `Children`) or that the runtime derives (`GlobalTransform`).
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// With documentation (the derive macro takes the type's first doc line).
    #[must_use]
    pub const fn with_doc(mut self, doc: &'static str) -> Self {
        self.doc = Some(doc);
        self
    }

    /// The stable name (`"pragma.Transform"`, `"math.Vec3"`, `"f32"`), the key in the registry
    /// and in scenes. `"Vec"` and `"Option"` for those containers (see [`kind`](Self::kind)).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The Rust type name (`core::any::type_name`), for diagnostics only: it is not stable.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// The `TypeId`.
    #[must_use]
    pub const fn type_id(&self) -> TypeId {
        self.type_id
    }

    /// The version (1 unless declared).
    #[must_use]
    pub const fn version(&self) -> u32 {
        self.version
    }

    /// Whether the type is read-only.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The documentation, if any.
    #[must_use]
    pub const fn doc(&self) -> Option<&'static str> {
        self.doc
    }

    /// The shape.
    #[must_use]
    pub const fn kind(&self) -> TypeKind {
        self.kind
    }

    /// The fields of a struct (empty for other kinds; for an enum see
    /// [`variants`](Self::variants)).
    #[must_use]
    pub const fn fields(&self) -> &'static [FieldInfo] {
        match self.kind {
            TypeKind::Struct { fields, .. } => fields,
            _ => &[],
        }
    }

    /// The field `name` of a struct.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&'static FieldInfo> {
        self.fields().iter().find(|f| f.name == name)
    }

    /// The variants of an enum (empty for other kinds).
    #[must_use]
    pub const fn variants(&self) -> &'static [VariantInfo] {
        match self.kind {
            TypeKind::Enum { variants } => variants,
            _ => &[],
        }
    }

    /// The variant `name` of an enum.
    #[must_use]
    pub fn variant(&self, name: &str) -> Option<&'static VariantInfo> {
        self.variants().iter().find(|v| v.name == name)
    }
}

/// A field of a struct or of an enum variant.
#[derive(Clone, Copy)]
pub struct FieldInfo {
    name: &'static str,
    ty: fn() -> TypeInfo,
    meta: FieldMeta,
}

impl fmt::Debug for FieldInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldInfo")
            .field("name", &self.name)
            .field("ty", &(self.ty)().name())
            .field("meta", &self.meta)
            .finish()
    }
}

impl FieldInfo {
    /// A field `name` of the type `ty` with the metadata `meta`.
    #[must_use]
    pub const fn new(name: &'static str, ty: fn() -> TypeInfo, meta: FieldMeta) -> Self {
        Self { name, ty, meta }
    }

    /// The name (`"0"`, `"1"`, … in a tuple struct or tuple variant).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The field's type.
    #[must_use]
    pub fn ty(&self) -> TypeInfo {
        (self.ty)()
    }

    /// The inspector metadata.
    #[must_use]
    pub const fn meta(&self) -> &FieldMeta {
        &self.meta
    }
}

/// A variant of an enum.
#[derive(Debug, Clone, Copy)]
pub struct VariantInfo {
    name: &'static str,
    fields: &'static [FieldInfo],
    tuple: bool,
}

impl VariantInfo {
    /// A variant `name` with `fields` (`tuple` for a tuple variant; a unit variant has none).
    #[must_use]
    pub const fn new(name: &'static str, fields: &'static [FieldInfo], tuple: bool) -> Self {
        Self {
            name,
            fields,
            tuple,
        }
    }

    /// The name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The fields in declaration order.
    #[must_use]
    pub const fn fields(&self) -> &'static [FieldInfo] {
        self.fields
    }

    /// A tuple variant (fields `"0"`, `"1"`, …).
    #[must_use]
    pub const fn is_tuple(&self) -> bool {
        self.tuple
    }

    /// The field `name`.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&'static FieldInfo> {
        self.fields.iter().find(|f| f.name == name)
    }
}

/// Inspector metadata of a field: a range and a step for numbers, hidden and read-only flags,
/// a unit, a label, a tooltip, a color hint.
///
/// A range and read-only are **enforced** by the path-based writes ([`set_path`], the
/// registry's `write_field`): the inspector's edits and undo go through them. Whole-value
/// [`Reflect::apply`](crate::Reflect::apply) (scene loading, restoring a snapshot) does not
/// check them. The others are hints for the UI. A range or a read-only flag on a field of a
/// `Vec` or an `Option` applies to its elements.
///
/// [`set_path`]: crate::ReflectPath::set_path
///
/// ```
/// use pragma_runtime_reflect::FieldMeta;
///
/// const SPEED: FieldMeta = FieldMeta::new().with_range(0.0, 20.0).with_step(0.5).with_unit("m/s");
/// assert_eq!(SPEED.range(), Some((0.0, 20.0)));
/// assert!(!SPEED.is_hidden());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FieldMeta {
    range: Option<(f64, f64)>,
    step: Option<f64>,
    hidden: bool,
    read_only: bool,
    color: bool,
    unit: Option<&'static str>,
    label: Option<&'static str>,
    tooltip: Option<&'static str>,
}

impl FieldMeta {
    /// No metadata.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            range: None,
            step: None,
            hidden: false,
            read_only: false,
            color: false,
            unit: None,
            label: None,
            tooltip: None,
        }
    }

    /// An inclusive range `min..=max` (enforced by path writes).
    #[must_use]
    pub const fn with_range(mut self, min: f64, max: f64) -> Self {
        self.range = Some((min, max));
        self
    }

    /// A step for drag and spin controls (a hint).
    #[must_use]
    pub const fn with_step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// Hidden from inspectors (still readable and writable by path).
    #[must_use]
    pub const fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }

    /// Read-only (enforced by path writes; shown, not editable).
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// The field is a color (a `Vec3` RGB or `Vec4` RGBA in linear space, components 0..=1):
    /// inspectors show a color picker.
    #[must_use]
    pub const fn color(mut self) -> Self {
        self.color = true;
        self
    }

    /// A unit shown next to the value (`"m"`, `"deg"`, `"s"`).
    #[must_use]
    pub const fn with_unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }

    /// A label instead of the field name.
    #[must_use]
    pub const fn with_label(mut self, label: &'static str) -> Self {
        self.label = Some(label);
        self
    }

    /// A tooltip (the derive macro takes the field's first doc line).
    #[must_use]
    pub const fn with_tooltip(mut self, tooltip: &'static str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    /// The range.
    #[must_use]
    pub const fn range(&self) -> Option<(f64, f64)> {
        self.range
    }

    /// The step.
    #[must_use]
    pub const fn step(&self) -> Option<f64> {
        self.step
    }

    /// Hidden.
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Read-only.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// A color.
    #[must_use]
    pub const fn is_color(&self) -> bool {
        self.color
    }

    /// The unit.
    #[must_use]
    pub const fn unit(&self) -> Option<&'static str> {
        self.unit
    }

    /// The label.
    #[must_use]
    pub const fn label(&self) -> Option<&'static str> {
        self.label
    }

    /// The tooltip.
    #[must_use]
    pub const fn tooltip(&self) -> Option<&'static str> {
        self.tooltip
    }
}
