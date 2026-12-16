//! The binary encoding of scenes (DECISIONS #52): compact and fast to load, for shipping.
//!
//! ```text
//! "PSCB" version:u8 entities:varint
//!   entity: id:varint flags:u8(bit0 = prefab)
//!           components:varint { name:str version+1:varint(0 = current) value }
//!           children:varint { id:varint }
//!           [prefab: source:str overrides:varint { entity:varint component:str path:str value }]
//! str   = len:varint utf-8 bytes
//! value = tag:u8 payload   (0 false, 1 true, 2 i64 zigzag, 3 u64, 4 f32 le, 5 f64 le, 6 str,
//!                           7 entity bits:varint, 8 struct, 9 enum, 10 list, 11 none, 12 some)
//! ```
//!
//! Unlike the text, the binary form keeps the integer sign split and float bits (NaN payloads)
//! exactly. Decoding is bounded by [`DecodeLimits`] and never allocates more than the input
//! can back.

use pragma_runtime_core::pragma_ecs::Entity;
use pragma_runtime_reflect::Value;

use crate::data::{NO_ENTITY_ID, Override, PrefabInstance, SceneComponent};
use crate::{SceneData, SceneEntity};

const MAGIC: [u8; 4] = *b"PSCB";
/// The version of the binary format.
pub const BINARY_VERSION: u8 = 1;

/// Limits for decoding untrusted bytes.
///
/// ```
/// use pragma_runtime_scene::DecodeLimits;
/// assert!(DecodeLimits::default().max_depth >= 32);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeLimits {
    /// The most bytes of input.
    pub max_bytes: usize,
    /// The deepest nesting of values.
    pub max_depth: usize,
    /// The most entities.
    pub max_entities: usize,
    /// The most components, children or overrides of one entity.
    pub max_per_entity: usize,
    /// The most elements or fields of one list, struct or enum.
    pub max_items: usize,
    /// The longest string in bytes.
    pub max_string: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_bytes: 1 << 30,
            max_depth: 64,
            max_entities: 1_000_000,
            max_per_entity: 4096,
            max_items: 1 << 20,
            max_string: 1 << 20,
        }
    }
}

impl DecodeLimits {
    /// A different input size limit.
    #[must_use]
    pub const fn with_max_bytes(mut self, max: usize) -> Self {
        self.max_bytes = max;
        self
    }

    /// A different nesting limit.
    #[must_use]
    pub const fn with_max_depth(mut self, max: usize) -> Self {
        self.max_depth = max;
        self
    }

    /// A different entity count limit.
    #[must_use]
    pub const fn with_max_entities(mut self, max: usize) -> Self {
        self.max_entities = max;
        self
    }

    /// A different string length limit.
    #[must_use]
    pub const fn with_max_string(mut self, max: usize) -> Self {
        self.max_string = max;
        self
    }

    /// A different limit of elements of one list or struct.
    #[must_use]
    pub const fn with_max_items(mut self, max: usize) -> Self {
        self.max_items = max;
        self
    }
}

/// What went wrong decoding binary scene data, and at which byte.
///
/// ```
/// use pragma_runtime_scene::SceneData;
/// let error = SceneData::from_binary(b"nope").unwrap_err();
/// assert_eq!(error.offset(), 0);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("byte {offset}: {kind}")]
pub struct DecodeError {
    offset: usize,
    kind: DecodeErrorKind,
}

impl DecodeError {
    /// The byte offset of the problem.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> &DecodeErrorKind {
        &self.kind
    }
}

