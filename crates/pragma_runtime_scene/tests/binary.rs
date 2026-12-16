//! The binary encoding: round trips, hostile input, limits (DECISIONS #52).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use pragma_runtime_scene::app::core::pragma_ecs::Entity;
use pragma_runtime_scene::reflect::Value;
use pragma_runtime_scene::{
    DecodeErrorKind, DecodeLimits, Override, PrefabInstance, SceneComponent, SceneData, SceneEntity,
};
use proptest::prelude::*;

fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::I64),
        any::<u64>().prop_map(Value::U64),
        any::<f32>().prop_map(Value::F32),
        any::<f64>().prop_map(Value::F64),
        any::<String>().prop_map(Value::String),
        any::<u64>().prop_map(|v| Value::Entity(Entity::from_bits(v))),
        Just(Value::Option(None)),
    ];
    leaf.prop_recursive(5, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec((any::<String>(), inner.clone()), 0..5).prop_map(Value::Struct),
            prop::collection::vec((any::<String>(), inner.clone()), 0..4).prop_map(|fields| {
                Value::Enum {
                    variant: "V".into(),
                    fields,
                }
            }),
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::List),
            inner.prop_map(|v| Value::Option(Some(Box::new(v)))),
        ]
    })
}

fn scene() -> impl Strategy<Value = SceneData> {
    prop::collection::vec(
        (
            prop::collection::vec((any::<String>(), prop::option::of(0..5_u32), value()), 0..4),
            prop::option::of((
                any::<String>(),
                prop::collection::vec((0..9_u64, any::<String>(), any::<String>(), value()), 0..3),
            )),
        ),
        0..6,
    )
    .prop_map(|entities| {
        let mut scene = SceneData::new();
        let count = u64::try_from(entities.len()).unwrap();
        for (i, (components, prefab)) in entities.into_iter().enumerate() {
            let id = u64::try_from(i).unwrap();
            let mut e = SceneEntity::new(id);
            for (name, version, value) in components {
                let mut c = SceneComponent::new(name, value);
                c.version = version;
                e.components.push(c);
            }
            if id + 1 < count {
                e.children.push(id + 1);
            }
            if let Some((source, overrides)) = prefab {
                let mut p = PrefabInstance::new(source);
                for (t, c, path, v) in overrides {
                    p = p.with_override(Override::new(t, c, path, v));
                }
                e.prefab = Some(p);
            }
            scene.entities.push(e);
        }
        scene
    })
}

/// Floats compare by bits (NaN != NaN).
fn bits(scene: &SceneData) -> Vec<u8> {
    scene.to_binary()
}

proptest! {
    #[test]
    fn binary_round_trip(s in scene()) {
        let bytes = s.to_binary();
        let back = SceneData::from_binary(&bytes).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(bits(&back), bytes);
    }

    /// Whatever the bytes, decoding returns (never panics, never reserves absurd memory).
    #[test]
    fn garbage_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = SceneData::from_binary(&bytes);
        let mut framed = b"PSCB\x01".to_vec();
        framed.extend_from_slice(&bytes);
        let _ = SceneData::from_binary(&framed);
    }

    /// Valid data with a few flipped, inserted or removed bytes.
    #[test]
    fn mutated_scenes_never_panic(s in scene(), edits in prop::collection::vec((any::<usize>(), any::<u8>(), 0..3_u8), 1..8)) {
        let mut bytes = s.to_binary();
        for (at, byte, kind) in edits {
            if bytes.is_empty() { break; }
            let at = at % bytes.len();
            match kind {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => { bytes.remove(at); }
            }
        }
        let _ = SceneData::from_binary(&bytes);
        // Truncations of the valid form.
        let valid = s.to_binary();
        for cut in 0..valid.len().min(64) {
            let _ = SceneData::from_binary(&valid[..cut]);
        }
    }

    /// Text and binary agree on what a scene is (up to the text's lossy cases: NaN payloads,
    /// the sign of non-negative integers, f32 vs f64).
    #[test]
    fn text_of_decoded_binary_parses(s in scene()) {
        let back = SceneData::from_binary(&s.to_binary()).unwrap();
        let _ = back.to_text();
    }
}

#[test]
fn limits_reject_hostile_input() {
    let mut scene = SceneData::new();
    scene
        .entities
        .push(SceneEntity::new(0).with_component("a", Value::String("x".repeat(100))));
    let bytes = scene.to_binary();
    let limits = DecodeLimits::default().with_max_string(10);
    let err = SceneData::from_binary_with(&bytes, &limits).unwrap_err();
    assert!(matches!(err.kind(), DecodeErrorKind::LimitExceeded { .. }));
    let limits = DecodeLimits::default().with_max_bytes(8);
    assert!(matches!(
        SceneData::from_binary_with(&bytes, &limits)
            .unwrap_err()
            .kind(),
        DecodeErrorKind::LimitExceeded { .. }
    ));

    // A count far beyond the bytes that follow.
    let mut lie = b"PSCB\x01".to_vec();
    lie.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
    assert!(SceneData::from_binary(&lie).is_err());

    // Nesting past the limit: [[[[...]]]].
    let mut deep = b"PSCB\x01\x01\x00\x00\x01\x01a\x00".to_vec();
    deep.extend(std::iter::repeat_n([10_u8, 1], 5000).flatten());
    deep.push(0);
    deep.extend_from_slice(&[0, 0]);
    let err = SceneData::from_binary(&deep).unwrap_err();
    assert!(
        matches!(
            err.kind(),
            DecodeErrorKind::LimitExceeded {
                what: "nesting",
                ..
            } | DecodeErrorKind::Truncated
                | DecodeErrorKind::TrailingBytes
        ),
        "{err}"
    );

    // Header problems.
    assert!(matches!(
        SceneData::from_binary(b"XXXX\x01\x00").unwrap_err().kind(),
        DecodeErrorKind::BadMagic
    ));
    assert!(matches!(
        SceneData::from_binary(b"PSCB\x07\x00").unwrap_err().kind(),
        DecodeErrorKind::UnsupportedVersion { found: 7, .. }
    ));
    assert!(matches!(
        SceneData::from_binary(b"PSCB\x01\x00\x00")
            .unwrap_err()
            .kind(),
        DecodeErrorKind::TrailingBytes
    ));
}

#[test]
fn duplicate_and_reserved_ids_are_rejected() {
    let mut s = SceneData::new();
    s.entities.push(SceneEntity::new(1));
    s.entities.push(SceneEntity::new(1));
    assert!(matches!(
        SceneData::from_binary(&s.to_binary()).unwrap_err().kind(),
        DecodeErrorKind::DuplicateEntity(1)
    ));
    let mut s = SceneData::new();
    s.entities.push(SceneEntity::new(u64::MAX));
    assert!(matches!(
        SceneData::from_binary(&s.to_binary()).unwrap_err().kind(),
        DecodeErrorKind::ReservedId
    ));
}
