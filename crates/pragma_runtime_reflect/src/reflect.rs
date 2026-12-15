//! The [`Reflect`] trait and field paths ([`ReflectPath`], [`FieldPath`]).

use core::any::Any;

use crate::info::{FieldMeta, TypeInfo, TypeKind};
use crate::{ReflectError, Value};

/// A type whose fields can be enumerated, read and written by name at run time, converted to
/// and from [`Value`], and registered in the [`TypeRegistry`](crate::TypeRegistry).
///
/// Implement it with `#[derive(Reflect)]` (structs, tuple structs, enums; see the crate
/// documentation for the attributes). The crate implements it for the primitives, `String`,
/// `Entity`, `Vec<T>`, `Option<T>`, `Name` and the `pragma_math` types the engine stores.
///
/// Navigation: a struct has [`field`](Self::field)s by name (`"0"`, `"1"` in a tuple struct); an
/// enum has the fields of its current [`variant`](Self::variant); an `Option` has `"0"` when it
/// is `Some`; a `Vec` has [`element`](Self::element)s. Paths over these are in [`ReflectPath`].
pub trait Reflect: Any + Send + Sync {
    /// The type's information (stable name, version, fields, metadata).
    fn type_info() -> TypeInfo
    where
        Self: Sized;

    /// [`type_info`](Self::type_info) through a trait object.
    fn info(&self) -> TypeInfo;

    /// `self` as `&dyn Any`, for downcasting.
    fn as_any(&self) -> &dyn Any;

    /// `self` as `&mut dyn Any`, for downcasting.
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// `self` as `&dyn Reflect`.
    fn as_reflect(&self) -> &dyn Reflect;

    /// `self` as `&mut dyn Reflect`.
    fn as_reflect_mut(&mut self) -> &mut dyn Reflect;

    /// The value as plain data.
    fn to_value(&self) -> Value;

    /// Writes `value` into `self`. A struct value may name a subset of the fields (the rest is
    /// kept); an enum value of another variant replaces the whole value and needs every field of
    /// that variant; a list value replaces the list. Metadata (ranges, read-only) is **not**
    /// checked here: this is the whole-value write of scenes and snapshots.
    ///
    /// # Errors
    ///
    /// [`ReflectError::TypeMismatch`], [`ReflectError::NoSuchField`],
    /// [`ReflectError::MissingField`], [`ReflectError::UnknownVariant`]. On an error `self` may
    /// be partly written; [`ReflectPath::set_path`] restores it.
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError>;

    /// Builds a value of the type from `value` (every field must be present; skipped fields
    /// take their `Default`).
    ///
    /// # Errors
    ///
    /// As [`apply`](Self::apply).
    fn from_value(value: &Value) -> Result<Self, ReflectError>
    where
        Self: Sized;

    /// The field `name` of a struct, of the current variant of an enum, or `"0"` of a `Some`.
    fn field(&self, name: &str) -> Option<&dyn Reflect> {
        let _ = name;
        None
    }

    /// The field `name`, mutably.
    fn field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
        let _ = name;
        None
    }

    /// The element `index` of a list.
    fn element(&self, index: usize) -> Option<&dyn Reflect> {
        let _ = index;
        None
    }

    /// The element `index` of a list, mutably.
    fn element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        let _ = index;
        None
    }

    /// The number of elements of a list (`None` for other kinds).
    fn element_count(&self) -> Option<usize> {
        None
    }

    /// The current variant of an enum (`"None"` / `"Some"` for an `Option`).
    fn variant(&self) -> Option<&'static str> {
        None
    }
}

impl dyn Reflect {
    /// Whether the value is a `T`.
    #[must_use]
    pub fn is<T: Reflect>(&self) -> bool {
        self.as_any().is::<T>()
    }

    /// The value as a `T`.
    #[must_use]
    pub fn downcast_ref<T: Reflect>(&self) -> Option<&T> {
        self.as_any().downcast_ref::<T>()
    }

    /// The value as a mutable `T`.
    #[must_use]
    pub fn downcast_mut<T: Reflect>(&mut self) -> Option<&mut T> {
        self.as_any_mut().downcast_mut::<T>()
    }
}

