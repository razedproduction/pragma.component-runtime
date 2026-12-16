//! Scene round trips, errors, warnings and snapshots (roadmap M4 / E4).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss
)]

use pragma_runtime_scene::app::core::Name;
use pragma_runtime_scene::app::core::pragma_ecs::{Entity, World};
use pragma_runtime_scene::reflect::{Reflect, TypeRegistry, Value};
use pragma_runtime_scene::transform::math::Vec3;
use pragma_runtime_scene::transform::{self, Children, Parent, Transform, set_parent};
use pragma_runtime_scene::{
    Capture, LoadMode, ParseErrorKind, SceneData, SceneError, SceneId, SceneWarning, Snapshot,
    assign_scene_ids, capture, instantiate, load_from_str, save_to_string, with_descendants,
};
use proptest::prelude::*;

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Health")]
struct Health {
    hp: f32,
    label: String,
    tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Target")]
struct Target {
    who: Entity,
    others: Vec<Entity>,
    maybe: Option<Entity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
enum Mode {
    Idle,
    Run { speed: f64 },
    Some,
}

#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(name = "test.Mode")]
struct ModeC(Mode);

fn setup() -> (World, TypeRegistry) {
    let mut world = World::new();
    TypeRegistry::update(&mut world, |t| {
        transform::register_types(t)?;
        pragma_runtime_scene::register_types(t)?;
        t.register_component::<Health>()?;
        t.register_component::<Target>()?;
        t.register_component::<ModeC>()
    })
    .unwrap();
    let types = TypeRegistry::from_world(&world);
    (world, types)
}

fn sample(world: &mut World) -> Vec<Entity> {
    let root = world
        .spawn_bundle((
            Name::new("Root"),
            Transform::from_translation(Vec3::new(1.0, 2.5, -3.0)),
        ))
        .unwrap();
    let a = world
        .spawn_bundle((
            Name::new("A \"quoted\"\n"),
            Health {
                hp: 0.1,
                label: "tab\t\u{1}é".into(),
                tags: vec!["x".into(), "y".into()],
            },
            ModeC(Mode::Run { speed: 1e-7 }),
        ))
        .unwrap();
    let b = world
        .spawn_bundle((Name::new("B"), ModeC(Mode::Some)))
        .unwrap();
    let c = world
        .spawn_bundle((
            Target {
                who: a,
                others: vec![b, root],
                maybe: Some(root),
            },
            ModeC(Mode::Idle),
        ))
        .unwrap();
    set_parent(world, a, root).unwrap();
    set_parent(world, b, root).unwrap();
    set_parent(world, c, a).unwrap();
    vec![root, a, b, c]
}

#[test]
fn round_trip_text_is_identical() {
    let (mut world, types) = setup();
    sample(&mut world);
    let (text, warnings) = save_to_string(&world, &types, Capture::World).unwrap();
    assert!(warnings.is_empty());
    assert!(text.starts_with("pragma-scene 1\n"));

    // Into a fresh world, and replacing the content of the first one: same text both times.
    let mut other = World::new();
    let loaded = load_from_str(&mut other, &types, &text, LoadMode::Add).unwrap();
    assert!(loaded.warnings.is_empty());
    assert_eq!(
        save_to_string(&other, &types, Capture::World).unwrap().0,
        text
    );

    load_from_str(&mut world, &types, &text, LoadMode::Replace).unwrap();
    assert_eq!(world.len(), 4);
    assert_eq!(
        save_to_string(&world, &types, Capture::World).unwrap().0,
        text
    );
}

#[test]
fn hierarchy_values_and_order_are_restored() {
    let (mut world, types) = setup();
    let e = sample(&mut world);
    let (text, _) = save_to_string(&world, &types, Capture::World).unwrap();
    let mut other = World::new();
    let loaded = load_from_str(&mut other, &types, &text, LoadMode::Add).unwrap();
    let new = |i: usize| loaded.entities.get(i).map(|(_, e)| *e).unwrap();
    // Scene ids follow entity order of the source world: root 0, a 1, b 2, c 3.
    let children: Vec<Entity> = other.get::<Children>(new(0)).unwrap().as_slice().to_vec();
    assert_eq!(children, [new(1), new(2)]);
    assert_eq!(other.get::<Parent>(new(3)).map(Parent::get), Some(new(1)));
    let target = other.get::<Target>(new(3)).unwrap();
    assert_eq!(target.who, new(1));
    assert_eq!(target.others, [new(2), new(0)]);
    assert_eq!(target.maybe, Some(new(0)));
    assert_eq!(other.get::<Health>(new(1)), world.get::<Health>(e[1]));
    assert_eq!(other.get::<SceneId>(new(2)), Some(&SceneId(2)));
}

#[test]
fn unknown_and_read_only_components_warn() {
    let (mut world, types) = setup();
    let text = "pragma-scene 1\nentity 0 {\n  component game.Ghost (a: 1)\n  component pragma.Parent (0: @0)\n  component pragma.Name \"ok\"\n}\n";
    let loaded = load_from_str(&mut world, &types, text, LoadMode::Add).unwrap();
    assert_eq!(
        loaded.warnings,
        [
            SceneWarning::UnknownComponent {
                entity: 0,
                component: "game.Ghost".into()
            },
            SceneWarning::ReadOnlyComponent {
                entity: 0,
                component: "pragma.Parent".into()
            },
        ]
    );
    let e = loaded.entity(0).unwrap();
    assert_eq!(world.get::<Name>(e).map(Name::as_str), Some("ok"));
    assert!(loaded.warnings[0].to_string().contains("not registered"));
}

#[test]
fn dangling_references_warn_on_load_and_save() {
    let (mut world, types) = setup();
    let text = "pragma-scene 1\nentity 4 {\n  component test.Target (who: @9, others: [@none], maybe: none)\n}\n";
    let loaded = load_from_str(&mut world, &types, text, LoadMode::Add).unwrap();
    assert_eq!(loaded.warnings.len(), 1);

    // Saving a selection leaves outside references as @none.
    let e = loaded.entity(4).unwrap();
    let outside = world.spawn().unwrap();
    world.get_mut::<Target>(e).unwrap().who = outside;
    let (text, warnings) = save_to_string(&world, &types, Capture::Entities(&[e])).unwrap();
    assert!(text.contains("who: @none"));
    assert_eq!(warnings.len(), 1);
}

#[test]
fn subtree_selection_keeps_ids_and_cuts_the_parent() {
    let (mut world, types) = setup();
    let e = sample(&mut world);
    let picked = with_descendants(&world, &[e[1]]).unwrap();
    assert_eq!(picked, [e[1], e[3]]);
    let captured = capture(&world, &types, Capture::Entities(&picked)).unwrap();
    assert_eq!(captured.scene.entities.len(), 2);
    assert_eq!(
        captured.scene.entities[0].children,
        [captured.scene.entities[1].id]
    );
}

#[test]
fn errors_carry_positions() {
    type Case = (&'static str, usize, usize, fn(&ParseErrorKind) -> bool);
    let cases: [Case; 8] = [
        ("hello", 1, 1, |k| matches!(k, ParseErrorKind::BadHeader)),
        ("pragma-scene 9\n", 1, 14, |k| {
            matches!(k, ParseErrorKind::UnsupportedVersion { found: 9, .. })
        }),
        ("pragma-scene 1\nentity 0 {\n  oops\n}\n", 3, 3, |k| {
            matches!(k, ParseErrorKind::Expected { .. })
        }),
        (
            "pragma-scene 1\nentity 0 {\n  component a \"x\n}\n",
            3,
            15,
            |k| matches!(k, ParseErrorKind::UnterminatedString),
        ),
        (
            "pragma-scene 1\nentity 0 {\n}\nentity 0 {\n}\n",
            4,
            8,
            |k| matches!(k, ParseErrorKind::DuplicateEntity { id: 0 }),
        ),
        (
            "pragma-scene 1\nentity 0 {\n  component a 1.2.3\n}\n",
            3,
            15,
            |k| matches!(k, ParseErrorKind::InvalidNumber { .. }),
        ),
        (
            "pragma-scene 1\nentity 0 {\n  component a (x: 1\n",
            4,
            1,
            |k| matches!(k, ParseErrorKind::Expected { .. }),
        ),
        (
            "pragma-scene 1\nentity 18446744073709551615 {\n}\n",
            2,
            8,
            |k| matches!(k, ParseErrorKind::ReservedId),
        ),
    ];
    for (text, line, column, kind) in cases {
        let error = SceneData::from_text(text).unwrap_err();
        assert_eq!(
            (error.line(), error.column()),
            (line, column),
            "{text:?}: {error}"
        );
        assert!(kind(error.kind()), "{text:?}: {error}");
    }
}

#[test]
fn nesting_is_limited() {
    let deep = format!(
        "pragma-scene 1\nentity 0 {{\n component a {}1{}\n}}\n",
        "[".repeat(10_000),
        "]".repeat(10_000)
    );
    let error = SceneData::from_text(&deep).unwrap_err();
    assert!(matches!(error.kind(), ParseErrorKind::TooDeep { .. }));
}

#[test]
fn a_failed_load_leaves_the_world_alone() {
    let (mut world, types) = setup();
    let e = sample(&mut world);
    let before = save_to_string(&world, &types, Capture::World).unwrap().0;
    let len = world.len();

    // A value of the wrong type for its component.
    let bad = "pragma-scene 1\nentity 0 {\n  component pragma.Name \"fine\"\n}\nentity 1 {\n  component test.Health (hp: \"x\", label: \"\", tags: [])\n}\n";
    for mode in [LoadMode::Add, LoadMode::Replace] {
        let error = load_from_str(&mut world, &types, bad, mode).unwrap_err();
        assert!(
            matches!(error, SceneError::Component { entity: 1, .. }),
            "{error}"
        );
        assert_eq!(world.len(), len);
    }
    // A cycle.
    let cycle = "pragma-scene 1\nentity 0 {\n children [1]\n}\nentity 1 {\n children [0]\n}\n";
    let error = load_from_str(&mut world, &types, cycle, LoadMode::Replace).unwrap_err();
    assert!(matches!(
        error,
        SceneError::MultipleParents { .. } | SceneError::Hierarchy { .. }
    ));
    // Unknown child, duplicate parent.
    let unknown = "pragma-scene 1\nentity 0 {\n children [7]\n}\n";
    assert!(matches!(
        load_from_str(&mut world, &types, unknown, LoadMode::Add),
        Err(SceneError::UnknownChild {
            parent: 0,
            child: 7
        })
    ));
    assert_eq!(
        save_to_string(&world, &types, Capture::World).unwrap().0,
        before
    );
    assert!(world.contains(e[0]));
}

#[test]
fn adding_twice_does_not_reuse_scene_ids() {
    let (mut world, types) = setup();
    sample(&mut world);
    let (text, _) = save_to_string(&world, &types, Capture::World).unwrap();
    let first = load_from_str(&mut world, &types, &text, LoadMode::Add).unwrap();
    let second = load_from_str(&mut world, &types, &text, LoadMode::Add).unwrap();
    // The original entities have no SceneId; the first copy took 0..4, the second gets fresh ids.
    assert!(
        first
            .entities
            .iter()
            .all(|(id, e)| world.get::<SceneId>(*e) == Some(&SceneId(*id)))
    );
    assert!(
        second
            .entities
            .iter()
            .all(|(_, e)| world.get::<SceneId>(*e).is_some())
    );
    assert_eq!(world.len(), 12);
}

#[test]
fn file_round_trip() {
    let (mut world, types) = setup();
    sample(&mut world);
    let dir = std::env::temp_dir().join(format!("pragma-scene-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("level.pscene");
    pragma_runtime_scene::save_to_file(&world, &types, Capture::World, &path).unwrap();
    let mut other = World::new();
    pragma_runtime_scene::load_from_file(&mut other, &types, &path, LoadMode::Add).unwrap();
    assert_eq!(
        save_to_string(&other, &types, Capture::World).unwrap().0,
        save_to_string(&world, &types, Capture::World).unwrap().0
    );
    assert!(matches!(
        pragma_runtime_scene::load_from_file(&mut other, &types, &dir.join("none"), LoadMode::Add),
        Err(SceneError::Io { .. })
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn snapshot_restores_after_a_simulation() {
    let (mut world, types) = setup();
    let e = sample(&mut world);
    assign_scene_ids(&mut world).unwrap();
    let snapshot = Snapshot::capture(&world, &types).unwrap();
    let before = save_to_string(&world, &types, Capture::World).unwrap().0;

    // "Play": mutate, add, remove, re-parent.
    for step in 0..50_u32 {
        let t = world.get_mut::<Transform>(e[0]).unwrap();
        t.translation.x += step as f32 * 0.5;
        world.get_mut::<Health>(e[1]).unwrap().hp -= 0.01;
        let spawned = world
            .spawn_bundle((Name::new("bullet"), Transform::IDENTITY))
            .unwrap();
        if step % 3 == 0 {
            set_parent(&mut world, spawned, e[2]).unwrap();
        }
        if step % 7 == 0 {
            world.despawn(spawned).unwrap();
        }
    }
    world.remove::<Name>(e[2]).unwrap();
    world
        .insert(
            e[2],
            Health {
                hp: 9.0,
                label: String::new(),
                tags: vec![],
            },
        )
        .unwrap();
    set_parent(&mut world, e[3], e[2]).unwrap();

    let report = snapshot.restore(&mut world, &types).unwrap();
    assert!(report.respawned.is_empty());
    assert!(report.despawned > 0);
    assert_eq!(world.len(), 4);
    assert_eq!(
        save_to_string(&world, &types, Capture::World).unwrap().0,
        before
    );
    assert_eq!(Snapshot::capture(&world, &types).unwrap(), snapshot);
    assert_eq!(world.get::<Parent>(e[3]).map(Parent::get), Some(e[1]));
}

#[test]
fn snapshot_respawns_deleted_entities_with_remapped_references() {
    let (mut world, types) = setup();
    let e = sample(&mut world);
    assign_scene_ids(&mut world).unwrap();
    let snapshot = Snapshot::capture(&world, &types).unwrap();
    let before = save_to_string(&world, &types, Capture::World).unwrap().0;

    // Delete `a` (and its child `c`, which references `a`).
    pragma_runtime_scene::transform::despawn_recursive(&mut world, e[1]).unwrap();
    assert_eq!(world.len(), 2);

    let report = snapshot.restore(&mut world, &types).unwrap();
    assert_eq!(report.respawned.len(), 2);
    assert_eq!(world.len(), 4);
    let (a, c) = (report.current(e[1]), report.current(e[3]));
    assert_ne!(a, e[1]);
    assert_eq!(world.get::<Parent>(c).map(Parent::get), Some(a));
    assert_eq!(world.get::<Target>(c).map(|t| t.who), Some(a));
    assert_eq!(world.get::<Children>(e[0]).unwrap().as_slice(), [a, e[2]]);
    // Sibling order of the original was [a, b]; the same text comes back.
    assert_eq!(
        save_to_string(&world, &types, Capture::World).unwrap().0,
        before
    );
}

// ---------------------------------------------------------------- property tests

fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|v| Value::I64(v.min(-1))),
        any::<u64>().prop_map(Value::U64),
        any::<f64>()
            .prop_filter("finite", |v| v.is_finite())
            .prop_map(Value::F64),
        any::<String>().prop_map(Value::String),
        (0..u64::MAX).prop_map(|v| Value::Entity(Entity::from_bits(v))),
        Just(Value::Entity(Entity::from_bits(u64::MAX))),
        Just(Value::Option(None)),
        "[A-Za-z_][A-Za-z0-9_]{0,8}".prop_map(Value::unit_variant),
        prop_oneof![
            Just("true"),
            Just("some"),
            Just("none"),
            Just("nan"),
            Just("inf"),
            Just("false")
        ]
        .prop_map(Value::unit_variant),
    ];
    leaf.prop_recursive(5, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(("[a-z0-9_]{1,6}", inner.clone()), 0..5).prop_map(Value::Struct),
            prop::collection::vec(("[a-z0-9_]{1,6}", inner.clone()), 1..4).prop_map(|fields| {
                Value::Enum {
                    variant: "Var".into(),
                    fields,
                }
            }),
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::List),
            inner.prop_map(|v| Value::Option(Some(Box::new(v)))),
        ]
    })
}

proptest! {
    /// Any value survives the text: write, parse, write again gives the same text, and the
    /// parsed value equals the original (modulo the integer sign split and f32 widening, which
    /// the strategy avoids).
    #[test]
    fn value_text_round_trip(v in value()) {
        let mut scene = SceneData::new();
        scene.entities.push(pragma_runtime_scene::SceneEntity::new(0).with_component("t.V", v));
        let text = scene.to_text();
        let parsed = SceneData::from_text(&text).map_err(|e| TestCaseError::fail(format!("{e}\n{text}")))?;
        prop_assert_eq!(&parsed, &scene);
        prop_assert_eq!(parsed.to_text(), text);
    }

    /// f32 fields survive text exactly (they pass through f64 when parsed).
    #[test]
    fn f32_survives_text(x in any::<f32>().prop_filter("finite", |v| v.is_finite())) {
        let (mut world, types) = setup();
        let e = world.spawn_bundle((Transform::from_translation(Vec3::new(x, -x, x * 0.5)),)).unwrap();
        let (text, _) = save_to_string(&world, &types, Capture::World).unwrap();
        let mut other = World::new();
        let loaded = load_from_str(&mut other, &types, &text, LoadMode::Add).unwrap();
        let got = other.get::<Transform>(loaded.entities[0].1).unwrap().translation;
        let want = world.get::<Transform>(e).unwrap().translation;
        prop_assert_eq!((got.x.to_bits(), got.y.to_bits(), got.z.to_bits()), (want.x.to_bits(), want.y.to_bits(), want.z.to_bits()));
    }

    /// Random forests with references: save → load → save is the same text, and a snapshot
    /// restored after random edits gives the same text again.
    #[test]
    fn random_worlds_round_trip(
        parents in prop::collection::vec(prop::option::of(0..16_usize), 1..16),
        refs in prop::collection::vec(0..16_usize, 16),
        edits in prop::collection::vec((0..16_usize, 0..4_u8), 0..24),
    ) {
        let (mut world, types) = setup();
        let n = parents.len();
        let entities: Vec<Entity> = (0..n)
            .map(|i| world.spawn_bundle((Name::new(format!("e{i}")),)).unwrap())
            .collect();
        for (i, &e) in entities.iter().enumerate() {
            let r = entities[refs[i] % n];
            world.insert(e, Target { who: r, others: vec![r, e], maybe: None }).unwrap();
        }
        for (i, p) in parents.iter().enumerate() {
            if let Some(p) = p
                && *p % n < i
            {
                let _ = set_parent(&mut world, entities[i], entities[*p % n]);
            }
        }
        assign_scene_ids(&mut world).unwrap();
        let (text, _) = save_to_string(&world, &types, Capture::World).unwrap();
        let mut other = World::new();
        load_from_str(&mut other, &types, &text, LoadMode::Add).unwrap();
        prop_assert_eq!(save_to_string(&other, &types, Capture::World).unwrap().0, text.clone());

        let snapshot = Snapshot::capture(&world, &types).unwrap();
        for (i, kind) in edits {
            let e = entities[i % n];
            if !world.contains(e) { continue; }
            match kind {
                0 => { let _ = world.despawn(e); }
                1 => { let _ = world.insert(e, Name::new("changed")); }
                2 => { let _ = pragma_runtime_scene::transform::remove_parent(&mut world, e); }
                _ => { let _ = world.spawn(); }
            }
        }
        snapshot.restore(&mut world, &types).unwrap();
        prop_assert_eq!(save_to_string(&world, &types, Capture::World).unwrap().0, text);
    }
}

#[test]
fn instantiate_checks_the_structure() {
    let (mut world, types) = setup();
    let mut scene = SceneData::new();
    scene
        .entities
        .push(pragma_runtime_scene::SceneEntity::new(1));
    scene
        .entities
        .push(pragma_runtime_scene::SceneEntity::new(1));
    assert!(matches!(
        instantiate(&mut world, &types, &scene, LoadMode::Add),
        Err(SceneError::DuplicateEntity { id: 1 })
    ));
    assert_eq!(world.len(), 0);
}

#[test]
fn versions_are_saved_and_migrated() {
    #[derive(Debug, Clone, PartialEq, Reflect)]
    #[reflect(name = "test.Stats", version = 3)]
    struct Stats {
        power: f32,
        speed: f32,
    }
    let (mut world, _) = setup();
    TypeRegistry::update(&mut world, |t| t.register_component::<Stats>()).unwrap();
    let types = TypeRegistry::from_world(&world);
    // v1 had `atk`, v2 renamed it `power`, v3 added `speed`.
    let rename = |v: Value| match v {
        Value::Struct(f) => Ok(Value::Struct(
            f.into_iter()
                .map(|(n, v)| (if n == "atk" { "power".into() } else { n }, v))
                .collect(),
        )),
        other => Ok(other),
    };
    let mut registry = types.clone();
    registry.add_migration("test.Stats", 1, rename).unwrap();
    assert!(registry.add_migration("test.Stats", 1, rename).is_err());
    assert!(registry.add_migration("test.Stats", 3, rename).is_err());
    assert!(registry.add_migration("nope", 1, rename).is_err());
    registry
        .add_migration("test.Stats", 2, |v| match v {
            Value::Struct(mut f) => {
                f.push(("speed".into(), Value::F32(1.0)));
                Ok(Value::Struct(f))
            }
            other => Ok(other),
        })
        .unwrap();

    let text = "pragma-scene 1\nentity 0 {\n  component test.Stats #1 (atk: 5.0)\n}\nentity 1 {\n  component test.Stats #3 (power: 2.0, speed: 9.0)\n}\nentity 2 {\n  component test.Stats (power: 1.0, speed: 1.0)\n}\n";
    let loaded = load_from_str(&mut world, &registry, text, LoadMode::Add).unwrap();
    let at = |i| {
        world
            .get::<Stats>(loaded.entity(i).unwrap())
            .cloned()
            .unwrap()
    };
    assert_eq!(
        at(0),
        Stats {
            power: 5.0,
            speed: 1.0
        }
    );
    assert_eq!(
        at(1),
        Stats {
            power: 2.0,
            speed: 9.0
        }
    );
    // Saved again, every component carries the current version.
    let saved = save_to_string(&world, &registry, Capture::World).unwrap().0;
    assert!(saved.contains("component test.Stats #3 (power: 5.0, speed: 1.0)"));

    // Without the chain, or from the future: errors, world untouched.
    let before = world.len();
    let err = load_from_str(&mut world, &types, text, LoadMode::Add).unwrap_err();
    assert!(matches!(
        err,
        SceneError::Component {
            source: pragma_runtime_scene::reflect::ReflectError::MissingMigration { from: 1, .. },
            ..
        }
    ));
    let future = "pragma-scene 1\nentity 0 {\n  component test.Stats #9 (power: 1.0)\n}\n";
    let err = load_from_str(&mut world, &registry, future, LoadMode::Add).unwrap_err();
    assert!(matches!(
        err,
        SceneError::Component {
            source: pragma_runtime_scene::reflect::ReflectError::NewerVersion {
                found: 9,
                current: 3,
                ..
            },
            ..
        }
    ));
    assert_eq!(world.len(), before);
}

#[test]
fn unregistered_components_survive_a_round_trip() {
    let (mut world, types) = setup();
    let text = "pragma-scene 1\n\nentity 0 {\n  component game.Future #4 (target: @1, mode: Fast, list: [1, 2])\n  component pragma.Name \"x\"\n  children [1]\n}\n\nentity 1 {\n  component game.Other (a: none)\n}\n";
    let loaded = load_from_str(&mut world, &types, text, LoadMode::Add).unwrap();
    assert_eq!(loaded.warnings.len(), 2);
    let saved = save_to_string(&world, &types, Capture::World).unwrap().0;
    // Registered components first, the opaque ones after them; the data is the same.
    let a = SceneData::from_text(text).unwrap();
    let b = SceneData::from_text(&saved).unwrap();
    assert_eq!(a.entities[1], b.entities[1]);
    assert_eq!(b.entities[0].components.len(), 2);
    assert!(
        b.entities[0]
            .components
            .iter()
            .any(|c| c.name == "game.Future"
                && c.version == Some(4)
                && c.value == a.entities[0].components[0].value)
    );
    // Through a snapshot as well.
    let snapshot = Snapshot::capture(&world, &types).unwrap();
    let e = loaded.entity(1).unwrap();
    world
        .remove::<pragma_runtime_scene::OpaqueComponents>(e)
        .unwrap();
    snapshot.restore(&mut world, &types).unwrap();
    assert_eq!(
        save_to_string(&world, &types, Capture::World).unwrap().0,
        saved
    );
}

#[test]
fn stable_ids_across_delete_restore_and_reload() {
    use pragma_runtime_scene::{SceneEntity, resolve_scene_id};
    let (mut w, t) = setup();
    let mut scene = SceneData::new();
    scene.entities.push(SceneEntity::new(42));
    let e = instantiate(&mut w, &t, &scene, LoadMode::Preserve)
        .unwrap()
        .entities[0]
        .1;
    assert!(matches!(
        instantiate(&mut w, &t, &scene, LoadMode::Preserve),
        Err(SceneError::DuplicateEntity { id: 42 })
    ));
    let snap = Snapshot::capture(&w, &t).unwrap();
    w.despawn(e).unwrap();
    assert_eq!(resolve_scene_id(&w, SceneId(42)), None);
    snap.restore(&mut w, &t).unwrap();
    let restored = resolve_scene_id(&w, SceneId(42)).unwrap();
    assert_ne!(restored, e);
    w.despawn(restored).unwrap();
    let saved = capture(&w, &t, Capture::World).unwrap().scene;
    assert_eq!(saved.next_id, 43);
    for decoded in [
        SceneData::from_text(&saved.to_text()).unwrap(),
        SceneData::from_binary(&saved.to_binary()).unwrap(),
    ] {
        let mut other = World::new();
        instantiate(&mut other, &t, &decoded, LoadMode::Replace).unwrap();
        let new = instantiate(&mut other, &t, &scene, LoadMode::Fresh)
            .unwrap()
            .entities[0]
            .1;
        assert_eq!(resolve_scene_id(&other, SceneId(43)), Some(new));
    }
}

#[test]
fn exhausted_id_space_is_an_error() {
    let (mut w, t) = setup();
    let mut scene = SceneData::new();
    scene.next_id = u64::MAX;
    instantiate(&mut w, &t, &scene, LoadMode::Replace).unwrap();
    w.spawn().unwrap();
    assert!(matches!(
        assign_scene_ids(&mut w),
        Err(SceneError::IdExhausted)
    ));
}
