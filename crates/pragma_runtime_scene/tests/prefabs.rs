//! Prefabs: instances, overrides, nesting, limits.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use pragma_runtime_scene::app::core::Name;
use pragma_runtime_scene::app::core::pragma_ecs::World;
use pragma_runtime_scene::reflect::{TypeRegistry, Value};
use pragma_runtime_scene::transform::{self, Children, Parent};
use pragma_runtime_scene::{
    LoadMode, Override, PrefabInstance, PrefabLibrary, SceneData, SceneEntity, SceneError,
    instantiate, instantiate_with_prefabs,
};

fn named(id: u64, name: &str) -> SceneEntity {
    SceneEntity::new(id).with_component("pragma.Name", Value::from(name))
}

fn library() -> PrefabLibrary {
    // gun: one root with a barrel child.
    let mut gun = SceneData::new();
    gun.entities.push(named(0, "gun").with_child(1));
    gun.entities.push(named(1, "barrel"));
    // soldier: root with a nested gun instance, and a reference to its own root.
    let mut soldier = SceneData::new();
    soldier
        .entities
        .push(named(0, "soldier").with_child(1).with_component(
            "game.Owner",
            Value::Struct(vec![(
                "of".into(),
                Value::Entity(pragma_runtime_scene::app::core::pragma_ecs::Entity::from_bits(1)),
            )]),
        ));
    soldier
        .entities
        .push(SceneEntity::new(1).with_prefab(PrefabInstance::new("gun")));
    let mut lib = PrefabLibrary::new();
    lib.insert("gun", gun).unwrap();
    lib.insert("soldier", soldier).unwrap();
    lib
}

#[test]
fn nested_instances_expand_with_overrides() {
    let lib = library();
    let mut level = SceneData::new();
    level.entities.push(
        SceneEntity::new(10)
            .with_prefab(PrefabInstance::new("soldier").with_override(Override::new(
                0,
                "pragma.Name",
                "",
                Value::from("boss"),
            )))
            .with_component("game.Extra", Value::Bool(true)),
    );
    let flat = lib.expand(&level).unwrap();
    // soldier root (10), nested gun root, barrel.
    assert_eq!(flat.entities.len(), 3);
    flat.validate().unwrap();
    let root = &flat.entities[0];
    assert_eq!(root.id, 10);
    assert_eq!(root.components[0].value, Value::from("boss"));
    assert_eq!(
        root.components
            .iter()
            .filter(|c| c.name == "game.Extra")
            .count(),
        1
    );
    // The self reference (@1 inside the prefab) points at the instance of the nested gun.
    let owner = root
        .components
        .iter()
        .find(|c| c.name == "game.Owner")
        .unwrap();
    let gun_id = root.children[0];
    assert_eq!(
        owner.value.field("of"),
        Some(&Value::Entity(
            pragma_runtime_scene::app::core::pragma_ecs::Entity::from_bits(gun_id)
        ))
    );
    assert!(
        flat.entities
            .iter()
            .any(|e| e.id == gun_id && e.children.len() == 1)
    );
    // Two instances never share ids.
    level
        .entities
        .push(SceneEntity::new(11).with_prefab(PrefabInstance::new("soldier")));
    let flat = lib.expand(&level).unwrap();
    assert_eq!(flat.entities.len(), 6);
    flat.validate().unwrap();
}

#[test]
fn instances_are_instantiated_into_a_world() {
    let lib = library();
    let mut world = World::new();
    TypeRegistry::update(&mut world, |t| {
        transform::register_types(t)?;
        pragma_runtime_scene::register_types(t)
    })
    .unwrap();
    let types = TypeRegistry::from_world(&world);
    let mut level = SceneData::new();
    level.entities.push(
        SceneEntity::new(1).with_prefab(PrefabInstance::new("gun").with_override(Override::new(
            1,
            "pragma.Name",
            "",
            Value::from("long barrel"),
        ))),
    );
    // Without a library the instance is refused.
    assert!(matches!(
        instantiate(&mut world, &types, &level, LoadMode::Add),
        Err(SceneError::UnresolvedPrefab { entity: 1, .. })
    ));
    assert_eq!(world.len(), 0);
    let loaded = instantiate_with_prefabs(&mut world, &types, &lib, &level, LoadMode::Add).unwrap();
    assert_eq!(loaded.entities.len(), 2);
    let gun = loaded.entity(1).unwrap();
    let barrel = world.get::<Children>(gun).unwrap().as_slice()[0];
    assert_eq!(
        world.get::<Name>(barrel).map(Name::as_str),
        Some("long barrel")
    );
    assert_eq!(world.get::<Parent>(barrel).map(Parent::get), Some(gun));
}