impl core::fmt::Debug for dyn Reflect {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}({:?})", self.info().name(), self.to_value())
    }
}

/// One segment of a [`FieldPath`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment<'a> {
    /// A field by name: `translation`, `0`.
    Field(&'a str),
    /// A list element: `[3]`.
    Index(usize),
}

/// A parsed field path: fields separated by `.`, list elements in brackets.
///
/// `translation.x`, `items[2].hp`, `0` (a tuple field, or the content of `Some`), `[1]` (an
/// element of a list at the root), the empty path (the whole value).
///
/// ```
/// use pragma_runtime_reflect::{FieldPath, Segment};
///
/// let path = FieldPath::parse("items[2].hp")?;
/// assert_eq!(path.segments(), [Segment::Field("items"), Segment::Index(2), Segment::Field("hp")]);
/// assert!(FieldPath::parse("a..b").is_err());
/// # Ok::<(), pragma_runtime_reflect::ReflectError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath<'a> {
    text: &'a str,
    segments: Vec<Segment<'a>>,
}

impl<'a> FieldPath<'a> {
    /// Parses `text`.
    ///
    /// # Errors
    ///
    /// [`ReflectError::InvalidPath`] for an empty field (`a..b`, `.a`, `a.`), an unclosed or
    /// empty bracket, or an index that is not a number.
    pub fn parse(text: &'a str) -> Result<Self, ReflectError> {
        let invalid = |reason| ReflectError::InvalidPath {
            path: text.to_owned(),
            reason,
        };
        let mut segments = Vec::new();
        let mut rest = text;
        let mut expect_field = true; // at the start or after `.`
        let mut first = true;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix('[') {
                let close = after.find(']').ok_or_else(|| invalid("unclosed `[`"))?;
                let (digits, tail) = after.split_at(close);
                let index = digits
                    .parse::<usize>()
                    .map_err(|_| invalid("an index must be a number"))?;
                segments.push(Segment::Index(index));
                rest = tail.get(1..).unwrap_or("");
                expect_field = false;
                first = false;
                continue;
            }
            if let Some(after) = rest.strip_prefix('.') {
                if expect_field {
                    return Err(invalid("empty field name"));
                }
                rest = after;
                expect_field = true;
                if rest.is_empty() {
                    return Err(invalid("empty field name"));
                }
                continue;
            }
            if !expect_field && !first {
                return Err(invalid("a field must follow `.`"));
            }
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            let (name, tail) = rest.split_at(end);
            if name.is_empty() || name.contains(']') || name.contains(char::is_whitespace) {
                return Err(invalid("invalid field name"));
            }
            segments.push(Segment::Field(name));
            rest = tail;
            expect_field = false;
            first = false;
        }
        Ok(Self { text, segments })
    }

    /// The text it was parsed from.
    #[must_use]
    pub fn as_str(&self) -> &'a str {
        self.text
    }

    /// The segments.
    #[must_use]
    pub fn segments(&self) -> &[Segment<'a>] {
        &self.segments
    }
}

fn no_such(path: &FieldPath<'_>, segment: Segment<'_>) -> ReflectError {
    ReflectError::NoSuchField {
        path: path.text.to_owned(),
        segment: match segment {
            Segment::Field(name) => name.to_owned(),
            Segment::Index(i) => format!("[{i}]"),
        },
    }
}

/// The metadata that governs a field reached from `parent` through `segment`.
fn step_meta(parent: &dyn Reflect, segment: Segment<'_>, inherited: FieldMeta) -> FieldMeta {
    let info = parent.info();
    let declared = match (segment, info.kind()) {
        (Segment::Field(name), TypeKind::Struct { .. }) => info.field(name).map(|f| *f.meta()),
        (Segment::Field(name), TypeKind::Enum { .. }) => parent
            .variant()
            .and_then(|v| info.variant(v))
            .and_then(|v| v.field(name))
            .map(|f| *f.meta()),
        _ => None,
    };
    match declared {
        None => inherited,
        Some(mut meta) => {
            if meta.range().is_none()
                && let Some((min, max)) = inherited.range()
            {
                meta = meta.with_range(min, max);
            }
            if inherited.is_read_only() {
                meta = meta.read_only();
            }
            meta
        }
    }
}

