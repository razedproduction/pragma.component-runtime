# Fault tolerance

Status: **design** (M0). Decisions: [DECISIONS.md](../DECISIONS.md) #16–#20, #32. Mechanisms are
described in [architecture.md](architecture.md) §11; this document is the contract.

Fault tolerance is a **mandatory property of every pragma component** (owner, 2026-12-08). Each
component contains its own faults (renderer §12, physics `docs/fault-tolerance.md`, UI §18); the
runtime is where what a component could not contain becomes a decision about the whole game.
For the runtime it means: **no fault in a system, a module or a component stops the game
silently, corrupts the world or hangs it without a diagnosis; every fault is contained to the
smallest unit, recovered or degraded, and reported, and when the game must stop, it stops in
order and leaves a report.**

## 1. Guarantees

| ID | Guarantee |
|---|---|
| RT1 | **No panic leaves the frame.** First line: no panics by construction (lints `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, as the ecosystem). Second line: a panic in a system, a module callback (`build`, `start`, `recover`, `stop`) or a pool task is caught (pragma.core `catch_unwind`, pragma_ecs `SystemPanicked`, the runtime around module callbacks) and becomes a `Fault` of the module it belongs to. Limits, stated: catching needs `panic = "unwind"`; with `panic = "abort"` only the first line and the crash report (RT7) hold. |
| RT2 | **Containment.** A fault is confined to the smallest unit that holds it: system → module → app. Other modules run normally; a quarantined optional module takes only its required dependents with it. |
| RT3 | **The world is never half-changed by a fault.** Structural changes are commands applied at sync points (pragma_ecs); a failed system's commands are discarded; the supervisor acts only between phases (architecture §11.3). A module restart never runs in the middle of a phase. |
| RT4 | **No silent hang.** Every wait in the runtime is bounded (stop timeouts, async results polled, never awaited in a frame). A phase that does not finish is detected by the hang monitor, named (phase, systems in flight, task labels) and, past the fatal threshold, turned into a crash report and an abort by policy. |
| RT5 | **Graceful degradation instead of failure** for resource faults: time budgets, memory, device loss, a full queue — the module lowers its quality or is quarantined; the frame continues. |
| RT6 | **Bounded resources.** Every queue and buffer the runtime owns has a capacity; growth beyond it is a reported fault, never an unbounded allocation or an abort; allocations whose size input sets use `try_reserve`. |
| RT7 | **Every crash leaves a report.** A panic writes a crash report before the process ends; a native crash is detected at the next start by the dirty-shutdown sentinel; repeated crashes start the game in safe mode. |
| RT8 | **Recoverable state.** Snapshots (scenes machinery) and the `FrameInput` record reproduce a session; a fault that inputs cause is reproduced exactly by replay (architecture §13). |
| RT9 | **Untrusted data is never trusted.** Scenes, prefabs, settings files, command lines and replays are parsed with limits and validated; a bad value is rejected with a warning and the previous or default value stays; a bad file never prevents the game from starting. |
| RT10 | **Everything is reported.** `RuntimeReport` lists every fault, its module, the recovery taken and counters; `Health` summarizes each module; `tracing` events carry details. Nothing is fixed silently. |

## 2. Fault model

| Class | Examples | Where caught | Default reaction |
|---|---|---|---|
| Configuration | duplicate module, missing dependency, dependency cycle, conflicting systems without order, invalid setting declaration | `App::build` | typed error before anything starts |
| Startup | a device or file cannot be acquired, a module's `start` fails or panics | `App::start` | optional: quarantine; essential: stop started modules in reverse, typed error |
| Software | a system returns an error or panics; a module callback panics; an internal invariant broken | phase run, supervisor | circuit breaker per module → quarantine / retry |
| Component | renderer device lost, a render feature failing, physics island divergence, audio device gone, UI handler panic | the component, then its integration module | the component recovers itself; the module reports; escalation only if it cannot |
| Resource | frame or module over its time budget; fixed-step overrun; out of memory; a full queue | frame loop, supervisor | degrade, drop time by policy, quarantine on OOM that persists |
| Hang | a phase or a module's `stop` that does not return | hang monitor | warning; past the fatal threshold, crash report + abort (policy) |
| Data | corrupt or hostile scene, prefab cycle, unknown component, bad settings file, truncated replay | scene loader, settings, replay reader | reject the item with a warning; defaults; opaque blobs for unknown types |
| Process | panic with `abort`, native crash, power loss | panic hook, sentinel | crash report; safe mode after repeated crashes |

## 3. Mechanisms

### 3.1 Attribution

Every system is registered under its module (`"module/system"`), and the runtime keeps a table
from system index to module, built at `build`. A `SystemFailed` / `SystemPanicked` from a
schedule, a `JobError::Panicked` from a module's pool task (via its `TaskLabel`) and a fault
reported by an integration module all resolve to a module id without string parsing in the
frame.

### 3.2 Circuit breaker and quarantine

- Per module: a ring of the last fault frames. `N` faults within `W` frames (defaults 3 / 120)
  open the breaker. A single fault closes nothing: the system just did not run in that frame,
  and pragma_ecs already skipped what was ordered after it.
- **Quarantine** (optional modules): the schedules of the affected phases are rebuilt without
  the module's systems — once, in `Last`, from the schedule shape cache, so toggling a module
  back is cheap. Its resources and entities stay. Dependents with a *required* dependency on it
  are quarantined too; *optional* dependents continue.
- `retry_module(name)` (API and console command) closes the breaker and re-adds the systems,
  after `recover` succeeds.

### 3.3 Recovery of essential modules

`Retry { backoff }`: call `recover` (default: `stop` + `start`) after 1, 2, 4… frames, up to the
limit (default 3). While recovering, the module's systems are disabled and its `Health` is
`Recovering`; the rest of the game runs, which for an essential module may mean a frozen
picture or silence, never a crash. When the limit is reached: `SafeMode` if configured, else
`Shutdown` with a crash report.

### 3.4 Time

- **Fixed-step overrun** is handled by the policy (architecture §7); `DropTime` cannot spiral.
- **`max_delta`** clamps a long frame.
- **Budgets** per phase and per module with hysteresis drive `Degradation` (architecture §11.5).
- **Hangs**: heartbeat + monitor (architecture §11.4). The monitor itself allocates nothing after
  start and holds no lock the frame takes.

### 3.5 Memory

- The runtime's own buffers are reserved at `build`/`start` and reused.
- Queues (commands from tools and the network, async results, warnings) have capacities; overflow
  drops the newest item and counts it, with a warning code, rather than growing in a frame.
- `RuntimeError::is_out_of_memory()` from any module or component is a fault of that module:
  the supervisor sends `Degradation::FreeMemory` first (caches trimmed), then quarantines if it
  repeats.

### 3.6 Crash path

- Panic hook (chained): writes the report described in architecture §11.6 into a buffer reserved
  at start, then to `crash/<timestamp>.txt` next to the user data, then calls the previous hook.
- Dirty-shutdown sentinel and consecutive crash counter → safe mode.
- What cannot be caught without `unsafe` (native faults, stack overflow) is stated, not hidden:
  the sentinel reports it at the next start.

### 3.7 Checkpoints

- A game can request snapshots at state boundaries (entering a level) and periodically; the
  supervisor's `SafeMode` and the editor can restore the last one.
- Before an orderly `Shutdown` caused by a fault, the runtime optionally writes a snapshot of
  registered types to a recovery file (best effort, bounded time), so the player's progress is
  not lost to an engine fault. It is never written over a save game.

### 3.8 Untrusted data

Limits (count, depth, bytes, string length) on every decoder; validation by type; a rejected
item is reported with its path (`scene.ron: entity 42 / game.Health / value`). Settings files
that do not parse are moved aside and replaced by defaults; command-line values that do not
parse are ignored with a warning.

## 4. Reporting

```rust
pub struct Fault {
    pub module: ModuleId,
    pub unit: FaultUnit,              // System(name) | Module | Component(kind) | Phase(phase)
    pub class: FaultClass,            // Software | Component | Resource | Hang | Data | …
    pub frame: Tick,
    pub action: RecoveryAction,       // None | Skipped | Quarantined | Retrying(n) | Degraded(l) | …
    pub code: WarningCode,            // stable number, documented
    pub message: FixedString<256>,    // no allocation in the frame
}
```

- `RuntimeReport::faults` holds the faults of the frame (bounded; overflow is counted);
  counters per module are cumulative.
- `Health` per module: `Ok`, `Degraded(level)`, `Recovering`, `Quarantined`, `Failed`.
- `tracing` `warn!`/`error!` with the same fields for logs.

## 5. Testing faults

`pragma_runtime_test` makes every row of §2 reproducible in a unit test:

| Injection | Asserts |
|---|---|
| `inject::system_panics("m/s", frame)` / `system_fails` | the frame completes, the fault is attributed to `m`, the breaker counts it, dependents keep running |
| `inject::start_fails("m")` (optional / essential) | quarantine and continue / reverse stop and the typed error |
| `inject::recover_fails("m", n)` | retries with backoff, then the configured final policy |
| `inject::phase_hangs(phase, duration)` | monitor warning with phase and system names; fatal path in a child process |
| `inject::oom("m")` (failing allocator, as pragma.core `tests/oom.rs`) | `FreeMemory` degradation, then quarantine; no abort |
| `inject::corrupt_file(kind)` | defaults or rejection with a warning; the app starts |
| `inject::component_fault(kind)` (through mock integration modules) | the component's own recovery is reported and not duplicated |

Every injection also checks that the world hash on 1 and N workers is still equal (faults that
inputs cause are deterministic), and the nightly soak run injects random faults for hours while
checking memory does not grow.

## 6. Limits

- `panic = "abort"`: no catching; crash report and sentinel only.
- A hung thread cannot be cancelled in safe Rust; the monitor reports and aborts by policy.
- An infallible allocation inside a dependency still aborts on OOM; budgets and capacities
  make this unlikely, not impossible.
- Native crashes are reported after the fact, not caught (DECISIONS #6, #20).
