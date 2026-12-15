//! [`Reflect`] for the primitives, `String`, `Entity`, `Vec<T>`, `Option<T>`, `Name` and the
//! `pragma_math` types.

use core::any::Any;

use pragma_math::{
    Affine3, DVec2, DVec3, DVec4, IVec2, IVec3, IVec4, Mat3, Quat, UVec2, UVec3, UVec4, Vec2, Vec3,
    Vec4,
};
use pragma_runtime_core::Name;
use pragma_runtime_core::pragma_ecs::Entity;

use crate::info::{FieldInfo, FieldMeta, PrimitiveKind, TypeInfo, TypeKind};
use crate::value::{expect_struct, mismatch, unknown_field};
use crate::{Reflect, ReflectError, Value};

/// The `Any` and `Reflect` casts every implementation repeats.
macro_rules! casts {
    () => {
        fn info(&self) -> TypeInfo {
            <Self as Reflect>::type_info()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn as_reflect(&self) -> &dyn Reflect {
            self
        }
        fn as_reflect_mut(&mut self) -> &mut dyn Reflect {
            self
        }
    };
}

macro_rules! signed {
    ($($t:ty => $kind:ident),* $(,)?) => {$(
        impl Reflect for $t {
            fn type_info() -> TypeInfo {
                TypeInfo::new::<$t>(stringify!($t), TypeKind::Primitive(PrimitiveKind::$kind))
            }
            casts!();
            fn to_value(&self) -> Value {
                Value::I64(i64::try_from(*self).unwrap_or(i64::MAX))
            }
            fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
                *self = Self::from_value(value)?;
                Ok(())
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let out = match *value {
                    Value::I64(v) => <$t>::try_from(v).ok(),
                    Value::U64(v) => <$t>::try_from(v).ok(),
                    _ => return Err(mismatch(stringify!($t), value)),
                };
                out.ok_or(ReflectError::TypeMismatch { expected: stringify!($t), found: "an integer out of its range" })
            }
        }
    )*};
}

macro_rules! unsigned {
    ($($t:ty => $kind:ident),* $(,)?) => {$(
        impl Reflect for $t {
            fn type_info() -> TypeInfo {
                TypeInfo::new::<$t>(stringify!($t), TypeKind::Primitive(PrimitiveKind::$kind))
            }
            casts!();
            fn to_value(&self) -> Value {
                Value::U64(u64::try_from(*self).unwrap_or(u64::MAX))
            }
            fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
                *self = Self::from_value(value)?;
                Ok(())
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let out = match *value {
                    Value::I64(v) => <$t>::try_from(v).ok(),
                    Value::U64(v) => <$t>::try_from(v).ok(),
                    _ => return Err(mismatch(stringify!($t), value)),
                };
                out.ok_or(ReflectError::TypeMismatch { expected: stringify!($t), found: "an integer out of its range" })
            }
        }
    )*};
}

signed!(i8 => I8, i16 => I16, i32 => I32, i64 => I64, isize => Isize);
unsigned!(u8 => U8, u16 => U16, u32 => U32, u64 => U64, usize => Usize);

impl Reflect for f32 {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<f32>("f32", TypeKind::Primitive(PrimitiveKind::F32))
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::F32(*self)
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = Self::from_value(value)?;
        Ok(())
    }
    /// Accepts any number; an `f64` or a large integer rounds to the nearest `f32`.
    #[allow(clippy::cast_possible_truncation)]
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match *value {
            Value::F32(v) => Ok(v),
            _ => value
                .as_f64()
                .map(|v| v as f32)
                .ok_or_else(|| mismatch("f32", value)),
        }
    }
}

impl Reflect for f64 {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<f64>("f64", TypeKind::Primitive(PrimitiveKind::F64))
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::F64(*self)
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = Self::from_value(value)?;
        Ok(())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        value.as_f64().ok_or_else(|| mismatch("f64", value))
    }
}

impl Reflect for bool {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<bool>("bool", TypeKind::Primitive(PrimitiveKind::Bool))
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = Self::from_value(value)?;
        Ok(())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match *value {
            Value::Bool(v) => Ok(v),
            _ => Err(mismatch("bool", value)),
        }
    }
}

impl Reflect for String {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<String>("String", TypeKind::Primitive(PrimitiveKind::String))
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::String(self.clone())
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        match value {
            Value::String(v) => {
                self.clone_from(v);
                Ok(())
            }
            _ => Err(mismatch("string", value)),
        }
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::String(v) => Ok(v.clone()),
            _ => Err(mismatch("string", value)),
        }
    }
}

impl Reflect for Name {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<Name>("pragma.Name", TypeKind::Primitive(PrimitiveKind::String))
            .with_doc("A human-readable name of an entity.")
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::String(self.as_str().to_owned())
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        match value {
            Value::String(v) => {
                self.set(v.as_str());
                Ok(())
            }
            _ => Err(mismatch("string", value)),
        }
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::String(v) => Ok(Name::new(v.as_str())),
            _ => Err(mismatch("string", value)),
        }
    }
}

impl Reflect for Entity {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<Entity>("Entity", TypeKind::Primitive(PrimitiveKind::Entity))
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::Entity(*self)
    }
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = Self::from_value(value)?;
        Ok(())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match *value {
            Value::Entity(v) => Ok(v),
            _ => Err(mismatch("entity", value)),
        }
    }
}