pub(crate) fn walk<'r>(
    root: &'r dyn Reflect,
    path: &FieldPath<'_>,
) -> Result<&'r dyn Reflect, ReflectError> {
    let mut current = root;
    for &segment in path.segments() {
        let next = match segment {
            Segment::Field(name) => current.field(name),
            Segment::Index(index) => current.element(index),
        };
        current = next.ok_or_else(|| no_such(path, segment))?;
    }
    Ok(current)
}

/// Walks `path` mutably and returns the target with the metadata that governs it.
pub(crate) fn walk_mut<'r>(
    root: &'r mut dyn Reflect,
    path: &FieldPath<'_>,
) -> Result<(&'r mut dyn Reflect, FieldMeta), ReflectError> {
    let mut meta = if root.info().is_read_only() {
        FieldMeta::new().read_only()
    } else {
        FieldMeta::new()
    };
    let mut current = root;
    for &segment in path.segments() {
        meta = step_meta(current, segment, meta);
        let next = match segment {
            Segment::Field(name) => current.field_mut(name),
            Segment::Index(index) => current.element_mut(index),
        };
        current = next.ok_or_else(|| no_such(path, segment))?;
    }
    Ok((current, meta))
}

/// Checks `meta` for a write of `value` at `path`.
pub(crate) fn check_write(
    meta: &FieldMeta,
    path: &FieldPath<'_>,
    value: &Value,
) -> Result<(), ReflectError> {
    if meta.is_read_only() {
        return Err(ReflectError::ReadOnly {
            path: path.text.to_owned(),
        });
    }
    if let (Some((min, max)), Some(number)) = (meta.range(), value.as_f64())
        && !(min..=max).contains(&number)
    {
        return Err(ReflectError::OutOfRange {
            path: path.text.to_owned(),
            value: number,
            min,
            max,
        });
    }
    Ok(())
}

/// Applies `value` to `target`; on an error, restores the previous value. Returns the previous
/// value.
pub(crate) fn apply_atomic(target: &mut dyn Reflect, value: &Value) -> Result<Value, ReflectError> {
    let old = target.to_value();
    if let Err(error) = target.apply(value) {
        // `old` came from this very value, so applying it back succeeds; if it did not, the
        // first error is still the one to report.
        let _ = target.apply(&old);
        return Err(error);
    }
    Ok(old)
}

fn set_path_dyn(root: &mut dyn Reflect, path: &str, value: &Value) -> Result<Value, ReflectError> {
    let path = FieldPath::parse(path)?;
    let (target, meta) = walk_mut(root, &path)?;
    check_write(&meta, &path, value)?;
    apply_atomic(target, value)
}

fn mismatch_typed<T: 'static>(found: &dyn Reflect) -> ReflectError {
    ReflectError::TypeMismatch {
        expected: core::any::type_name::<T>(),
        found: found.info().name(),
    }
}

/// Field access by path, for every [`Reflect`] type and for `dyn Reflect`.
///
/// ```
/// use pragma_runtime_reflect::{Reflect, ReflectPath, Value};
///
/// #[derive(Reflect)]
/// struct Item {
///     #[reflect(min = 0, max = 99)]
///     count: u32,
/// }
///
/// #[derive(Reflect)]
/// struct Inventory {
///     items: Vec<Item>,
///     owner: Option<String>,
/// }
///
/// let mut inv = Inventory { items: vec![Item { count: 3 }], owner: None };
/// // Typed access.
/// assert_eq!(*inv.path::<u32>("items[0].count")?, 3);
/// // Dynamic access: the old value comes back (an undo step).
/// let old = inv.set_path("items[0].count", &Value::U64(7))?;
/// assert_eq!(old, Value::U64(3));
/// assert_eq!(inv.get_path("items[0].count")?, Value::U64(7));
/// // The declared range is enforced.
/// assert!(inv.set_path("items[0].count", &Value::U64(100)).is_err());
/// // Options: `0` is the content of `Some`.
/// inv.set_path("owner", &Value::Option(Some(Box::new(Value::from("ann")))))?;
/// assert_eq!(inv.path::<String>("owner.0")?, "ann");
/// # Ok::<(), pragma_runtime_reflect::ReflectError>(())
/// ```
pub trait ReflectPath {
    /// The value at `path` as `dyn Reflect`.
    ///
    /// # Errors
    ///
    /// [`ReflectError::InvalidPath`], [`ReflectError::NoSuchField`].
    fn reflect_path(&self, path: &str) -> Result<&dyn Reflect, ReflectError>;

