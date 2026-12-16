//! The text encoding of scenes (DECISIONS #51): writing and parsing.
//!
//! ```text
//! pragma-scene 1
//!
//! entity 0 {
//!   component pragma.Name "Player"
//!   component pragma.Transform (translation: (x: 1.0, y: 0.0, z: 0.0), ...)
//!   children [1, 2]
//! }
//! ```
//!
//! Values: `true`, `false`, integers, floats (`1.5`, `1e-7`, `nan`, `inf`, `-inf`), strings
//! (`"a\n"`), entity references (`@7`, `@none`), structs `(x: 1.0, y: 2.0)` (tuple fields are
//! named `0`, `1`), enum variants `Name` and `Name(field: v)`, lists `[a, b]`, options `none`
//! and `some(v)`. A variant named like a keyword (`true`, `some`, ...) is written `$some`.
//! A component may carry the version of its type (`component game.Hp #2 value`), an entity may be
//! a prefab instance (`prefab "name"` and `override <id> <component> "<path>" <value>` lines).
//! Whitespace is free, a trailing comma is allowed, `//` starts a comment (not preserved).

use std::fmt::Write as _;

use pragma_runtime_core::pragma_ecs::Entity;
use pragma_runtime_reflect::Value;

use crate::data::{FORMAT_VERSION, NO_ENTITY_ID, Override, PrefabInstance, SceneComponent};
use crate::{ParseError, ParseErrorKind, ParseLimits, SceneData, SceneEntity};

const WIDTH: usize = 100;
const KEYWORDS: [&str; 6] = ["true", "false", "nan", "inf", "none", "some"];

// ---------------------------------------------------------------- writing

impl SceneData {
    /// The scene as text: deterministic (entities in the order of the data, components and
    /// fields in their order), so a scene diffs cleanly.
    ///
    /// ```
    /// use pragma_runtime_scene::{SceneData, SceneEntity};
    /// use pragma_runtime_scene::reflect::Value;
    ///
    /// let mut scene = SceneData::new();
    /// scene.entities.push(SceneEntity::new(3).with_component("game.Hp", Value::F32(2.5)));
    /// assert_eq!(scene.to_text(), "pragma-scene 1\n\nentity 3 {\n  component game.Hp 2.5\n}\n");
    /// ```
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "pragma-scene {FORMAT_VERSION}");
        if self.next_id != 0 {
            let _ = writeln!(out, "next {}", self.next_id);
        }
        for entity in &self.entities {
            out.push('\n');
            write_entity(&mut out, entity);
        }
        out
    }
}

fn write_entity(out: &mut String, entity: &SceneEntity) {
    let _ = writeln!(out, "entity {} {{", entity.id);
    if let Some(prefab) = &entity.prefab {
        out.push_str("  prefab ");
        push_string(out, &prefab.source);
        out.push('\n');
        for over in &prefab.overrides {
            let mut head = format!("  override {} {} ", over.entity, over.component);
            push_string(&mut head, &over.path);
            head.push(' ');
            out.push_str(&head);
            write_value(out, &over.value, 2, head.chars().count());
            out.push('\n');
        }
    }
    for component in &entity.components {
        let mut head = format!("  component {} ", component.name);
        if let Some(version) = component.version {
            let _ = write!(head, "#{version} ");
        }
        out.push_str(&head);
        write_value(out, &component.value, 2, head.chars().count());
        out.push('\n');
    }
    if !entity.children.is_empty() {
        out.push_str("  children [");
        for (i, child) in entity.children.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{child}");
        }
        out.push_str("]\n");
    }
    out.push_str("}\n");
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn push_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_field_name(out: &mut String, name: &str) {
    if is_ident(name) {
        out.push_str(name);
    } else {
        push_string(out, name);
    }
}

fn push_float(out: &mut String, text: &str, is_nan: bool, is_inf: bool, negative: bool) {
    if is_nan {
        out.push_str("nan");
    } else if is_inf {
        out.push_str(if negative { "-inf" } else { "inf" });
    } else {
        out.push_str(text);
    }
}