impl<T: Reflect> Reflect for Vec<T> {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<Vec<T>>("Vec", TypeKind::List { item: T::type_info })
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(Reflect::to_value).collect())
    }
    /// Replaces the list (built completely before the old one is dropped).
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = Self::from_value(value)?;
        Ok(())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::List(items) => items.iter().map(T::from_value).collect(),
            _ => Err(mismatch("list", value)),
        }
    }
    fn element(&self, index: usize) -> Option<&dyn Reflect> {
        self.get(index).map(Reflect::as_reflect)
    }
    fn element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        self.get_mut(index).map(Reflect::as_reflect_mut)
    }
    fn element_count(&self) -> Option<usize> {
        Some(self.len())
    }
}

impl<T: Reflect> Reflect for Option<T> {
    fn type_info() -> TypeInfo {
        TypeInfo::new::<Option<T>>("Option", TypeKind::Option { some: T::type_info })
    }
    casts!();
    fn to_value(&self) -> Value {
        Value::Option(self.as_ref().map(|v| Box::new(v.to_value())))
    }
    /// `None` clears; `Some` writes into the content if there is one, else builds it.
    fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
        match (value, self.as_mut()) {
            (Value::Option(None), _) => {
                *self = None;
                Ok(())
            }
            (Value::Option(Some(inner)), Some(current)) => current.apply(inner),
            (Value::Option(Some(inner)), None) => {
                *self = Some(T::from_value(inner)?);
                Ok(())
            }
            _ => Err(mismatch("option", value)),
        }
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Option(None) => Ok(None),
            Value::Option(Some(inner)) => T::from_value(inner).map(Some),
            _ => Err(mismatch("option", value)),
        }
    }
    fn field(&self, name: &str) -> Option<&dyn Reflect> {
        if name == "0" {
            self.as_ref().map(Reflect::as_reflect)
        } else {
            None
        }
    }
    fn field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
        if name == "0" {
            self.as_mut().map(Reflect::as_reflect_mut)
        } else {
            None
        }
    }
    fn variant(&self) -> Option<&'static str> {
        Some(if self.is_some() { "Some" } else { "None" })
    }
}

/// `Reflect` for a `pragma_math` struct with public fields.
macro_rules! math_struct {
    ($ty:ident, $name:literal, $doc:literal, [$($field:ident: $fty:ty),+ $(,)?]) => {
        impl Reflect for $ty {
            fn type_info() -> TypeInfo {
                const FIELDS: &[FieldInfo] = &[
                    $(FieldInfo::new(stringify!($field), <$fty as Reflect>::type_info, FieldMeta::new())),+
                ];
                TypeInfo::new::<$ty>($name, TypeKind::Struct { fields: FIELDS, tuple: false })
                    .with_doc($doc)
            }
            casts!();
            fn to_value(&self) -> Value {
                Value::Struct(vec![$((stringify!($field).to_owned(), self.$field.to_value())),+])
            }
            fn apply(&mut self, value: &Value) -> Result<(), ReflectError> {
                for (name, v) in expect_struct(value, $name)? {
                    match name.as_str() {
                        $(stringify!($field) => self.$field.apply(v)?,)+
                        other => return Err(unknown_field(other)),
                    }
                }
                Ok(())
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let fields = expect_struct(value, $name)?;
                Ok(Self {
                    $($field: <$fty as Reflect>::from_value(
                        crate::value::require_field(fields, $name, stringify!($field))?,
                    )?,)+
                })
            }
            fn field(&self, name: &str) -> Option<&dyn Reflect> {
                match name {
                    $(stringify!($field) => Some(&self.$field),)+
                    _ => None,
                }
            }
            fn field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)+
                    _ => None,
                }
            }
        }
    };
}

math_struct!(Vec2, "math.Vec2", "A 2D vector of f32.", [x: f32, y: f32]);
math_struct!(Vec3, "math.Vec3", "A 3D vector of f32.", [x: f32, y: f32, z: f32]);
math_struct!(Vec4, "math.Vec4", "A 4D vector of f32.", [x: f32, y: f32, z: f32, w: f32]);
math_struct!(DVec2, "math.DVec2", "A 2D vector of f64.", [x: f64, y: f64]);
math_struct!(DVec3, "math.DVec3", "A 3D vector of f64.", [x: f64, y: f64, z: f64]);
math_struct!(DVec4, "math.DVec4", "A 4D vector of f64.", [x: f64, y: f64, z: f64, w: f64]);
math_struct!(IVec2, "math.IVec2", "A 2D vector of i32.", [x: i32, y: i32]);
math_struct!(IVec3, "math.IVec3", "A 3D vector of i32.", [x: i32, y: i32, z: i32]);
math_struct!(IVec4, "math.IVec4", "A 4D vector of i32.", [x: i32, y: i32, z: i32, w: i32]);
math_struct!(UVec2, "math.UVec2", "A 2D vector of u32.", [x: u32, y: u32]);
math_struct!(UVec3, "math.UVec3", "A 3D vector of u32.", [x: u32, y: u32, z: u32]);
math_struct!(UVec4, "math.UVec4", "A 4D vector of u32.", [x: u32, y: u32, z: u32, w: u32]);
math_struct!(Quat, "math.Quat", "A rotation quaternion of f32 (x, y, z vector part, w scalar).", [x: f32, y: f32, z: f32, w: f32]);
math_struct!(Mat3, "math.Mat3", "A 3x3 matrix of f32, column-major.", [x_axis: Vec3, y_axis: Vec3, z_axis: Vec3]);
math_struct!(Affine3, "math.Affine3", "A 3D affine transform of f32: a linear part and a translation.", [matrix3: Mat3, translation: Vec3]);