    /// The value at `path` as `&mut dyn Reflect`. Raw access: metadata (read-only, ranges) is
    /// not enforced; inspectors write through [`set_path`](Self::set_path).
    ///
    /// # Errors
    ///
    /// As [`reflect_path`](Self::reflect_path).
    fn reflect_path_mut(&mut self, path: &str) -> Result<&mut dyn Reflect, ReflectError>;

    /// The value at `path` as a `T` (typed access).
    ///
    /// # Errors
    ///
    /// As [`reflect_path`](Self::reflect_path), and [`ReflectError::TypeMismatch`].
    fn path<T: Reflect>(&self, path: &str) -> Result<&T, ReflectError> {
        let target = self.reflect_path(path)?;
        target
            .downcast_ref::<T>()
            .ok_or_else(|| mismatch_typed::<T>(target))
    }

    /// The value at `path` as a mutable `T` (raw, like [`reflect_path_mut`](Self::reflect_path_mut)).
    ///
    /// # Errors
    ///
    /// As [`path`](Self::path).
    fn path_mut<T: Reflect>(&mut self, path: &str) -> Result<&mut T, ReflectError> {
        let target = self.reflect_path_mut(path)?;
        let found = target.info().name();
        target
            .downcast_mut::<T>()
            .ok_or(ReflectError::TypeMismatch {
                expected: core::any::type_name::<T>(),
                found,
            })
    }

    /// The value at `path` as a [`Value`].
    ///
    /// # Errors
    ///
    /// As [`reflect_path`](Self::reflect_path).
    fn get_path(&self, path: &str) -> Result<Value, ReflectError> {
        self.reflect_path(path).map(Reflect::to_value)
    }

    /// Writes `value` at `path` with the metadata enforced, and returns the previous value
    /// (what an undo step records). Atomic: on an error nothing changes.
    ///
    /// # Errors
    ///
    /// As [`reflect_path`](Self::reflect_path); [`ReflectError::ReadOnly`] (a read-only field
    /// on the path or a read-only type), [`ReflectError::OutOfRange`], and the errors of
    /// [`Reflect::apply`].
    fn set_path(&mut self, path: &str, value: &Value) -> Result<Value, ReflectError>;
}

impl ReflectPath for dyn Reflect {
    fn reflect_path(&self, path: &str) -> Result<&dyn Reflect, ReflectError> {
        walk(self, &FieldPath::parse(path)?)
    }
    fn reflect_path_mut(&mut self, path: &str) -> Result<&mut dyn Reflect, ReflectError> {
        walk_mut(self, &FieldPath::parse(path)?).map(|(target, _)| target)
    }
    fn set_path(&mut self, path: &str, value: &Value) -> Result<Value, ReflectError> {
        set_path_dyn(self, path, value)
    }
}

impl<T: Reflect> ReflectPath for T {
    fn reflect_path(&self, path: &str) -> Result<&dyn Reflect, ReflectError> {
        walk(self.as_reflect(), &FieldPath::parse(path)?)
    }
    fn reflect_path_mut(&mut self, path: &str) -> Result<&mut dyn Reflect, ReflectError> {
        walk_mut(self.as_reflect_mut(), &FieldPath::parse(path)?).map(|(target, _)| target)
    }
    fn set_path(&mut self, path: &str, value: &Value) -> Result<Value, ReflectError> {
        set_path_dyn(self.as_reflect_mut(), path, value)
    }
}
