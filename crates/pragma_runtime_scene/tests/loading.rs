//! Asynchronous loading through the frame, the instantiation step and checkpoints.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::time::Duration;

use pragma_runtime_scene::app::core::pragma_core::prelude::{AsyncConfig, Executor};
use pragma_runtime_scene::app::core::pragma_ecs::World;
use pragma_runtime_scene::app::core::{FrameInput, Name};
use pragma_runtime_scene::app::{App, AppConfig};
use pragma_runtime_scene::reflect::TypeRegistry;
use pragma_runtime_scene::transform::TransformModule;
use pragma_runtime_scene::{
    Capture, CheckpointConfig, Checkpoints, LoadMode, LoaderConfig, SceneData, SceneEntity,
    SceneError, SceneLoader, SceneModule, SceneQueue, SceneSource, save_to_string,
};

fn app() -> App {
    let mut app = App::builder(AppConfig::default().with_workers(2))
        .unwrap()
        .module(TransformModule::default())
        .unwrap()
        .module(SceneModule)
        .unwrap()
        .build()
        .unwrap();
    app.start().unwrap();
    app
}

const TEXT: &str = "pragma-scene 1\nentity 0 {\n  component pragma.Name \"loaded\"\n  children [1]\n}\nentity 1 {\n}\n";

#[test]
fn a_scene_loads_asynchronously_and_enters_at_the_step() {
    let mut app = app();
    let executor = Executor::new(app.pool(), AsyncConfig::default()).unwrap();
    let mut loader = SceneLoader::new(LoaderConfig::default());
    let good = loader
        .request(&executor, SceneSource::Text(TEXT.into()))
        .unwrap();
    let bad = loader
        .request(&executor, SceneSource::Text("nonsense".into()))
        .unwrap();
    let binary = loader
        .request(
            &executor,
            SceneSource::Binary(SceneData::from_text(TEXT).unwrap().to_binary()),
        )
        .unwrap();
    {
        let queue = app.world_mut().resource_mut::<SceneQueue>().unwrap();
        queue.expect(good, LoadMode::Add);
        queue.expect(bad, LoadMode::Add);
        queue.expect(binary, LoadMode::Add);
    }
    let mut input = FrameInput::new();
    let mut now = Duration::ZERO;
    let mut outcomes = Vec::new();
    for _ in 0..2000 {
        now += Duration::from_millis(16);
        input.clear();
        input.now = now;
        loader.poll(&mut input);
        app.frame(&mut input).unwrap();
        outcomes.extend(
            app.world_mut()
                .resource_mut::<SceneQueue>()
                .unwrap()
                .take_done(),
        );
        if outcomes.len() == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(outcomes.len(), 3);
    outcomes.sort_by_key(|(id, _)| *id);
    assert!(outcomes[0].1.is_ok());
    assert!(matches!(outcomes[1].1, Err(SceneError::Parse(_))));
    assert!(outcomes[2].1.is_ok());
    assert_eq!(outcomes[0].0, good);
    // Two good loads, two entities each; the failed one added nothing.
    assert_eq!(app.world().len(), 4);
    assert_eq!(loader.in_flight(), 0);
}

#[test]
fn the_loader_enforces_its_limits() {
    let app = app();
    let executor = Executor::new(app.pool(), AsyncConfig::default()).unwrap();
    let mut loader = SceneLoader::new(
        LoaderConfig::default()
            .with_max_in_flight(1)
            .with_max_source_bytes(100),
    );
    assert!(matches!(
        loader.request(&executor, SceneSource::Text("x".repeat(101))),
        Err(SceneError::SourceTooLarge {
            bytes: 101,
            max: 100
        })
    ));
    loader
        .request(&executor, SceneSource::Text(TEXT.into()))
        .unwrap();
    assert!(matches!(
        loader.request(&executor, SceneSource::Text(TEXT.into())),
        Err(SceneError::LoaderBusy { max: 1 })
    ));
}

#[test]
fn queued_scenes_enter_in_order_and_failures_are_outcomes() {
    let mut app = app();
    let mut good = SceneData::new();
    good.entities.push(SceneEntity::new(0));
    let mut bad = SceneData::new();
    bad.entities.push(SceneEntity::new(0).with_child(9));
    let queue = app.world_mut().resource_mut::<SceneQueue>().unwrap();
    queue.enqueue(good.clone(), LoadMode::Add);
    queue.enqueue(bad, LoadMode::Add);
    queue.enqueue(good, LoadMode::Replace);
    app.frame(&mut FrameInput::at(Duration::from_millis(16)))
        .unwrap();
    let done = app
        .world_mut()
        .resource_mut::<SceneQueue>()
        .unwrap()
        .take_done();
    assert_eq!(done.len(), 3);
    assert!(done[0].1.is_ok() && done[1].1.is_err() && done[2].1.is_ok());
    assert_eq!(app.world().len(), 1); // Replace removed the first
}

#[test]
fn checkpoints_restore_and_write_recovery_files() {
    let mut world = World::new();
    TypeRegistry::update(&mut world, |t| {
        pragma_runtime_scene::transform::register_types(t)?;
        pragma_runtime_scene::register_types(t)
    })
    .unwrap();
    let types = TypeRegistry::from_world(&world);
    let e = world.spawn_bundle((Name::new("a"),)).unwrap();
    let mut cps = Checkpoints::new(CheckpointConfig::default().with_max_checkpoints(2));
    assert!(cps.restore_latest(&mut world, &types).unwrap().is_none());
    cps.push(&world, &types, "one").unwrap();
    world.insert(e, Name::new("b")).unwrap();
    cps.push(&world, &types, "two").unwrap();
    world.insert(e, Name::new("c")).unwrap();
    cps.push(&world, &types, "three").unwrap();
    assert_eq!(
        cps.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
        ["two", "three"]
    );
    world.insert(e, Name::new("broken")).unwrap();
    cps.restore_latest(&mut world, &types).unwrap();
    assert_eq!(world.get::<Name>(e).map(Name::as_str), Some("c"));

    let dir = std::env::temp_dir().join(format!("pragma-recovery-{}", std::process::id()));
    let path = cps
        .write_recovery_file(&world, &types, &dir, "crash-1")
        .unwrap();
    assert!(path.ends_with("crash-1.recovery.pscene"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        save_to_string(&world, &types, Capture::World).unwrap().0
    );
    for bad in ["", "../save", "a/b", "x.y"] {
        assert!(matches!(
            cps.write_recovery_file(&world, &types, &dir, bad),
            Err(SceneError::InvalidRecoveryName { .. })
        ));
    }
    let small = Checkpoints::new(CheckpointConfig::default().with_max_recovery_entities(0));
    assert!(matches!(
        small.write_recovery_file(&world, &types, &dir, "x"),
        Err(SceneError::RecoveryTooLarge { .. })
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}