/// A value on one line.
fn inline(out: &mut String, value: &Value) {
    match value {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::I64(v) => {
            let _ = write!(out, "{v}");
        }
        Value::U64(v) => {
            let _ = write!(out, "{v}");
        }
        Value::F32(v) => push_float(
            out,
            &format!("{v:?}"),
            v.is_nan(),
            v.is_infinite(),
            v.is_sign_negative(),
        ),
        Value::F64(v) => push_float(
            out,
            &format!("{v:?}"),
            v.is_nan(),
            v.is_infinite(),
            v.is_sign_negative(),
        ),
        Value::String(s) => push_string(out, s),
        Value::Entity(e) => push_entity(out, *e),
        Value::Struct(fields) => {
            out.push('(');
            inline_fields(out, fields);
            out.push(')');
        }
        Value::Enum { variant, fields } => {
            push_variant(out, variant);
            if !fields.is_empty() {
                out.push('(');
                inline_fields(out, fields);
                out.push(')');
            }
        }
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                inline(out, item);
            }
            out.push(']');
        }
        Value::Option(None) => out.push_str("none"),
        Value::Option(Some(inner)) => {
            out.push_str("some(");
            inline(out, inner);
            out.push(')');
        }
        // `Value` is `#[non_exhaustive]`: a shape added later must get its syntax here (same
        // workspace, so the round-trip tests fail until it does).
        _ => out.push_str("none"),
    }
}

fn push_entity(out: &mut String, entity: Entity) {
    if entity.to_bits() == NO_ENTITY_ID {
        out.push_str("@none");
    } else {
        let _ = write!(out, "@{}", entity.to_bits());
    }
}

fn push_variant(out: &mut String, variant: &str) {
    if KEYWORDS.contains(&variant) {
        out.push('$');
    }
    if is_ident(variant) {
        out.push_str(variant);
    } else {
        // Not an identifier (cannot come from Rust): keep the text readable and lossless is
        // not possible, so the writer degrades to a quoted name the parser rejects loudly.
        push_string(out, variant);
    }
}

fn inline_fields(out: &mut String, fields: &[(String, Value)]) {
    for (i, (name, value)) in fields.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_field_name(out, name);
        out.push_str(": ");
        inline(out, value);
    }
}

fn is_compound(value: &Value) -> bool {
    match value {
        Value::Struct(f) => !f.is_empty(),
        Value::Enum { fields, .. } => !fields.is_empty(),
        Value::List(items) => !items.is_empty(),
        Value::Option(Some(inner)) => is_compound(inner),
        _ => false,
    }
}

/// A value that starts at column `col` of a line indented by `indent` levels: on one line if it
/// fits in [`WIDTH`], else one field or element per line.
fn write_value(out: &mut String, value: &Value, indent: usize, col: usize) {
    let mut line = String::new();
    inline(&mut line, value);
    if !is_compound(value) || col.saturating_add(line.chars().count()) <= WIDTH {
        out.push_str(&line);
        return;
    }
    let inner = indent.saturating_add(1);
    let pad = |out: &mut String, levels: usize| {
        for _ in 0..levels {
            out.push_str("  ");
        }
    };
    match value {
        Value::Struct(fields) => {
            out.push_str("(\n");
            block_fields(out, fields, inner, &pad);
            pad(out, indent);
            out.push(')');
        }
        Value::Enum { variant, fields } => {
            push_variant(out, variant);
            out.push_str("(\n");
            block_fields(out, fields, inner, &pad);
            pad(out, indent);
            out.push(')');
        }
        Value::List(items) => {
            out.push_str("[\n");
            for item in items {
                pad(out, inner);
                write_value(out, item, inner, inner.saturating_mul(2));
                out.push_str(",\n");
            }
            pad(out, indent);
            out.push(']');
        }
        Value::Option(Some(inner_value)) => {
            out.push_str("some(");
            write_value(out, inner_value, indent, col.saturating_add(5));
            out.push(')');
        }
        _ => out.push_str(&line),
    }
}

fn block_fields(
    out: &mut String,
    fields: &[(String, Value)],
    indent: usize,
    pad: &dyn Fn(&mut String, usize),
) {
    for (name, value) in fields {
        pad(out, indent);
        let before = out.len();
        push_field_name(out, name);
        out.push_str(": ");
        let head = out.len().saturating_sub(before);
        write_value(
            out,
            value,
            indent,
            indent.saturating_mul(2).saturating_add(head),
        );
        out.push_str(",\n");
    }
}

/// A value on one line, for the replay file.
pub(crate) fn write_value_inline(out: &mut String, value: &Value) {
    inline(out, value);
}

// ---------------------------------------------------------------- parsing

