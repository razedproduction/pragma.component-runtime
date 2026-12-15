//! The derive, field paths, metadata enforcement and the registry over a `World`.

use pragma_math::{Quat, Vec3, Vec4};
use pragma_runtime_core::Name;
use pragma_runtime_core::pragma_ecs::World;
use pragma_runtime_reflect::{
    PrimitiveKind, Reflect, ReflectError, ReflectPath, TypeKind, TypeRegistry, Value,
};
use proptest::prelude::*;

/// A test component.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Body", version = 3)]
struct Body {
    /// Where it is.
    #[reflect(unit = "m")]
    position: Vec3,
    rotation: Quat,
    #[reflect(min = 0.0, max = 10.0, step = 0.1)]
    mass: f32,
    #[reflect(read_only)]
    id: u32,
    #[reflect(hidden, label = "Debug tag", tooltip = "internal")]
    tag: String,
    #[reflect(color)]
    tint: Vec4,
    shape: Shape,
    #[reflect(min = 0, max = 5)]
    levels: Vec<u8>,
    target: Option<Inner>,
    #[reflect(skip)]
    cache: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Shape")]
enum Shape {
    Point,
    Sphere { radius: f32 },
    Box(Vec3, #[reflect(read_only)] bool),
}

#[derive(Debug, Clone, PartialEq, Default, Reflect)]
#[reflect(name = "test.Inner")]
struct Inner {
    hp: i32,
}

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Unit")]
struct Unit;

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Wrap")]
struct Wrap<T>(T);

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(name = "test.Locked", read_only)]
struct Locked(u32);

fn body() -> Body {
    Body {
        position: Vec3::new(1.0, 2.0, 3.0),
        rotation: Quat::IDENTITY,
        mass: 1.0,
        id: 7,
        tag: "a".into(),
        tint: Vec4::ONE,
        shape: Shape::Point,
        levels: vec![1, 2],
        target: None,
        cache: vec![9],
    }
}

#[test]
fn type_info_describes_fields_and_metadata() {
    let info = Body::type_info();
    assert_eq!(info.name(), "test.Body");
    assert_eq!(info.version(), 3);
    assert_eq!(info.doc(), Some("A test component."));
    let names: Vec<_> = info.fields().iter().map(|f| f.name()).collect();
    assert_eq!(
        names,
        [
            "position", "rotation", "mass", "id", "tag", "tint", "shape", "levels", "target"
        ]
    );
    let position = info.field("position").expect("position");
    assert_eq!(position.meta().unit(), Some("m"));
    assert_eq!(position.meta().tooltip(), Some("Where it is."));
    assert_eq!(position.ty().name(), "math.Vec3");
    let mass = info.field("mass").expect("mass");
    assert_eq!(mass.meta().range(), Some((0.0, 10.0)));
    assert_eq!(mass.meta().step(), Some(0.1));
    assert!(info.field("id").expect("id").meta().is_read_only());
    let tag = info.field("tag").expect("tag").meta();
    assert!(tag.is_hidden());
    assert_eq!(tag.label(), Some("Debug tag"));
    assert_eq!(tag.tooltip(), Some("internal"));
    assert!(info.field("tint").expect("tint").meta().is_color());
    assert!(matches!(
        info.field("levels").expect("levels").ty().kind(),
        TypeKind::List { .. }
    ));
    assert!(
        matches!(info.field("target").expect("target").ty().kind(), TypeKind::Option { some } if some().name() == "test.Inner")
    );
    assert!(matches!(
        u8::type_info().kind(),
        TypeKind::Primitive(PrimitiveKind::U8)
    ));

    let shape = Shape::type_info();
    let variants: Vec<_> = shape.variants().iter().map(|v| v.name()).collect();
    assert_eq!(variants, ["Point", "Sphere", "Box"]);
    assert!(shape.variant("Box").expect("Box").is_tuple());
    assert_eq!(
        shape
            .variant("Sphere")
            .and_then(|v| v.field("radius"))
            .map(|f| f.name()),
        Some("radius")
    );
    assert_eq!(Wrap::<f32>::type_info().fields().len(), 1);
    assert!(Locked::type_info().is_read_only());
}

#[test]
fn values_round_trip_and_skip_takes_default() {
    let mut b = body();
    b.shape = Shape::Box(Vec3::X, true);
    b.target = Some(Inner { hp: -4 });
    let value = b.to_value();
    assert!(value.field("cache").is_none());
    let back = Body::from_value(&value).expect("from_value");
    assert_eq!(
        back,
        Body {
            cache: Vec::new(),
            ..b.clone()
        }
    );
    assert_eq!(Unit::from_value(&Unit.to_value()), Ok(Unit));
    assert_eq!(
        Wrap::<String>::from_value(&Wrap("x".to_owned()).to_value()),
        Ok(Wrap("x".into()))
    );
    // A partial struct value keeps the other fields.
    let mut c = body();
    c.apply(&Value::Struct(vec![("mass".into(), Value::F32(5.0))]))
        .expect("apply");
    assert_eq!(
        c,
        Body {
            mass: 5.0,
            ..body()
        }
    );
    // Missing fields are an error for from_value.
    assert!(matches!(
        Inner::from_value(&Value::Struct(vec![])),
        Err(ReflectError::MissingField {
            ty: "test.Inner",
            field: "hp"
        })
    ));
}

#[test]
fn paths_typed_and_dynamic() {
    let mut b = body();
    assert_eq!(*b.path::<f32>("position.y").expect("y"), 2.0);
    assert_eq!(b.get_path("levels[1]"), Ok(Value::U64(2)));
    assert!(matches!(
        b.path::<u32>("position.y"),
        Err(ReflectError::TypeMismatch { .. })
    ));
    assert!(matches!(
        b.get_path("position.w"),
        Err(ReflectError::NoSuchField { .. })
    ));
    assert!(matches!(
        b.get_path("levels[9]"),
        Err(ReflectError::NoSuchField { .. })
    ));
    assert!(matches!(
        b.get_path("target.0"),
        Err(ReflectError::NoSuchField { .. })
    ));
    assert!(matches!(
        b.get_path("a..b"),
        Err(ReflectError::InvalidPath { .. })
    ));
    assert_eq!(b.get_path(""), Ok(b.to_value()));

    // Enum: fields of the current variant only; switching variants.
    assert!(b.get_path("shape.radius").is_err());
    let old = b
        .set_path(
            "shape",
            &Value::Enum {
                variant: "Sphere".into(),
                fields: vec![("radius".into(), Value::F32(2.0))],
            },
        )
        .expect("switch");
    assert_eq!(old, Value::unit_variant("Point"));
    assert_eq!(b.shape, Shape::Sphere { radius: 2.0 });
    b.set_path("shape.radius", &Value::F64(3.0))
        .expect("radius");
    assert_eq!(b.shape, Shape::Sphere { radius: 3.0 });
    assert_eq!(
        (&b as &dyn Reflect)
            .reflect_path("shape")
            .expect("shape")
            .variant(),
        Some("Sphere")
    );

    // Option: building Some, then writing into it, then clearing.
    b.set_path(
        "target",
        &Value::Option(Some(Box::new(Value::Struct(vec![(
            "hp".into(),
            Value::I64(3),
        )])))),
    )
    .expect("some");
    b.set_path("target.0.hp", &Value::I64(4)).expect("hp");
    assert_eq!(b.target, Some(Inner { hp: 4 }));
    b.set_path("target", &Value::Option(None)).expect("none");
    assert_eq!(b.target, None);

    // Lists: elements and replacement.
    b.set_path("levels[0]", &Value::U64(5)).expect("level");
    b.set_path("levels", &Value::List(vec![Value::U64(0); 3]))
        .expect("levels");
    assert_eq!(b.levels, [0, 0, 0]);
    assert_eq!(
        (&b as &dyn Reflect)
            .reflect_path("levels")
            .expect("levels")
            .element_count(),
        Some(3)
    );

    // Raw mutable access.
    *b.path_mut::<f32>("rotation.w").expect("w") = 0.5;
    assert_eq!(b.rotation.w, 0.5);
}

#[test]
fn metadata_is_enforced_and_writes_are_atomic() {
    let mut b = body();
    assert!(matches!(
        b.set_path("id", &Value::U64(1)),
        Err(ReflectError::ReadOnly { .. })
    ));
    assert!(matches!(
        b.set_path("mass", &Value::F32(11.0)),
        Err(ReflectError::OutOfRange {
            min: 0.0,
            max: 10.0,
            ..
        })
    ));
    // The range of a list field applies to its elements.
    assert!(matches!(
        b.set_path("levels[0]", &Value::U64(6)),
        Err(ReflectError::OutOfRange { .. })
    ));
    // A read-only field inside an enum variant.
    b.shape = Shape::Box(Vec3::ZERO, false);
    assert!(matches!(
        b.set_path("shape.1", &Value::Bool(true)),
        Err(ReflectError::ReadOnly { .. })
    ));
    b.set_path("shape.0.x", &Value::F32(1.0)).expect("x");
    // A read-only type.
    let mut locked = Locked(1);
    assert!(matches!(
        locked.set_path("0", &Value::U64(2)),
        Err(ReflectError::ReadOnly { .. })
    ));
    assert!(matches!(
        locked.set_path("", &Value::U64(2)),
        Err(ReflectError::ReadOnly { .. })
    ));
    // Integers out of the type's range and wrong shapes.
    let mut inner = Inner::default();
    assert!(inner.set_path("hp", &Value::I64(i64::MAX)).is_err());
    assert!(inner.set_path("hp", &Value::String("x".into())).is_err());
    // A failing struct write restores what it had written.
    let before = b.clone();
    let bad = Value::Struct(vec![
        ("mass".into(), Value::F32(2.0)),
        ("nope".into(), Value::Bool(true)),
    ]);
    assert!(b.set_path("", &bad).is_err());
    assert_eq!(b, before);
    // The path write enforces metadata only on the target path, not on whole-value apply.
    b.apply(&Value::Struct(vec![("mass".into(), Value::F32(100.0))]))
        .expect("apply");
    assert_eq!(b.mass, 100.0);
}

#[test]
fn registry_names_and_duplicates() {
    let mut types = TypeRegistry::with_core_types();
    assert!(types.get("math.Vec3").is_some());
    assert!(types.get("pragma.Name").is_some_and(|r| r.is_component()));
    types.register::<Body>().expect("register");
    types.register_component::<Body>().expect("upgrade");
    types.register_component::<Body>().expect("again");
    assert!(types.get("test.Body").is_some_and(|r| r.is_component()));
    assert_eq!(types.get_of::<Body>().map(|r| r.name()), Some("test.Body"));

    #[derive(Reflect)]
    #[reflect(name = "test.Body")]
    struct Impostor;
    assert!(matches!(
        types.register::<Impostor>(),
        Err(ReflectError::DuplicateName {
            name: "test.Body",
            ..
        })
    ));

    #[derive(Reflect)]
    #[reflect(name = "bad name")]
    struct Bad;
    assert!(matches!(
        types.register::<Bad>(),
        Err(ReflectError::InvalidTypeName { .. })
    ));

    // Registration order is kept.
    let last = types.iter().last().map(|r| r.name());
    assert_eq!(last, Some("test.Body"));
}

#[test]
fn components_of_an_entity_through_the_registry() {
    let mut world = World::new();
    TypeRegistry::update(&mut world, |types| {
        types.register_component::<Body>()?;
        types.register_component::<Locked>()?;
        types.register::<Inner>()
    })
    .expect("update");
    let types = TypeRegistry::from_world(&world);

    let e = world
        .spawn_bundle((Name::new("crate"), body(), Locked(1), 5_u64))
        .expect("spawn");
    let names: Vec<_> = types.components_of(&world, e).map(|r| r.name()).collect();
    assert_eq!(names, ["pragma.Name", "test.Body", "test.Locked"]);

    assert_eq!(
        types.read_field(&world, e, "pragma.Name", ""),
        Ok(Value::from("crate"))
    );
    let old = types
        .write_field(&mut world, e, "test.Body", "position.x", &Value::F32(9.0))
        .expect("write");
    assert_eq!(old, Value::F32(1.0));
    assert_eq!(world.get::<Body>(e).map(|b| b.position.x), Some(9.0));
    // Undo: write the old value back.
    types
        .write_field(&mut world, e, "test.Body", "position.x", &old)
        .expect("undo");
    assert_eq!(world.get::<Body>(e).map(|b| b.position.x), Some(1.0));

    assert!(matches!(
        types.write_field(&mut world, e, "test.Body", "mass", &Value::F32(-1.0)),
        Err(ReflectError::OutOfRange { .. })
    ));
    assert!(matches!(
        types.write_field(&mut world, e, "test.Locked", "0", &Value::U64(2)),
        Err(ReflectError::ReadOnly { .. })
    ));
    assert!(matches!(
        types.reflect_mut(&mut world, e, "test.Locked"),
        Err(ReflectError::ReadOnly { .. })
    ));
    assert!(matches!(
        types.remove_component(&mut world, e, "test.Locked"),
        Err(ReflectError::ReadOnly { .. })
    ));
    assert!(matches!(
        types.reflect(&world, e, "test.Inner"),
        Err(ReflectError::NotAComponent { .. })
    ));
    assert!(matches!(
        types.reflect(&world, e, "nope"),
        Err(ReflectError::UnknownType { .. })
    ));

    // Remove and insert by name.
    let removed = types
        .remove_component(&mut world, e, "test.Body")
        .expect("remove");
    assert!(removed.is_some());
    assert!(matches!(
        types.read_field(&world, e, "test.Body", ""),
        Err(ReflectError::MissingComponent {
            component: "test.Body",
            ..
        })
    ));
    let previous = types
        .insert_component(&mut world, e, "test.Body", removed.as_ref().expect("value"))
        .expect("insert");
    assert_eq!(previous, None);
    assert_eq!(
        world.get::<Body>(e).map(|b| b.position),
        Some(Vec3::new(1.0, 2.0, 3.0))
    );
    assert_eq!(
        types
            .remove_component(&mut world, e, "pragma.Name")
            .expect("remove name"),
        Some(Value::from("crate"))
    );

    world.despawn(e).expect("despawn");
    assert_eq!(types.components_of(&world, e).count(), 0);
    assert!(matches!(
        types.reflect(&world, e, "test.Body"),
        Err(ReflectError::NoSuchEntity { .. })
    ));
}

fn arb_inner() -> impl Strategy<Value = Inner> {
    any::<i32>().prop_map(|hp| Inner { hp })
}

fn arb_shape() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Point),
        (-1e6f32..1e6).prop_map(|radius| Shape::Sphere { radius }),
        ((-1e3f32..1e3), any::<bool>()).prop_map(|(x, b)| Shape::Box(Vec3::splat(x), b)),
    ]
}

proptest! {
    #[test]
    fn to_value_from_value_round_trips(
        shape in arb_shape(),
        target in proptest::option::of(arb_inner()),
        levels in proptest::collection::vec(any::<u8>(), 0..8),
        mass in -1e6f32..1e6,
        tag in ".{0,12}",
    ) {
        let b = Body { shape, target, levels, mass, tag, ..body() };
        let back = Body::from_value(&b.to_value());
        prop_assert_eq!(back, Ok(Body { cache: Vec::new(), ..b.clone() }));
        // Applying a value onto another body gives the same body.
        let mut other = body();
        other.apply(&b.to_value()).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(other, Body { cache: vec![9], ..b });
    }

    #[test]
    fn field_paths_parse_or_fail_cleanly(path in "[a-z0-9\\.\\[\\]]{0,16}") {
        let b = body();
        // Never panics; either a value or a typed error.
        let _ = b.get_path(&path);
    }
}
