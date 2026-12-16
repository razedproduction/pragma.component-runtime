//! Text against binary: encode and decode time, and size, of a scene of 20 000 entities with a
//! name, a transform and a few game components (DECISIONS #52).
#![allow(missing_docs, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use criterion::{Criterion, criterion_group, criterion_main};
use pragma_runtime_scene::SceneData;
use pragma_runtime_scene::SceneEntity;
use pragma_runtime_scene::reflect::Value;
use std::hint::black_box;

fn vec3(x: f32, y: f32, z: f32) -> Value {
    Value::Struct(vec![
        ("x".into(), Value::F32(x)),
        ("y".into(), Value::F32(y)),
        ("z".into(), Value::F32(z)),
    ])
}

fn scene(n: u64) -> SceneData {
    let mut scene = SceneData::new();
    for i in 0..n {
        let f = i as f32;
        let transform = Value::Struct(vec![
            (
                "translation".into(),
                vec3(f * 0.37, f * 0.11 - 3.0, f.sin() * 10.0),
            ),
            (
                "rotation".into(),
                Value::Struct(vec![
                    ("x".into(), Value::F32(0.0)),
                    ("y".into(), Value::F32(0.0)),
                    ("z".into(), Value::F32(0.0)),
                    ("w".into(), Value::F32(1.0)),
                ]),
            ),
            ("scale".into(), vec3(1.0, 1.0, 1.0)),
        ]);
        let mut e = SceneEntity::new(i)
            .with_component("pragma.Name", Value::String(format!("enemy {i}")))
            .with_component("pragma.Transform", transform)
            .with_component(
                "game.Health",
                Value::Struct(vec![
                    ("hp".into(), Value::F32(100.0 - f % 7.0)),
                    ("max".into(), Value::F32(100.0)),
                ]),
            )
            .with_component(
                "game.Ai",
                Value::Enum {
                    variant: "Patrol".into(),
                    fields: vec![("leg".into(), Value::U64(i % 4))],
                },
            )
            .with_component(
                "game.Target",
                Value::Struct(vec![("who".into(), Value::Option(None))]),
            );
        if i > 0 && i % 10 != 0 {
            e = e.with_child(i - 1);
        }
        scene.entities.push(e);
    }
    scene
}

fn bench(c: &mut Criterion) {
    let scene = scene(20_000);
    let text = scene.to_text();
    let binary = scene.to_binary();
    eprintln!(
        "size: text {} bytes, binary {} bytes",
        text.len(),
        binary.len()
    );
    let mut group = c.benchmark_group("scene encodings (20k entities)");
    group.sample_size(10);
    group.bench_function("to_text", |b| b.iter(|| black_box(scene.to_text())));
    group.bench_function("from_text", |b| {
        b.iter(|| black_box(SceneData::from_text(black_box(&text)).unwrap()))
    });
    group.bench_function("to_binary", |b| b.iter(|| black_box(scene.to_binary())));
    group.bench_function("from_binary", |b| {
        b.iter(|| black_box(SceneData::from_binary(black_box(&binary)).unwrap()))
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
