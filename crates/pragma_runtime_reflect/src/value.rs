//! [`Value`]: a reflected value as plain data.

use pragma_runtime_core::pragma_ecs::Entity;

use crate::ReflectError;

/// A reflected value as plain data, independent of the Rust type it came from: what the
/// inspector edits, what an undo step stores (the old and the new value of a field), what scenes
/// will encode (E4).
///
/// Signed integers are carried as [`I64`](Self::I64), unsigned ones as [`U64`](Self::U64);
/// the type info says which Rust type a field has. Tuple structs and tuple variants name their
/// fields `"0"`, `"1"`, ….
///
/// ```
/// use pragma_runtime_reflect::Value;
///
/// let v = Value::Struct(vec![("x".into(), Value::F32(1.0)), ("y".into(), Value::F32(2.0))]);
/// assert_eq!(v.field("y"), Some(&Value::F32(2.0)));
/// assert_eq!(v.kind(), "struct");
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// `bool`.
    Bool(bool),
    /// Any signed integer (`i8` … `i64`, `isize`).
    I64(i64),
    /// Any unsigned integer (`u8` … `u64`, `usize`).
    U64(u64),
    /// `f32`.
    F32(f32),
    /// `f64`.
    F64(f64),
    /// `String`, `Name`.
    String(String),
    /// An entity reference.
    Entity(Entity),
    /// A struct or tuple struct: its fields in declaration order.
    Struct(Vec<(String, Value)>),
    /// An enum: the variant and its fields in declaration order (empty for a unit variant).
    Enum {
        /// The variant's name.
        variant: String,
        /// The variant's fields.
        fields: Vec<(String, Value)>,
    },
    /// A `Vec<T>`.
    List(Vec<Value>),
    /// An `Option<T>`.
    Option(Option<Box<Value>>),
}

impl Value {
    /// The shape of the value, as named in [`ReflectError::TypeMismatch`].
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::I64(_) => "signed integer",
            Self::U64(_) => "unsigned integer",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
            Self::String(_) => "string",
            Self::Entity(_) => "entity",
            Self::Struct(_) => "struct",
            Self::Enum { .. } => "enum",
            Self::List(_) => "list",
            Self::Option(_) => "option",
        }
    }

    /// The field `name` of a struct or enum value.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Value> {
        match self {
            Self::Struct(fields) | Self::Enum { fields, .. } => {
                fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
            }
            _ => None,
        }
    }

    /// The value at the field path `path` (`a.b[2].c`; the empty path is the value itself).
    ///
    /// # Errors
    ///
    /// [`ReflectError::InvalidPath`], [`ReflectError::NoSuchField`].
    pub fn path_mut(&mut self, path: &str) -> Result<&mut Value, ReflectError> {
        let parsed = crate::FieldPath::parse(path)?;
        let mut current = self;
        let mut walked = String::new();
        for segment in parsed.segments() {
            let missing = |walked: &str, seg: String| ReflectError::NoSuchField {
                path: walked.to_owned(),
                segment: seg,
            };
            current = match *segment {
                crate::Segment::Field(name) => {
                    if !walked.is_empty() {
                        walked.push('.');
                    }
                    walked.push_str(name);
                    match current {
                        Self::Struct(fields) | Self::Enum { fields, .. } => {
                            fields.iter_mut().find(|(n, _)| n == name).map(|(_, v)| v)
                        }
                        Self::Option(Some(inner)) if name == "0" => Some(&mut **inner),
                        _ => None,
                    }
                    .ok_or_else(|| missing(&walked, name.to_owned()))?
                }
                crate::Segment::Index(index) => {
                    walked.push_str(&format!("[{index}]"));
                    match current {
                        Self::List(items) => items.get_mut(index),
                        _ => None,
                    }
                    .ok_or_else(|| missing(&walked, index.to_string()))?
                }
            };
        }
        Ok(current)
    }

    /// The value as `f64` if it is a number (integers may round above 2^53).
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::I64(v) => Some(v as f64),
            Self::U64(v) => Some(v as f64),
            Self::F32(v) => Some(f64::from(v)),
            Self::F64(v) => Some(v),
            _ => None,
        }
    }

    /// A unit enum value (`Value::Enum { variant, fields: [] }`).
    #[must_use]
    pub fn unit_variant(variant: impl Into<String>) -> Self {
        Self::Enum {
            variant: variant.into(),
            fields: Vec::new(),
        }
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Self::F32(v)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Self::F64(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Self::I64(v)
    }
}
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Self::U64(v)
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Self::String(v.to_owned())
    }
}
impl From<Entity> for Value {
    fn from(v: Entity) -> Self {
        Self::Entity(v)
    }
}

pub(crate) fn mismatch(expected: &'static str, found: &Value) -> ReflectError {
    ReflectError::TypeMismatch {
        expected,
        found: found.kind(),
    }
}

/// The fields of a struct value; for the derive macro.
#[doc(hidden)]
pub fn expect_struct<'v>(
    value: &'v Value,
    expected: &'static str,
) -> Result<&'v [(String, Value)], ReflectError> {
    match value {
        Value::Struct(fields) => Ok(fields),
        other => Err(mismatch(expected, other)),
    }
}

/// The variant and fields of an enum value; for the derive macro.
#[doc(hidden)]
#[allow(clippy::type_complexity)]
pub fn expect_enum<'v>(
    value: &'v Value,
    expected: &'static str,
) -> Result<(&'v str, &'v [(String, Value)]), ReflectError> {
    match value {
        Value::Enum { variant, fields } => Ok((variant, fields)),
        other => Err(mismatch(expected, other)),
    }
}

/// The field `name` of `fields`, or [`ReflectError::MissingField`]; for the derive macro.
#[doc(hidden)]
pub fn require_field<'v>(
    fields: &'v [(String, Value)],
    ty: &'static str,
    field: &'static str,
) -> Result<&'v Value, ReflectError> {
    fields
        .iter()
        .find(|(n, _)| n == field)
        .map(|(_, v)| v)
        .ok_or(ReflectError::MissingField { ty, field })
}

/// [`ReflectError::NoSuchField`] for a struct or enum value's unknown field; for the derive macro.
#[doc(hidden)]
#[must_use]
pub fn unknown_field(name: &str) -> ReflectError {
    ReflectError::NoSuchField {
        path: name.to_owned(),
        segment: name.to_owned(),
    }
}

/// [`ReflectError::UnknownVariant`]; for the derive macro.
#[doc(hidden)]
#[must_use]
pub fn unknown_variant(ty: &'static str, variant: &str) -> ReflectError {
    ReflectError::UnknownVariant {
        ty,
        variant: variant.to_owned(),
    }
}
