# Performance

Status: **design** (M0). The targets below are what each milestone measures and the bench gate
(M8) then guards. They are design targets, not measurements; every number that lands here
later comes with its machine, command and A/B rounds, as in pragma.core's `docs/perf.md`.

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
