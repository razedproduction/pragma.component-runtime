# Performance

Status: **M1.** The targets below are what each milestone measures and the bench gate (M8) then
guards. Every measured number comes with its machine and command (§4), as in pragma.core's
`docs/perf.md`.

## 1. Principles

- The runtime is overhead: the work is the game's and the components'. Its job is to add
  little, to keep the pool busy and to stay out of the way of the frame.
- Everything per frame is prepared at `build`/`start` (architecture §17); a warm frame allocates
  nothing in runtime code.
- O(changes), not O(world): propagation, extraction and hierarchy changes scale with what moved.
- No waiting on the frame thread for I/O; the render stage can overlap the next frame.

## 2. Targets

| Path | Target | Milestone |
|---|---|---|
| Runtime overhead of an empty frame, all phases, 0 fixed steps | ≤ 20 µs on 8 cores; ≤ 40 µs on 1 worker | M1 |
| Each additional fixed step of an empty `FixedUpdate` | ≤ 3 µs | M1 |
| Heap allocations in a warm frame (runtime code) | 0 | M1 |
| Supervisor bookkeeping per frame (no faults) | ≤ 1 µs + 20 ns per module | M2 |
| Quarantining a module (enable flags, no rebuild) | ≤ 50 µs, once | M2 |
| Propagation, static level of 100k entities | ≤ 10 µs (nothing changed) | M3 |
| Propagation, 10k of 100k entities moving, depth ≤ 8 | ≤ 1 ms on 8 cores | M3 |
| Scene instantiation, 10k entities × 5 components | ≤ 5 ms | M4 |
| Binary scene decode | ≥ 200 MB/s on one core | M4 |
| Hang monitor | 0 work on the frame path beyond the heartbeat stores | M2 |
| Pipelined frames, CPU-bound render | frame time ≈ max(simulation, render), not their sum | M7 |

## 3. Methodology

- **criterion** benches per hot path (`benches/` of each crate), release with `lto = "thin"`,
  `codegen-units = 1`, as the workspace profile sets.
- **A/B with a reference**, interleaved rounds, as pragma.core #34 and #41: the PR head against
  its `main` merge base in one job, so shared runners' drift cancels out; a regression over 10%
  beyond noise fails the gate (M8).
- **`runtime_sim`** ms per frame on 1, 2 and N workers, the same scenarios as the determinism
  suite, as pragma.core's `frame_sim`.
- **Allocation counting**: a counting global allocator in a test (as pragma.core `tests/alloc.rs`)
  over a warm window of frames, with and without a `tracing` subscriber.
- Numbers are reported with the machine (CPU, cores, OS), the command and min…max across rounds.

## 4. Measurements

### M1 (2026-12-10)

Machine: Intel Xeon @ 2.10 GHz, 4 vCPUs (a cloud container), Linux, toolchain 1.99.0, release
with the workspace's bench profile. Command: `cargo bench -p pragma_runtime_app --bench frame`
(criterion, the interval is criterion's 95 % confidence interval).

| Measurement | Result | Target |
|---|---|---|
| App without modules, 0 fixed steps (every phase empty, skipped) | 0.68–0.70 µs | — |
| A no-op system in every phase and one exclusive step, 0 fixed steps, 1 worker | 2.39–2.48 µs | ≤ 40 µs |
| The same on 3 workers (cores − 1; no 8-core machine was available) | 2.35–2.44 µs | ≤ 20 µs on 8 cores |
| The same with 1 fixed step / 4 fixed steps, 1 worker | 2.63–2.68 µs / 3.66–3.75 µs | — |
| Each additional fixed step of a no-op `FixedUpdate` ((4 steps − 0 steps) / 4) | ≈ 0.32 µs | ≤ 3 µs |
| Heap allocations in a warm frame (`tests/alloc.rs`, 500 frames, 1 and 4 workers, debug and release) | 0 | 0 |

`runtime_sim` (release, same machine, `runtime_sim --verify 1,2,4`): 100 000 bodies ≈ 4.1–4.3
ms per frame on 1, 2 and 4 workers — the slice's sequential systems (the wall bounce that sends
events, the census, the world hash over every body) dominate, so it is a determinism scenario,
not a scaling benchmark.

### E1 (2026-12-14): propagation

Same machine (4 vCPUs). Command: `cargo bench -p pragma_runtime_transform --bench propagation`
(criterion, 1 s warm-up, 3 s measurement; the interval is criterion's 95 % confidence interval).
The level is 1000 trees of 100 entities, depth ≤ 8.

| Measurement | 1 worker | 3 workers | Target |
|---|---|---|---|
| Static level of 100k entities (nothing changed) | 2.37–2.65 ms | 2.16–2.20 ms | ≤ 10 µs |
| 10k of 100k moving (100 trees), depth ≤ 8 | 2.62–2.72 ms | 2.80–2.90 ms | ≤ 1 ms on 8 cores |
| A chain of 256 levels whose root moves | 22.2–22.7 µs | 22.1–22.5 µs | — |

The static cost is almost all the per-frame repair pass, the fallback of pragma_ecs E4
(integration.md §2.1, DECISIONS #47): every `Parent` and every `Children` entry is checked each
frame for a plainly despawned parent or child — O(entities in the hierarchy). Recomputing 10k
moving entities adds ≈ 0.2 ms on top of it; with 100 roots the work is split into lanes, but at
this size the parallel split does not pay on 3 workers yet. The targets apply once E4 removes
the repair pass; until then the static-level target is **not met**, and the bench gate (M8)
starts from these numbers.