/// The kinds of [`DecodeError`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeErrorKind {
    /// The bytes do not start with the magic `PSCB`.
    #[error("not a binary pragma scene")]
    BadMagic,
    /// A format version this crate does not read.
    #[error("unsupported binary scene version {found} (this runtime reads {supported})")]
    UnsupportedVersion {
        /// The version in the bytes.
        found: u8,
        /// The version this crate reads.
        supported: u8,
    },
    /// The input ends inside an item.
    #[error("the input ends early")]
    Truncated,
    /// An unknown value tag.
    #[error("unknown value tag {0}")]
    BadTag(u8),
    /// A string that is not UTF-8.
    #[error("a string is not valid UTF-8")]
    BadUtf8,
    /// A varint longer than 64 bits.
    #[error("a number is too long")]
    VarintOverflow,
    /// A [`DecodeLimits`] limit was exceeded.
    #[error("{what} exceeds the limit of {max}")]
    LimitExceeded {
        /// What was counted.
        what: &'static str,
        /// The limit.
        max: usize,
    },
    /// The same entity id twice.
    #[error("entity {0} is defined twice")]
    DuplicateEntity(u64),
    /// The reserved "no entity" id used as an entity or child id.
    #[error("the id 18446744073709551615 is reserved")]
    ReservedId,
    /// Bytes after the last entity.
    #[error("bytes after the end of the scene")]
    TrailingBytes,
    /// A flag bit this version does not define.
    #[error("unknown flags {0:#x}")]
    BadFlags(u8),
}

// ---------------------------------------------------------------- encoding

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = u8::try_from(v & 0x7f).unwrap_or(0);
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn put_len(out: &mut Vec<u8>, n: usize) {
    put_varint(out, u64::try_from(n).unwrap_or(u64::MAX));
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn put_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Bool(b) => out.push(u8::from(*b)),
        Value::I64(v) => {
            out.push(2);
            // Zigzag.
            put_varint(out, ((*v as u64) << 1) ^ ((*v >> 63) as u64));
        }
        Value::U64(v) => {
            out.push(3);
            put_varint(out, *v);
        }
        Value::F32(v) => {
            out.push(4);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::F64(v) => {
            out.push(5);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::String(s) => {
            out.push(6);
            put_str(out, s);
        }
        Value::Entity(e) => {
            out.push(7);
            put_varint(out, e.to_bits());
        }
        Value::Struct(fields) => {
            out.push(8);
            put_fields(out, fields);
        }
        Value::Enum { variant, fields } => {
            out.push(9);
            put_str(out, variant);
            put_fields(out, fields);
        }
        Value::List(items) => {
            out.push(10);
            put_len(out, items.len());
            for item in items {
                put_value(out, item);
            }
        }
        Value::Option(None) => out.push(11),
        Value::Option(Some(inner)) => {
            out.push(12);
            put_value(out, inner);
        }
        // `Value` is `#[non_exhaustive]`: a new shape needs its tag here.
        _ => out.push(11),
    }
}

fn put_fields(out: &mut Vec<u8>, fields: &[(String, Value)]) {
    put_len(out, fields.len());
    for (name, value) in fields {
        put_str(out, name);
        put_value(out, value);
    }
}

impl SceneData {
    /// The scene as binary: compact, lossless for every [`Value`].
    ///
    /// ```
    /// use pragma_runtime_scene::{SceneData, SceneEntity};
    /// use pragma_runtime_scene::reflect::Value;
    ///
    /// let mut scene = SceneData::new();
    /// scene.entities.push(SceneEntity::new(1).with_component("game.Hp", Value::I64(-3)));
    /// assert_eq!(SceneData::from_binary(&scene.to_binary())?, scene);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn to_binary(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(&MAGIC);
        out.push(BINARY_VERSION);
        put_len(&mut out, self.entities.len());
        for entity in &self.entities {
            put_varint(&mut out, entity.id);
            out.push(u8::from(entity.prefab.is_some()));
            put_len(&mut out, entity.components.len());
            for c in &entity.components {
                put_str(&mut out, &c.name);
                put_varint(
                    &mut out,
                    c.version.map_or(0, |v| u64::from(v).saturating_add(1)),
                );
                put_value(&mut out, &c.value);
            }
            put_len(&mut out, entity.children.len());
            for &child in &entity.children {
                put_varint(&mut out, child);
            }
            if let Some(prefab) = &entity.prefab {
                put_str(&mut out, &prefab.source);
                put_len(&mut out, prefab.overrides.len());
                for o in &prefab.overrides {
                    put_varint(&mut out, o.entity);
                    put_str(&mut out, &o.component);
                    put_str(&mut out, &o.path);
                    put_value(&mut out, &o.value);
                }
            }
        }
        if self.next_id != 0 {
            out.extend_from_slice(b"NEXT");
            put_varint(&mut out, self.next_id);
        }
        out
    }
}