/// Parses a replay file: `pragma-replay 1` and `frame <n> <record>` lines.
pub(crate) fn parse_replay(text: &str) -> Result<crate::Recording, ParseError> {
    let mut p = Parser {
        src: text,
        pos: 0,
        limits: ParseLimits::default(),
    };
    p.skip_ws();
    if p.token() != "pragma-replay" {
        return Err(p.error_at(0, ParseErrorKind::BadHeader));
    }
    p.skip_ws();
    let at = p.pos;
    let version = p.uint("a format version")?;
    if version != 1 {
        return Err(p.error_at(
            at,
            ParseErrorKind::UnsupportedVersion {
                found: version,
                supported: 1,
            },
        ));
    }
    let mut recording = crate::Recording::default();
    loop {
        p.skip_ws();
        if p.peek().is_none() {
            return Ok(recording);
        }
        let start = p.pos;
        if p.ident() != "frame" {
            p.pos = start;
            return Err(p.expected("`frame`"));
        }
        let index = p.uint("a frame number")?;
        p.skip_ws();
        let at = p.pos;
        let value = p.value(0)?;
        let Some(record) = crate::FrameRecord::from_value(&value) else {
            return Err(p.error_at(
                at,
                ParseErrorKind::Expected {
                    what: "a frame record (now, control, extras)",
                    found: "another shape".to_owned(),
                },
            ));
        };
        if recording.frames.is_empty() {
            recording.first_frame = index;
        }
        recording.frames.push(record);
    }
}

impl SceneData {
    /// Parses a scene from text with the default [`ParseLimits`].
    ///
    /// # Errors
    ///
    /// [`ParseError`], with the line and column of the problem.
    pub fn from_text(text: &str) -> Result<Self, ParseError> {
        Self::from_text_with(text, &ParseLimits::default())
    }

    /// Parses a scene from text with explicit limits (for untrusted input).
    ///
    /// # Errors
    ///
    /// [`ParseError`], with the line and column of the problem.
    pub fn from_text_with(text: &str, limits: &ParseLimits) -> Result<Self, ParseError> {
        Parser {
            src: text,
            pos: 0,
            limits: *limits,
        }
        .scene()
    }
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    limits: ParseLimits,
}

type PResult<T> = Result<T, ParseError>;