#[test]
fn text_round_trip_keeps_instances_and_overrides() {
    let mut level = SceneData::new();
    level.entities.push(
        SceneEntity::new(3)
            .with_prefab(
                PrefabInstance::new("enemy")
                    .with_override(Override::new(0, "game.Hp", "hp", Value::F64(5.0)))
                    .with_override(Override::new(2, "game.Tags", "[1]", Value::from("a b"))),
            )
            .with_component("pragma.Name", Value::from("e")),
    );
    let text = level.to_text();
    assert!(text.contains("prefab \"enemy\""));
    assert!(text.contains("override 0 game.Hp \"hp\" 5.0"));
    assert_eq!(SceneData::from_text(&text).unwrap(), level);
    assert_eq!(SceneData::from_binary(&level.to_binary()).unwrap(), level);
    assert!(SceneData::from_text("pragma-scene 1\nentity 0 {\n override 0 a \"\" 1\n}\n").is_err());
}

#[test]
fn bad_prefabs_are_errors() {
    let mut lib = library();
    // Cycle: a contains b contains a.
    let mut a = SceneData::new();
    a.entities.push(SceneEntity::new(0).with_child(1));
    a.entities
        .push(SceneEntity::new(1).with_prefab(PrefabInstance::new("b")));
    let mut b = SceneData::new();
    b.entities.push(SceneEntity::new(0).with_child(1));
    b.entities
        .push(SceneEntity::new(1).with_prefab(PrefabInstance::new("a")));
    lib.insert("a", a).unwrap();
    lib.insert("b", b).unwrap();
    let mut level = SceneData::new();
    level
        .entities
        .push(SceneEntity::new(0).with_prefab(PrefabInstance::new("a")));
    assert!(matches!(
        lib.expand(&level),
        Err(SceneError::PrefabCycle { .. })
    ));

    let mut level = SceneData::new();
    level
        .entities
        .push(SceneEntity::new(0).with_prefab(PrefabInstance::new("nope")));
    assert!(matches!(
        lib.expand(&level),
        Err(SceneError::UnknownPrefab { .. })
    ));

    // Two roots.
    let mut two = SceneData::new();
    two.entities.push(SceneEntity::new(0));
    two.entities.push(SceneEntity::new(1));
    assert!(matches!(
        lib.insert("two", two),
        Err(SceneError::PrefabRoots { roots: 2, .. })
    ));

    // Overrides on a missing entity, component or path.
    for over in [
        Override::new(7, "pragma.Name", "", Value::Bool(true)),
        Override::new(0, "game.Missing", "x", Value::Bool(true)),
        Override::new(0, "pragma.Name", "x.y", Value::Bool(true)),
    ] {
        let mut level = SceneData::new();
        level
            .entities
            .push(SceneEntity::new(0).with_prefab(PrefabInstance::new("gun").with_override(over)));
        assert!(
            matches!(lib.expand(&level), Err(SceneError::PrefabOverride { .. })),
            "{level:?}"
        );
    }
}

#[test]
fn expansion_is_bounded() {
    // Each level holds two instances of the next: 2^12 entities from a 13-line library.
    let mut lib = PrefabLibrary::new().with_max_entities(1000);
    let mut leaf = SceneData::new();
    leaf.entities.push(SceneEntity::new(0));
    lib.insert("p0", leaf).unwrap();
    for i in 1..13 {
        let mut level = SceneData::new();
        level
            .entities
            .push(SceneEntity::new(0).with_child(1).with_child(2));
        for id in 1..=2 {
            level
                .entities
                .push(SceneEntity::new(id).with_prefab(PrefabInstance::new(format!("p{}", i - 1))));
        }
        lib.insert(format!("p{i}"), level).unwrap();
    }
    let mut scene = SceneData::new();
    scene
        .entities
        .push(SceneEntity::new(0).with_prefab(PrefabInstance::new("p12")));
    assert!(matches!(
        lib.expand(&scene),
        Err(SceneError::PrefabTooLarge { .. })
    ));
    let shallow = PrefabLibrary::new().with_max_depth(0);
    let mut s = SceneData::new();
    s.entities
        .push(SceneEntity::new(0).with_prefab(PrefabInstance::new("x")));
    assert!(matches!(
        shallow.expand(&s),
        Err(SceneError::PrefabTooLarge { .. })
    ));
}