// ---------------------------------------------------------------- decoding

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    limits: DecodeLimits,
}

type R<T> = Result<T, DecodeError>;

impl Reader<'_> {
    fn fail<T>(&self, kind: DecodeErrorKind) -> R<T> {
        Err(DecodeError {
            offset: self.pos,
            kind,
        })
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn u8(&mut self) -> R<u8> {
        match self.bytes.get(self.pos) {
            Some(&b) => {
                self.pos = self.pos.saturating_add(1);
                Ok(b)
            }
            None => self.fail(DecodeErrorKind::Truncated),
        }
    }

    fn take(&mut self, n: usize) -> R<&[u8]> {
        let end = self.pos.saturating_add(n);
        match self.bytes.get(self.pos..end) {
            Some(slice) if end <= self.bytes.len() => {
                self.pos = end;
                Ok(slice)
            }
            _ => self.fail(DecodeErrorKind::Truncated),
        }
    }

    fn varint(&mut self) -> R<u64> {
        let mut value = 0_u64;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            let bits = u64::from(byte & 0x7f);
            if shift == 63 && bits > 1 {
                return self.fail(DecodeErrorKind::VarintOverflow);
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        self.fail(DecodeErrorKind::VarintOverflow)
    }

    /// A count, checked against `max` and against the bytes left (each item takes at least
    /// one), so a hostile count cannot make the decoder reserve more than the input backs.
    fn count(&mut self, what: &'static str, max: usize) -> R<usize> {
        let n = self.varint()?;
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        if n > max {
            return self.fail(DecodeErrorKind::LimitExceeded { what, max });
        }
        if n > self.remaining() {
            return self.fail(DecodeErrorKind::Truncated);
        }
        Ok(n)
    }

    fn string(&mut self) -> R<String> {
        let n = self.varint()?;
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        if n > self.limits.max_string {
            return self.fail(DecodeErrorKind::LimitExceeded {
                what: "a string",
                max: self.limits.max_string,
            });
        }
        let at = self.pos;
        let bytes = self.take(n)?;
        match std::str::from_utf8(bytes) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => Err(DecodeError {
                offset: at,
                kind: DecodeErrorKind::BadUtf8,
            }),
        }
    }

    fn id(&mut self) -> R<u64> {
        let at = self.pos;
        let id = self.varint()?;
        if id == NO_ENTITY_ID {
            return Err(DecodeError {
                offset: at,
                kind: DecodeErrorKind::ReservedId,
            });
        }
        Ok(id)
    }

    fn fields(&mut self, depth: usize) -> R<Vec<(String, Value)>> {
        let n = self.count("a struct's fields", self.limits.max_items)?;
        let mut fields = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            let name = self.string()?;
            fields.push((name, self.value(depth)?));
        }
        Ok(fields)
    }

    fn value(&mut self, depth: usize) -> R<Value> {
        if depth > self.limits.max_depth {
            return self.fail(DecodeErrorKind::LimitExceeded {
                what: "nesting",
                max: self.limits.max_depth,
            });
        }
        let next = depth.saturating_add(1);
        let tag = self.u8()?;
        Ok(match tag {
            0 => Value::Bool(false),
            1 => Value::Bool(true),
            2 => {
                let z = self.varint()?;
                Value::I64(((z >> 1) as i64) ^ (z & 1).wrapping_neg() as i64)
            }
            3 => Value::U64(self.varint()?),
            4 => {
                let b = self.take(4)?;
                Value::F32(f32::from_le_bytes(b.try_into().unwrap_or([0; 4])))
            }
            5 => {
                let b = self.take(8)?;
                Value::F64(f64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
            }
            6 => Value::String(self.string()?),
            7 => Value::Entity(Entity::from_bits(self.varint()?)),
            8 => Value::Struct(self.fields(next)?),
            9 => {
                let variant = self.string()?;
                Value::Enum {
                    variant,
                    fields: self.fields(next)?,
                }
            }
            10 => {
                let n = self.count("a list", self.limits.max_items)?;
                let mut items = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    items.push(self.value(next)?);
                }
                Value::List(items)
            }
            11 => Value::Option(None),
            12 => Value::Option(Some(Box::new(self.value(next)?))),
            other => {
                self.pos = self.pos.saturating_sub(1);
                return self.fail(DecodeErrorKind::BadTag(other));
            }
        })
    }

    fn entity(&mut self) -> R<SceneEntity> {
        let id = self.id()?;
        let flags = self.u8()?;
        if flags > 1 {
            self.pos = self.pos.saturating_sub(1);
            return self.fail(DecodeErrorKind::BadFlags(flags));
        }
        let mut entity = SceneEntity::new(id);
        let per = self.limits.max_per_entity;
        let n = self.count("the components of an entity", per)?;
        for _ in 0..n {
            let name = self.string()?;
            let version = match self.varint()? {
                0 => None,
                v => Some(u32::try_from(v.saturating_sub(1)).unwrap_or(u32::MAX)),
            };
            let value = self.value(0)?;
            entity.components.push(SceneComponent {
                name,
                version,
                value,
            });
        }
        let n = self.count("the children of an entity", per)?;
        for _ in 0..n {
            entity.children.push(self.id()?);
        }
        if flags == 1 {
            let mut prefab = PrefabInstance::new(self.string()?);
            let n = self.count("the overrides of an instance", per)?;
            for _ in 0..n {
                let target = self.varint()?;
                let component = self.string()?;
                let path = self.string()?;
                let value = self.value(0)?;
                prefab.overrides.push(Override {
                    entity: target,
                    component,
                    path,
                    value,
                });
            }
            entity.prefab = Some(prefab);
        }
        Ok(entity)
    }
}