impl Parser<'_> {
    fn rest(&self) -> &str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek2(&self) -> Option<char> {
        self.rest().chars().nth(1)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos = self.pos.saturating_add(c.len_utf8());
        Some(c)
    }

    fn error_at(&self, pos: usize, kind: ParseErrorKind) -> ParseError {
        let before = self.src.get(..pos).unwrap_or("");
        let line = before.matches('\n').count().saturating_add(1);
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |l| l.chars().count())
            .saturating_add(1);
        ParseError::new(line, column, kind)
    }

    fn error(&self, kind: ParseErrorKind) -> ParseError {
        self.error_at(self.pos, kind)
    }

    fn expected(&self, what: &'static str) -> ParseError {
        let found = match self.peek() {
            None => "end of input".to_owned(),
            Some(c) => format!("{c:?}"),
        };
        self.error(ParseErrorKind::Expected { what, found })
    }

    fn skip_ws(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('/') if self.peek2() == Some('/') => {
                    while let Some(c) = self.bump() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char, what: &'static str) -> PResult<()> {
        self.skip_ws();
        if self.eat(c) {
            Ok(())
        } else {
            Err(self.expected(what))
        }
    }

    /// A run of characters up to whitespace.
    fn token(&mut self) -> &str {
        let start = self.pos;
        while self.peek().is_some_and(|c| !c.is_whitespace()) {
            self.bump();
        }
        self.src.get(start..self.pos).unwrap_or("")
    }

    fn ident(&mut self) -> &str {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.bump();
        }
        self.src.get(start..self.pos).unwrap_or("")
    }

    fn uint(&mut self, what: &'static str) -> PResult<u64> {
        self.skip_ws();
        let start = self.pos;
        let digits = self.ident().to_owned();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(self.error_at(
                start,
                ParseErrorKind::Expected {
                    what,
                    found: if digits.is_empty() {
                        "nothing".to_owned()
                    } else {
                        format!("{digits:?}")
                    },
                },
            ));
        }
        digits
            .parse::<u64>()
            .map_err(|_| self.error_at(start, ParseErrorKind::InvalidNumber { text: digits }))
    }

    fn scene(mut self) -> PResult<SceneData> {
        self.skip_ws();
        if self.token() != "pragma-scene" {
            return Err(self.error_at(0, ParseErrorKind::BadHeader));
        }
        let version_pos = {
            self.skip_ws();
            self.pos
        };
        let version = self.uint("a format version")?;
        if version != u64::from(FORMAT_VERSION) {
            return Err(self.error_at(
                version_pos,
                ParseErrorKind::UnsupportedVersion {
                    found: version,
                    supported: FORMAT_VERSION,
                },
            ));
        }
        let mut scene = SceneData::new();
        self.skip_ws();
        let header = self.pos;
        if self.ident() == "next" {
            self.skip_ws();
            scene.next_id = self.uint("the next scene id")?;
        } else {
            self.pos = header;
        }
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                return Ok(scene);
            }
            let start = self.pos;
            if self.ident() != "entity" {
                self.pos = start;
                return Err(self.expected("`entity`"));
            }
            if scene.entities.len() >= self.limits.max_entities {
                return Err(self.error_at(
                    start,
                    ParseErrorKind::TooManyEntities {
                        max: self.limits.max_entities,
                    },
                ));
            }
            self.skip_ws();
            let id_pos = self.pos;
            let id = self.uint("an entity id")?;
            if id == NO_ENTITY_ID {
                return Err(self.error_at(id_pos, ParseErrorKind::ReservedId));
            }
            if scene.entities.iter().any(|e| e.id == id) {
                return Err(self.error_at(id_pos, ParseErrorKind::DuplicateEntity { id }));
            }
            let entity = self.entity_body(id)?;
            scene.entities.push(entity);
        }
    }

    fn entity_body(&mut self, id: u64) -> PResult<SceneEntity> {
        self.expect('{', "`{`")?;
        let mut entity = SceneEntity::new(id);
        loop {
            self.skip_ws();
            if self.eat('}') {
                return Ok(entity);
            }
            let start = self.pos;
            match self.ident() {
                "component" => {
                    self.skip_ws();
                    let name_pos = self.pos;
                    let name = self.token().to_owned();
                    if name.is_empty() {
                        return Err(self.error_at(
                            name_pos,
                            ParseErrorKind::Expected {
                                what: "a component name",
                                found: "nothing".to_owned(),
                            },
                        ));
                    }
                    self.skip_ws();
                    let version = if self.eat('#') {
                        let at = self.pos;
                        let v = self.uint("a type version")?;
                        Some(u32::try_from(v).map_err(|_| {
                            self.error_at(
                                at,
                                ParseErrorKind::InvalidNumber {
                                    text: v.to_string(),
                                },
                            )
                        })?)
                    } else {
                        None
                    };
                    let value = self.value(0)?;
                    entity.components.push(SceneComponent {
                        name,
                        version,
                        value,
                    });
                }
                "prefab" => {
                    self.skip_ws();
                    if self.peek() != Some('"') {
                        return Err(self.expected("a prefab name in quotes"));
                    }
                    let source = self.string()?;
                    entity.prefab = Some(PrefabInstance::new(source));
                }
                "override" => {
                    let at = start;
                    let Some(prefab) = entity.prefab.as_mut() else {
                        return Err(self.error_at(at, ParseErrorKind::OverrideWithoutPrefab));
                    };
                    let target = self.uint("an entity id of the prefab")?;
                    self.skip_ws();
                    let component = self.token().to_owned();
                    self.skip_ws();
                    if self.peek() != Some('"') {
                        return Err(self.expected("a field path in quotes"));
                    }
                    let path = self.string()?;
                    let value = self.value(0)?;
                    prefab.overrides.push(Override {
                        entity: target,
                        component,
                        path,
                        value,
                    });
                }
                "children" => {
                    self.expect('[', "`[`")?;
                    loop {
                        self.skip_ws();
                        if self.eat(']') {
                            break;
                        }
                        let child_pos = self.pos;
                        let child = self.uint("a child id")?;
                        if child == NO_ENTITY_ID {
                            return Err(self.error_at(child_pos, ParseErrorKind::ReservedId));
                        }
                        entity.children.push(child);
                        self.skip_ws();
                        if !self.eat(',') {
                            self.expect(']', "`,` or `]`")?;
                            break;
                        }
                    }
                }
                _ => {
                    self.pos = start;
                    return Err(self.expected("`component`, `children` or `}`"));
                }
            }
        }
    }

    fn value(&mut self, depth: usize) -> PResult<Value> {
        if depth > self.limits.max_depth {
            return Err(self.error(ParseErrorKind::TooDeep {
                max: self.limits.max_depth,
            }));
        }
        self.skip_ws();
        match self.peek() {
            Some('"') => self.string().map(Value::String),
            Some('@') => self.entity_ref(),
            Some('(') => {
                self.bump();
                Ok(Value::Struct(self.fields(depth)?))
            }
            Some('[') => {
                self.bump();
                self.list(depth)
            }
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            Some(c) if c == '$' || c.is_ascii_alphabetic() || c == '_' => self.word(depth),
            _ => Err(self.expected("a value")),
        }
    }

    fn entity_ref(&mut self) -> PResult<Value> {
        let start = self.pos;
        self.bump();
        let text = self.ident().to_owned();
        if text == "none" {
            return Ok(Value::Entity(Entity::from_bits(NO_ENTITY_ID)));
        }
        match text.parse::<u64>() {
            Ok(id) if id != NO_ENTITY_ID && text.chars().all(|c| c.is_ascii_digit()) => {
                Ok(Value::Entity(Entity::from_bits(id)))
            }
            _ => Err(self.error_at(
                start,
                ParseErrorKind::Expected {
                    what: "an entity id or `none` after `@`",
                    found: format!("{text:?}"),
                },
            )),
        }
    }

    fn word(&mut self, depth: usize) -> PResult<Value> {
        let start = self.pos;
        let forced = self.eat('$');
        let name = self.ident().to_owned();
        if name.is_empty() {
            return Err(self.error_at(start, ParseErrorKind::BadVariant));
        }
        if !forced {
            match name.as_str() {
                "true" => return Ok(Value::Bool(true)),
                "false" => return Ok(Value::Bool(false)),
                "nan" => return Ok(Value::F64(f64::NAN)),
                "inf" => return Ok(Value::F64(f64::INFINITY)),
                "none" => return Ok(Value::Option(None)),
                "some" => {
                    if !self.eat('(') {
                        return Err(self.expected("`(` after `some`"));
                    }
                    let inner = self.value(depth.saturating_add(1))?;
                    self.expect(')', "`)`")?;
                    return Ok(Value::Option(Some(Box::new(inner))));
                }
                _ => {}
            }
        }
        let fields = if self.eat('(') {
            self.fields(depth)?
        } else {
            Vec::new()
        };
        Ok(Value::Enum {
            variant: name,
            fields,
        })
    }

    /// After `(`: `name: value, ...)`.
    fn fields(&mut self, depth: usize) -> PResult<Vec<(String, Value)>> {
        let mut fields = Vec::new();
        loop {
            self.skip_ws();
            if self.eat(')') {
                return Ok(fields);
            }
            let name = if self.peek() == Some('"') {
                self.string()?
            } else {
                let start = self.pos;
                let name = self.ident().to_owned();
                if name.is_empty() {
                    self.pos = start;
                    return Err(self.expected("a field name or `)`"));
                }
                name
            };
            self.expect(':', "`:`")?;
            let value = self.value(depth.saturating_add(1))?;
            fields.push((name, value));
            self.skip_ws();
            if !self.eat(',') {
                self.expect(')', "`,` or `)`")?;
                return Ok(fields);
            }
        }
    }

    /// After `[`: `value, ...]`.
    fn list(&mut self, depth: usize) -> PResult<Value> {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.eat(']') {
                return Ok(Value::List(items));
            }
            items.push(self.value(depth.saturating_add(1))?);
            self.skip_ws();
            if !self.eat(',') {
                self.expect(']', "`,` or `]`")?;
                return Ok(Value::List(items));
            }
        }
    }

    fn number(&mut self) -> PResult<Value> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        {
            self.bump();
        }
        let text = self.src.get(start..self.pos).unwrap_or("");
        let invalid = |text: &str| ParseErrorKind::InvalidNumber {
            text: text.to_owned(),
        };
        if text == "-inf" {
            return Ok(Value::F64(f64::NEG_INFINITY));
        }
        if text.contains(['.', 'e', 'E']) {
            return text
                .parse::<f64>()
                .map(Value::F64)
                .map_err(|_| self.error_at(start, invalid(text)));
        }
        if text.starts_with('-') {
            text.parse::<i64>()
                .map(Value::I64)
                .map_err(|_| self.error_at(start, invalid(text)))
        } else {
            text.parse::<u64>()
                .map(Value::U64)
                .map_err(|_| self.error_at(start, invalid(text)))
        }
    }

    fn string(&mut self) -> PResult<String> {
        let start = self.pos;
        self.bump();
        let mut out = String::new();
        loop {
            let at = self.pos;
            match self.bump() {
                None => return Err(self.error_at(start, ParseErrorKind::UnterminatedString)),
                Some('"') => return Ok(out),
                Some('\\') => match self.bump() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('u') => out.push(self.unicode_escape(at)?),
                    _ => return Err(self.error_at(at, ParseErrorKind::InvalidEscape)),
                },
                Some(c) => out.push(c),
            }
        }
    }

    fn unicode_escape(&mut self, at: usize) -> PResult<char> {
        let bad = |p: &Self| p.error_at(at, ParseErrorKind::InvalidEscape);
        if !self.eat('{') {
            return Err(bad(self));
        }
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            self.bump();
        }
        let digits = self.src.get(start..self.pos).unwrap_or("");
        if !self.eat('}') {
            return Err(bad(self));
        }
        u32::from_str_radix(digits, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| bad(self))
    }
}