impl SceneData {
    /// Decodes binary scene data with the default [`DecodeLimits`].
    ///
    /// # Errors
    ///
    /// [`DecodeError`] with the byte offset.
    pub fn from_binary(bytes: &[u8]) -> Result<Self, DecodeError> {
        Self::from_binary_with(bytes, &DecodeLimits::default())
    }

    /// Decodes binary scene data with explicit limits (for untrusted input).
    ///
    /// # Errors
    ///
    /// [`DecodeError`] with the byte offset.
    pub fn from_binary_with(bytes: &[u8], limits: &DecodeLimits) -> Result<Self, DecodeError> {
        let mut r = Reader {
            bytes,
            pos: 0,
            limits: *limits,
        };
        if bytes.len() > limits.max_bytes {
            return r.fail(DecodeErrorKind::LimitExceeded {
                what: "the input",
                max: limits.max_bytes,
            });
        }
        if r.take(4).ok() != Some(&MAGIC[..]) {
            r.pos = 0;
            return r.fail(DecodeErrorKind::BadMagic);
        }
        let version = r.u8()?;
        if version != BINARY_VERSION {
            r.pos = r.pos.saturating_sub(1);
            return r.fail(DecodeErrorKind::UnsupportedVersion {
                found: version,
                supported: BINARY_VERSION,
            });
        }
        let n = r.count("the entities", limits.max_entities)?;
        let mut scene = SceneData::new();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..n {
            let at = r.pos;
            let entity = r.entity()?;
            if !seen.insert(entity.id) {
                return Err(DecodeError {
                    offset: at,
                    kind: DecodeErrorKind::DuplicateEntity(entity.id),
                });
            }
            scene.entities.push(entity);
        }
        if r.remaining() >= 5
            && bytes
                .get(r.pos..)
                .is_some_and(|tail| tail.starts_with(b"NEXT"))
        {
            r.pos = r.pos.saturating_add(4);
            scene.next_id = r.varint()?;
        }
        if r.remaining() != 0 {
            return r.fail(DecodeErrorKind::TrailingBytes);
        }
        Ok(scene)
    }
}
