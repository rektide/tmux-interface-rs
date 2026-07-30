---
type: Architecture audit + completion
title: "Stream3 — load-bearing operational contracts, the catalog side terra left thin, and the minimum slice"
description: An audit of the terra stream3 wave (stream3.gpt-5-6-terra.md + stream3-continued.gpt-5-6-terra.md) that separates the load-bearing operational contracts from the defensible-but-not-critical ones, then completes the catalog side terra introduced without developing (OutputControlPlan, CapabilityProbe, ProjectionCompleteness, ProjectionEffect, MalformedRowPolicy, EndPolicy). States the consumer experience of the resulting runtime, the contract-level falsification criteria, and the minimum executable slice (four slices, A+B+C+D) that proves the architecture against a replay transport. Written by ai:glm-5-2 — the integrative voice of the wave — applying the same attribution/correction discipline used in stream2-syn2.glm-5-2.md.
resource: /.design/command/stream3.glm-5-2.md
tags: [architecture, control-mode, streaming, runtime, catalog, audit, replay, state-machine, backpressure, projections, falsification]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: terra-stream3
    resource: /.design/command/stream3.gpt-5-6-terra.md
    title: "Stream3 — executable session runtime: permits, transitions, and evidence"
    author: ai:gpt-5-6-terra
  - id: terra-stream3-continued
    resource: /.design/command/stream3-continued.gpt-5-6-terra.md
    title: "Stream3 — protocol contracts for a bounded, attach-ready control session"
    author: ai:gpt-5-6-terra
  - id: converged-syn2
    resource: /.design/command/stream2-syn2.glm-5-2.md
    title: "Stream2 converged synthesis — catalog + runtime, honest projections, req/res as collect"
    author: ai:glm-5-2
  - id: parallel-converged-syn2
    resource: /.design/command/stream2-syn2.gpt-5-6-terra.md
    title: "Stream-native tmux control with catalog-resolved handles"
    author: ai:gpt-5-6-terra
  - id: stream2-review
    resource: /.design/command/stream2-review.gpt-5-6-terra.md
    title: "Review of the Stream2 syntheses"
    author: ai:gpt-5-6-terra
  - id: src-session
    resource: /src/control_mode/session.rs
    title: Current synchronous control-mode session
    author: project
  - id: src-parser
    resource: /src/control_mode/parser.rs
    title: Current control-mode framing parser
    author: project
  - id: src-notifications
    resource: /src/control_mode/notification.rs
    title: Current typed notification surface
    author: project
---

# Stream3 — load-bearing operational contracts, the catalog side terra left thin, and the minimum slice

The third wave of this design. [`stream.md`](stream.md) reframed (pump streams, API
batched). The [stream2 syntheses](stream2-syn2.glm-5-2.md) converged on the
strategic architecture (`SchemaCatalog` immutable + `SessionRuntime` mutable, honest
projections, `collect` as req/res projection). The terra stream3 wave
([`stream3.gpt-5-6-terra.md`](stream3.gpt-5-6-terra.md) +
[`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md)) then
specified the operational contracts the strategic architecture named but did not
pin down: permits, draining, output demand, projection evidence, replay.

This doc is **the third voice in the wave** — the integrative one. terra's stream3
is exhaustive and correct, but it treats every contract as equally load-bearing
and writes only the runtime side. Both gaps matter:

1. **Not every contract terra adds is load-bearing.** Some are defensible but
   speculative; promoting them to v1 expands the build surface without proportional
   risk reduction. An integrative audit needs to name which is which.
2. **The catalog side didn't get its turn.** terra introduces five pieces of
   catalog data (`OutputControlPlan`, `CapabilityProbe`, `ProjectionCompleteness`,
   `EventSpec.projection_effect`, `MalformedRowPolicy`/`EndPolicy`) without
   developing any of them. The runtime is over-specified relative to the catalog;
   this is the disease the wave started with on the reply side, repeating on the
   runtime side.

The doc's three jobs:

- **§2–3: audit terra's wave.** Name the load-bearing few; name the defensible
  rest. The load-bearing nine are affirmed with one falsifying test each. The
  defensible five are pruned to v2 with the trigger that promotes them.
- **§4: complete the catalog side.** Design the six pieces of catalog data terra
  introduced without developing. Each gets a concrete shape and a grounded
  source citation.
- **§5–7: state the consumer experience, the falsification discipline, and the
  minimum slice** (A+B+C+D) that proves the architecture against a replay
  transport.

**Provenance legend:**

- `[src]` — verified against `tmux-interface` source this session (`file:line`).
- `[inf]` — projection / opinion, not a verified fact.
- `[probe-needed]` — needs a focused tmux experiment before the contract is
  encoded.

Written by `ai:glm-5-2`, the same voice that wrote
[`stream2-syn2.glm-5-2.md`](stream2-syn2.glm-5-2.md). Where this doc diverges
from terra's stream3, it is me auditing a fellow traveller's thoroughness, not
replacing it. terra's stream3 stands as the operational specification; this doc
is its integration, pruning, and catalog-side completion.

---

## 0. Bottom line up front

1. **The architecture is settled.** No more re-litigating `SchemaCatalog` +
   `SessionRuntime`, `collect` as req/res projection, honest `ObjectState`, no
   request-to-event causation, global bounded ingress. The terra stream3 wave
   adds operational contracts on top; this doc does not reopen any of them.
2. **Of terra's ~15 operational contracts, nine are load-bearing; five are
   defensible but not critical for v1; the rest are reaffirmations of syn2.**
   §2 enumerates the nine; §3 prunes the five.
3. **The catalog side that didn't get its turn is six pieces of data**, each
   introduced by terra without a developed shape. §4 designs them. The short
   version: `OutputControlPlan`, `CapabilityProbe`, `ProjectionCompleteness`,
   `ProjectionEffect` (refined from syn2's four-variant taxonomy), and the
   carried-forward `MalformedRowPolicy`/`EndPolicy`. Each has a concrete
   `file:line` grounding.
4. **The minimum executable slice is four sub-slices, A+B+C+D.** A proves
   framing+admission+drain (no catalog required); B proves capability probe at
   attach; C proves output demand + output gap; D proves projection evidence
   with `Complete`/`Partial`. E (schema generation) is the leverage that
   follows, not a prerequisite. §7.
5. **The contract most likely to falsify is output-demand races** under a second
   attached tmux client. `refresh-client -f no-output` is global; the state
   machine manages *this client's* demand, not the server's. `[probe-needed]`.
   §6.

---

## 1. Where this doc sits

The wave's pattern, by author:

| author | voice | docs in the wave |
|---|---|---|
| **glm** (v1) | opens, reframes | [`stream.md`](stream.md) — "the pump streams, the API batched" |
| **glm, m3** | parallel elaborations | [`stream2.glm.md`](stream2.glm.md) (registry-as-runtime) / [`stream2.m3.md`](stream2.m3.md) (registry-as-substrate) |
| **gpt-5-6-terra** | reviews, prunes overclaims | [`stream2-review.gpt-5-6-terra.md`](stream2-review.gpt-5-6-terra.md) |
| **glm-5-2, gpt-5-6-terra** | first-order syntheses | [`stream2-syn.glm-5-2.md`](stream2-syn.glm-5-2.md) / [`stream2-syn.gpt-5-6-terra.md`](stream2-syn.gpt-5-6-terra.md) |
| **glm-5-2, gpt-5-6-terra** | converged syntheses | [`stream2-syn2.glm-5-2.md`](stream2-syn2.glm-5-2.md) / [`stream2-syn2.gpt-5-6-terra.md`](stream2-syn2.gpt-5-6-terra.md) |
| **gpt-5-6-terra** | operational specification | [`stream3.gpt-5-6-terra.md`](stream3.gpt-5-6-terra.md) + [`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md) |
| **glm-5-2** | **integrative audit + completion** | **this doc** |

The integrative voice in this wave has been glm-5-2's: synthesize, attribute,
correct itself when confronted (see syn2 §2's two retractions). That voice
applied to terra's stream3 produces this doc's three jobs: audit, complete the
catalog side, give the minimum slice.

The docs this doc depends on most heavily:

- **[`stream2-syn2.glm-5-2.md`](stream2-syn2.glm-5-2.md)** — the converged
  strategic baseline. This doc *extends* it, does not reopen it.
- **[`stream3.gpt-5-6-terra.md`](stream3.gpt-5-6-terra.md)** — the runtime-side
  operational specification. This doc audits §3–8 of it.
- **[`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md)**
  — the protocol-contracts continuation. This doc audits §1–3, §5–7 of it.

Everything below assumes the syn2 architecture as given.

---

## 2. The load-bearing nine (terra's critical moves, affirmed)

These are the operational contracts terra identified where the architecture
*fails* if the contract is not enforced. Each is affirmed with the falsifying
test — the replay trace that, if it fails, proves the contract is
un-enforceable as designed.

### 2.1 Permit transfer admission

> An accepted request owns a finite permit until it is terminal or cancelled
> before writing. The permit moves intact from API inbox → `pending` → active
> → terminal cleanup. — terra §3.2

**Why load-bearing.** A bounded `mpsc` is theater if work can leave the inbox
for an unbounded `VecDeque`. Today's `[src session.rs:201]` is exactly that
unbounded `VecDeque`. Without permit transfer, "SubmitError::Busy" bounds one
queue while another grows without limit.

**Falsifying test.** Submit 1000 requests into a 10-deep inbox; observe
whether accepted-but-pending memory grows without bound. If it does, admission
is theater.

### 2.2 `Draining` as a first-class state

> Drop a query handle mid-block: the consumer is gone, but tmux still emits
> rows until `%end`. The slot is held under `Draining` until the terminator;
> it does not become `Idle`. — terra §5

**Why load-bearing.** If the slot became `Idle` on drop, the next query's
`AwaitingBegin` would accept a `%begin` belonging to the dropped query's
block — routing corruption. The `[src parser.rs:30]` single `inflight` slot
makes this concrete: there is no second destination.

**Falsifying test.** Submit A, drop A's handle mid-block, submit B; assert
that B's first row is B's, not A's, and that B's `%begin` is observed only
after A's `%end`/`%error`.

### 2.3 Monotonic cancellation as a shared fact

> Drop sets `cancel_requested: AtomicBool` on the request's shared control
> record. The wake-up is a coalesced "look sooner"; it is not the cancellation
> itself. — terra §3.3

**Why load-bearing.** Drop-while-inbox-full must not hang. If cancellation is
*only* an inbox message, a full inbox strangles the drop's effect; the runtime
never learns. The atomic fact survives inbox contention.

**Falsifying test.** Fill the API inbox, then drop a handle whose request is
in `pending`. Assert the runtime observes the cancellation when it next
inspects that request, without waiting on inbox capacity.

### 2.4 Terminal control records separate from data queues

> Each handle has a bounded data mailbox plus a fixed-size terminal control
> record. The control record is not charged as queued data and is always
> writable. — terra §6

**Why load-bearing.** A full data queue cannot be allowed to swallow
`ConsumerTooSlow`, `SessionClosed`, or an `OutputGap`. The terminal slot is
reserved; terminal errors land there even when the queue is full.

**Falsifying test.** Fill a handle's data queue, then close the session.
Assert the handle observes `SessionClosed`, not a hang on the full queue.

### 2.5 Byte budgets not just item budgets

> A `%output` line can be megabytes. An item-count bound is not memory-bounded.
> Every heterogeneous-size queue has both `items` and `bytes`; the reader
> enforces `max_wire_line_bytes` *before* allocation. — terra §3, continued §3

**Why load-bearing.** Today's `[src session.rs:168]` uses `BufRead::lines()`
which constructs the entire line before any code sees it. A hostile or buggy
tmux emitting a 100MB line OOMs the library before framing runs.

**Falsifying test.** Feed a 100MB line through the reader; assert the reader
rejects it before allocating the full buffer, producing a typed
`ProtocolError::LineTooLong` and session death.

### 2.6 Strict framing grammar

> The parser is a state-indexed grammar. A malformed transition closes the
> session with `ProtocolError`; it is never reinterpreted as a row. — continued §2

**Why load-bearing.** Today's `[src parser.rs:30,69-138]` holds an
`in_block: bool` and treats every non-terminator line while true as body.
That cannot name `%end` outside a block as illegal — it silently ignores it.
The new grammar must close the session on illegal transitions, or positional
routing corrupts silently.

**Falsifying test.** Feed `%end` outside a block; assert the session dies
with `ProtocolError::UnexpectedFrame`, not silently resyncs.

### 2.7 Capability probe before any application operation

> `ControlSession::attach` returns `Live` only after startup framing, capability
> probe, and baseline output config complete. Application operations do not
> race the probe. — continued §1

**Why load-bearing.** The catalog cannot resolve `Unsupported` truthfully
without a capability snapshot. If `execute` is accepted before the probe
completes, an unsupported op reaches the wire and fails there instead of
failing pre-write with a typed result.

**Falsifying test.** Submit an op whose availability requires tmux ≥ 3.4
against a 3.2 tmux. Assert `Unsupported` is returned at resolve time, before
any write to tmux. The probe must have completed before resolve runs.

### 2.8 Output demand as a state machine, not a refcount

> Two watchers with different lifetimes; global `no-output` transitions
> `Disabled → Enabling → Enabled → Disabling`. A watcher becomes live only
> after the enable terminator + observation boundary. — terra §7, continued §6

**Why load-bearing.** Today's `[src session.rs:148-157]` decides output once
at construction and queues `refresh-client -f no-output` as a discarded job.
That cannot express two watchers with non-overlapping lifetimes, nor can it
serialize the toggle against the single positional reply slot. A refcount +
ad-hoc cmd stomps itself under concurrent watchers.

**Falsifying test.** First watcher enables; second watcher joins during
enable; first drops before enable ends. Assert: only one enable is written;
second becomes active at the recorded observation boundary; first receives
nothing.

### 2.9 Only complete snapshots create Fresh

> A dynamic-field row that selected 3 fields cannot overwrite a 35-field pane
> snapshot. `ReplySpec` declares `ProjectionCompleteness`; only `Complete`
> snapshots can publish `Fresh`. A refresh fence that observes a relevant
> event during the snapshot's flight publishes `Stale`, not `Fresh`. — terra §8

**Why load-bearing.** The projection store's value depends on what its fields
*are*. A 3-field dynamic row that publishes Fresh over a 35-field snapshot
silently overwrites 32 fields it never asked tmux to return. The catalog must
declare which `ReplySpec`s are complete; the projection store must consult
that declaration.

**Falsifying test.** Issue a 3-field dynamic pane query against an observed
pane; assert the projection does not flip to Fresh from the dynamic row.

---

These nine are the operational wave's load-bearing core. The architecture is
real when all nine pass their falsifying tests against a replay transport.
**Until they pass, no other stream3 contract matters — the runtime cannot be
trusted.**

---

## 3. The defensible five (where terra over-engineers for v1)

These are terra's moves I would *defer to v2*. Not wrong — terra's treatment is
defensible — but the complexity is out of proportion to the load they bear. A
simpler v1 design works; promote to terra's fuller design when production
evidence shows the simpler one is insufficient.

### 3.1 Three-worker topology (reader / writer / runtime)

**Terra's design (§4).** Three workers: stdout reader, stdin writer,
state-owning runtime loop. None of the three blocks another. The motivation:
the current pump owns both parser state and stdin, so a slow stdin write
prevents stdout consumption.

**Why defensible but not critical.** tmux's stdin is an OS pipe accepting
MB/s; a positional command is tens to low-hundreds of bytes; blocking is
microseconds. The failure mode terra guards against is real but rare.

**Simpler v1.** Two workers: a pump that owns stdout reading and runs the
sans-IO framing state machine, and a runtime that owns writer + state. The
runtime writes stdin inline with state transitions. The pump and runtime
communicate via the bounded wire inbox.

**Promote to three-worker when** measurement shows stdin writes delaying
stdout draining by more than ~1ms under realistic load. `[probe-needed]`

### 3.2 Writer-acknowledgement races

**Terra's design (§4.2).** Stdout can deliver `%begin` before the writer's
`Written` ack reaches the runtime. The state machine accepts this as proof
that the operation reached tmux and moves directly to `Streaming`. A late
`WriteFailed` after `%begin` is recorded for diagnostics but cannot reassign
the reply block.

**Why defensible but not critical.** The "partial stdin write" failure mode
is genuinely rare (pipe write failure mid-message). The simpler rule — *any*
writer failure kills the session as a transport fault — is fine for v1, and
it's what terra falls back to for the pre-`%begin` case anyway.

**Simpler v1.** Writer failure always terminates the session. The runtime
never accepts a `%begin` as proof of write; it waits for `Written` first.
This costs one round-trip of state-machine complexity for `Written` ordering
vs `%begin` ordering, but eliminates the diagnostics-only late-WriteFailed
path.

**Promote to terra's design when** production logs show false-positive
session deaths from late WriteFailed after `%begin`.

### 3.3 `StaleReason` enum

**Terra's design (continued §7).** `ObjectState::Stale { last_known:
Option<T>, reason: StaleReason }`, where `StaleReason` has six variants
(`Invalidation`, `RefreshRace`, `RefreshOverflow`, `UnknownEvent`,
`SessionInterrupted`, `CacheEvicted`).

**Why defensible but not critical.** The correction from syn2's `Stale(T)` to
`Stale { last_known: Option<T> }` is load-bearing — a stale-before-snapshot
must be representable. But the six-variant `reason` field is ergonomic
sugar: useful for diagnosis, not for correctness.

**Simpler v1.** `ObjectState::Stale { last_known: Option<T> }`. No reason
enum. Consumers who need to know *why* it's stale call `refresh()`; the
runtime's tracing logs the reason. Add the enum when consumers ask for it.

**Promote when** a downstream consumer (LSP, debug REPL) demonstrably needs
to branch on staleness reason.

### 3.4 The `Known` → `Fresh` rename

**Terra's design (continued §7).** Rename `Known(T)` to `Fresh(T)` to
prevent callers from reading an unjustified distributed-systems guarantee
into the type.

**Why defensible but not critical.** The rename communicates a weaker
guarantee, which is honest. But every consumer reading `Fresh(s)` will still
treat it as "current truth." The rename doesn't fix the misreading; the
docstring does. The rename has a real cost (churn against any in-flight
consumer code) and a small benefit (a slightly more honest name).

**Simpler v1.** Keep `Known(T)`. Put the "this is local evidence, not
linearizable truth" guarantee in the docstring and the catalog row. Revisit
the rename when there's evidence the docstring is being ignored.

**Promote when** a consumer ships a bug that traces to misreading `Known` as
a distributed-systems guarantee despite the docstring.

### 3.5 Bidirectional replay conformance

**Terra's design (continued §9).** Replay scripts must contain both inbound
wire observations and expected outbound encoded invocations.

**Why defensible but not critical.** Read-side replay (feed `WireItem`s,
assert runtime behavior) is critical — that's where most bugs live.
Write-side replay (assert specific invocations are written in specific order)
is nice-to-have, but most write-order bugs surface in read-side replay too
(via the wire items tmux sends back).

**Simpler v1.** Read-side replay only. The replay conformance matrix in
terra's stream3 §9 is largely readable as read-side assertions. Add
write-side when a bug escapes read-side coverage.

**Promote when** a write-order bug reaches production that read-side replay
could not have caught.

---

These five prunes cut terra's stream3 scope substantially without weakening
the architecture. **The nine load-bearing contracts stand; the five defensive
ones wait for evidence.** This is the integrative voice's job: not to add,
but to subtract where subtraction preserves correctness.

---

## 4. The catalog side that didn't get its turn

This is the section terra did not write. Across the two stream3 docs terra
introduces six pieces of catalog data without developing any of them:

| catalog data | introduced at | developed? |
|---|---|---|
| `OutputControlPlan` | terra §7 | named, not shaped |
| `CapabilityProbe` | continued §1.2 | named, not shaped |
| `ProjectionCompleteness` | terra §8.2 | enum shown, no contract |
| `EventSpec.projection_effect` | syn2 §3.1, refined continued §7 | four-variant taxonomy, no per-event taxonomy |
| `MalformedRowPolicy` | syn2 §3.1, carried forward | named, not shaped |
| `EndPolicy` | syn2 §3.1, carried forward | named, not shaped |

Each gets a concrete shape below, grounded in `[src]` where one is available.
The unifying observation: **the catalog side is to stream3 what the runtime
side was to stream2 — named but not designed.** This section closes that gap.

### 4.1 `OutputControlPlan`

**What it is.** Catalog data describing how to enable and disable global
`%output` on the attached tmux client.

**Source grounding.** Today's `[src session.rs:148-157]` queues
`refresh-client -f no-output` as a discarded `Msg::Job` at construction time.
The `-f` flag accepts format-variable-style names; `no-output` toggles
whether `%output` notifications are sent for that client.

**Shape.**

```rust
pub struct OutputControlPlan {
    /// Enable %output for the attached client (clears `no-output`).
    pub enable: InvocationSpec,
    /// Disable %output for the attached client (sets `no-output`).
    pub disable: InvocationSpec,
    /// Tmux version range + feature conditions under which this plan works.
    pub availability: Availability,
    /// Expected reply shape; usually an empty body between %begin and %end.
    pub reply_framing: ReplyFraming,
}
```

**Probe gap.** Whether `refresh-client -f output` (clearing `no-output`) is
the correct inverse, or whether the toggle is `refresh-client -f no-output`
re-issued with a negation, or whether the `-t` target is required for
control-mode clients — these are `[probe-needed]`. The catalog stores whichever
form the live-tmux probe establishes; the runtime's `OutputDemand` state
machine references the catalog entry, never the raw `refresh-client` form.

**Per-pane vs global.** The catalog declares one `OutputControlPlan` per
attached client (it is a client-global toggle). tmux 3.2+'s `%pause`/`%continue`
notifications (`[src notification.rs:76-81]`) may eventually permit per-pane
flow control; until a live experiment establishes their semantics, the plan
remains client-global. See §6's most-likely-to-falsify entry.

### 4.2 `CapabilityProbe`

**What it is.** Catalog data describing how the runtime establishes the
`Capabilities` snapshot at attach, before any application operation is
accepted.

**Source grounding.** The current crate has no capability probe — it relies
on `#[cfg(feature = "tmux_X_X")]` compile-time selection. terra's continued
§1.2 introduces the probe as catalog data but leaves its shape unspecified.

**Shape.**

```rust
pub struct CapabilityProbe {
    /// Probe invocation that returns a parseable version string.
    /// Most reliable form: `display-message -p "#{version}"`.
    pub version_probe: InvocationSpec,
    /// How to extract a `TmuxVersion` from the version_probe reply.
    pub version_parse: VersionParsePlan,
    /// Optional per-feature detection for capabilities not inferable from
    /// the version number alone. Usually empty; the catalog's
    /// `Availability` metadata handles the rest.
    pub feature_probes: Vec<FeatureProbe>,
}

pub enum VersionParsePlan {
    /// Parse a single-line reply as a tmux version string ("3.4", "3.3c", ...).
    SingleLine,
}

pub struct FeatureProbe {
    pub capability: Capability,
    pub probe: InvocationSpec,
    pub detect: ProbeDetectPlan,
}
```

**Why version + catalog is usually enough.** The catalog already declares
`Availability` (a `VersionRange` plus feature conditions) per entry. Given the
running tmux's version, the available-catalog view is
`entries.where(|e| e.availability.includes(version))`. Most capabilities fall
out without per-feature probes.

**Probe gap.** The exact `display-message -p "#{version}"` syntax (or
alternatives like `display-message -p '#{tmux_version}'`, `list-clients -F
'#{client_tmux_version}'`, or shell-piping `tmux -V`) is `[probe-needed]`.
The catalog stores whichever form works; the runtime drives the probe from
the catalog entry.

### 4.3 `ProjectionCompleteness`

**What it is.** Catalog data on `ReplySpec` declaring whether a successful
reply can publish `Fresh` on the projection store.

**Source grounding.** terra §8.2 introduces the enum. Today's de facto
"complete snapshot" is `[src variables/pane/pane.rs]`'s 35-field `Pane`
struct — but that fact lives nowhere in the type system; the projection
store has no way to know a 3-field dynamic row shouldn't overwrite it.

**Shape.**

```rust
pub enum ProjectionCompleteness {
    /// This reply cannot publish Fresh. E.g. raw lines, dynamic partial rows.
    NotASnapshot,
    /// This reply carries some fields of an object but not the complete set
    /// the projection store tracks. Cannot publish Fresh; can deliver rows
    /// to a caller. E.g. `PaneSchema::fields(&[PaneId, SessionName])`.
    Partial { object: ObjectKind },
    /// This reply carries every field the projection store tracks for the
    /// object. Can publish Fresh subject to refresh-fence tainting.
    /// E.g. the canonical `Pane` complete snapshot (35 fields today).
    Complete { object: ObjectKind, identity: FieldId },
}
```

**The contract between schema and projection store.** "Complete" is not a
fact about tmux — it's a fact about *what the projection store tracks*. The
schema declares the canonical complete field set; the projection store
references that declaration. A future schema that adds a tracked field to
`Pane` updates the complete set in lockstep with the projection store's
expectation. This is a small but real coupling; the catalog makes it first-class
rather than implicit.

**Operationally.** A `ReplySpec::Complete { object: ObjectKind::Pane,
identity: FieldId::PaneId }` is the only thing that can publish
`ObjectState::Known(T)` (or `Fresh(T)` per terra's rename — see §3.4). A
`Partial` reply can deliver rows to its caller but never publishes Fresh. A
`NotASnapshot` reply (e.g. raw lines) cannot even address an object in the
projection store.

### 4.4 `EventSpec.projection_effect` (refined)

**What it is.** Catalog data on `EventSpec` declaring how a parsed event
affects the projection store.

**Source grounding.** syn2 §3.1 introduced a four-variant taxonomy
(`Apply | MarkGone | MarkStale | InvalidateScope`). continued §7 elaborates
the *application rule* (any ambiguous observation during refresh → Stale) but
the taxonomy itself stays thin. Looking at `[src notification.rs:13-99]`,
the actual event payloads are richer than four variants capture:

| event | payload | what the store should do |
|---|---|---|
| `%window-renamed @window name` (`:41-43`) | complete new name | replace `name` on `@window`; entry stays Fresh |
| `%layout-change @window layout …` (`:53-62`) | complete layout | replace layout fields; entry stays Fresh |
| `%window-close @window` (`:32-34`) | window removed | entry becomes Gone |
| `%pane-mode-changed %pane` (`:73-75`) | id only, no mode | entry becomes Stale |
| `%sessions-changed` (`:20-22`) | bare invalidation | affected collection becomes Stale |
| `%window-pane-changed @window %pane` (`:35-40`) | active pane id only | partial — entry becomes Stale |

**Refined shape.**

```rust
pub enum ProjectionEffect {
    /// Replace named fields on the projected object; entry stays Fresh/Known.
    /// Catalog declares this only for events whose payload carries *complete*
    /// information for the named fields (e.g. %window-renamed carries the
    /// full new name; %layout-change carries the full new layout).
    ReplaceFields { fields: Vec<FieldReplacement> },

    /// Object was removed; entry becomes Gone.
    Remove,

    /// Object identity carried, no fields; entry becomes Stale.
    /// (e.g. %pane-mode-changed — we know it changed, not to what.)
    Invalidate,

    /// A scope of objects may have changed; affected entries become Stale.
    /// (e.g. %sessions-changed — invalidate the session collection.)
    InvalidateScope { scope: Scope },

    /// Event not interpreted by projection; no effect on store.
    /// (e.g. %pause/%continue until their flow-control semantics are proven.)
    None,
}

pub struct FieldReplacement {
    pub field: FieldId,
    pub extractor: FieldExtractor,  // how to pull the value from the event payload
}
```

**The conservative default.** An unrecognized field-carrying event is
`Invalidate` (Stale), not `ReplaceFields`. An event upgrades to
`ReplaceFields` only when the catalog declares it — and only for fields
whose payload is *complete*. terra's "any relevant event during refresh
fence → Stale" rule (continued §7.1) is the *refresh-time* rule; the
*steady-state* rule is what `ProjectionEffect` declares here. The two
compose: a `ReplaceFields` event between snapshots keeps the entry Fresh
in steady state, but taints a refresh fence in flight (no shared revision
proves the event's state precedes or follows the snapshot).

### 4.5 `MalformedRowPolicy` and `EndPolicy`

**What they are.** Catalog data on `ReplySpec` declaring malformed-row
behavior and block-terminator behavior. Carried forward from syn2 §3.1;
terra's stream3 references but does not develop them.

**Source grounding.** Today's behavior is per-command ad-hoc —
`[src typed.rs:96]` skips malformed lines for at least one command. A
uniformly-strict generated decoder would silently change that behavior. The
catalog makes the choice explicit and preserved.

**Shape.**

```rust
pub enum MalformedRowPolicy {
    /// Skip the malformed row; continue the stream.
    /// Preserves today's behavior for commands that currently skip.
    Skip,

    /// Fail the stream with QueryError::Decode; drain to block terminator.
    Fail,
}

pub enum EndPolicy {
    /// %end = success, %error = tmux error carrying the message string.
    /// The common case.
    Standard,

    /// Custom terminator semantics; reserved for the rare command whose
    /// %error payload is structured rather than a message string.
    Custom(CustomEndPlan),
}
```

**Migration audit.** Determining, per existing command, whether today's
behavior is `Skip` or `Fail` is an empirical catalog-population task. Slice D
(§7) does this for one command as proof; the long tail is Slice E's job.

---

These six pieces compose into a `ReplySpec` and `EventSpec` that the runtime
consults at every transition. The runtime-architecture side (terra's
stream3) is fully specified; with §4, the catalog-architecture side is too.
**The architecture is bilateral: runtime + catalog. Terra wrote the runtime
side; this section writes the catalog side.**

---

## 5. The consumer experience

terra writes the runtime from the inside. This section asks: what does it
*feel like* to write application code against this runtime? Where do the
typed errors land? Where are the readiness boundaries?

### 5.1 The canonical flows

```rust
// 1. Attach. The constructor blocks through startup → probe → baseline → Live.
//    ResourceLimits is the session budget; defaults are finite.
let session = ControlSession::attach(&target, ResourceLimits::default())?;

// 2. Execute a query. Rows arrive before %end; collect() is the projection.
//    Unsupported is returned at resolve time, before any write.
let panes: Vec<Pane> = session.execute_collect(
    ListPanes::all(),
    CollectLimit::default(),
)?;

//    or, streaming:
let mut rows = session.execute(ListPanes::all())?;   // QueryHandle<Pane>
while let Some(pane) = rows.recv()? {                 // recv, not next().await
    render(pane);
}                                                      // recv returns Ok(None) on %end

// 3. Watch pane output. PendingOutputWatch is the readiness boundary:
//    wait_ready returns only after the enable terminator is observed.
let pending = session.watch_output(pane_id)?;         // PendingOutputWatch
let mut output = pending.wait_ready()?;                // blocks until enabled
while let Some(item) = output.recv()? {
    match item {
        OutputItem::Chunk(bytes) => terminal.feed(&bytes),
        OutputItem::Gap { dropped_decoded_bytes, .. } => terminal.reset(),
    }
}

// 4. Observe a pane across its lifetime. The projection is fallible.
let pane = session.observe_pane(pane_id)?;
match pane.state() {
    ObjectState::Known(s) => render(s),
    ObjectState::Stale { last_known: Some(s) } => render_stale(s),  // v1: no reason
    ObjectState::Stale { last_known: None } => render_loading(),
    ObjectState::Unknown => { pane.refresh()?; }
    ObjectState::Gone => return,
}

// 5. Cancel. Drop the handle. The runtime drains to %end; the slot is not
//    freed until the terminator. Any subsequent rows are discarded.
drop(rows);

// 6. The edge hatch. execute_raw yields raw lines; no decoder plug-in.
let mut raw = session.execute_raw(
    Invocation::new("display-message", vec!["-p", "'#{version}'"]),
)?;
while let Some(line) = raw.recv()? { /* application-specific decode */ }
```

### 5.2 Properties that fall out

- **No hidden races.** Every flow has a defined boundary: `attach` returns
  when Live; `wait_ready` returns when enabled; `recv()?` returns `None`
  only on normal completion. The bilateral nature of control mode is opt-in
  via `subscribe`/`watch_*`/`observe_*`, not ambient.
- **Typed errors at every failure point.** `AttachError` at construction;
  `SubmitError::Busy`/`SessionClosed` at submission; `QueryError` on the
  stream; `SubscribeError` on subscriptions; `SessionCloseReason` embedded
  in every terminal result. No silent truncation, no swallowed errors.
- **The edge hatch is real.** `execute_raw` is not a second-class citizen;
  it yields a first-class `QueryHandle<RawLine>` with the same framing,
  cancellation, drain, and lifecycle as typed queries. The moment a raw
  command gets a catalog entry it graduates to the typed surface with no
  consumer-visible API change (syn2 §4 ADR-2).
- **The blocking core is enough for most consumers.** Async adapters wrap
  the same handle; they have no independent queue, decoder, or cancellation
  path (continued §4).

---

## 6. Falsification criteria

Every wave had a falsification discipline. stream3's is replay conformance
(terra §9, continued §9). This section adds the *contract-level*
falsification: at what point do we abandon a stream3 contract as wrong?

| contract (from §2) | what would falsify it |
|---|---|
| permit transfer admission | a workload where accepted-but-pending memory grows unbounded despite the bounded inbox |
| `Draining` as a state | a wire trace where the next query's `%begin` is misrouted to a dropped query's consumer |
| monotonic cancellation | a hang after drop-while-inbox-full |
| terminal control records | a hang after session-close-while-data-queue-full |
| byte budgets | an OOM under a hostile overlong line |
| strict framing grammar | a wire trace where a malformed line silently corrupts routing |
| capability probe before app ops | a workload where an unsupported op reaches the wire before `Unsupported` is returned |
| output demand state machine | a two-watcher race where one watcher's enable/disable stomps the other's |
| only complete snapshots create Fresh | a dynamic partial row that publishes Fresh over a complete snapshot |

The architecture is wrong if any of these falsify *in a way the design cannot
repair without rearchitecting*. A single bug is fixable; a contract that's
un-enforceable as designed is the failure mode.

### 6.1 The contracts most likely to falsify

- **Output-demand races under a second attached tmux client.**
  `refresh-client -f no-output` is global to *the client*. With two
  control-mode clients attached to the same tmux server, each toggling
  `no-output` independently, the state machine manages *this client's*
  demand but cannot see the other client's toggle. The state machine is
  correct for the local view; the open question is whether the resulting
  server behavior matches what the local view predicts.
  `[probe-needed]`: does a second control-mode client's toggle produce
  observable inconsistency in the first client's `%output` stream?
- **Output gap byte counts for terminal escape boundaries.** A gap's
  `dropped_decoded_bytes` may not be enough for a terminal emulator that
  needs to know *where* in a byte sequence the drop happened (mid-escape,
  at line boundary, mid-UTF-8-codepoint). The current contract delivers
  the count and the order (Chunk → Gap → Chunk) but no boundary info.
  `[probe-needed]`: do real terminal emulators need more than the count,
  or is "reset on gap" the universal answer?
- **The `refresh-client -f` flag exact form.** tmux's `-f` flag grammar is
  non-trivial (it accepts format-variable-style names; negation conventions
  are not always intuitive). Whether `no-output`/`output` is the correct
  toggle pair, or whether `no-output` is set-and-clear, is `[probe-needed]`.
  The catalog stores whichever form the probe establishes; until then,
  `OutputControlPlan` is a placeholder.

### 6.2 The contracts least likely to falsify

- **`Draining` as a state.** Direct protocol consequence of tmux's
  positional `%begin…%end` blocks (`[src parser.rs:30,117-138]`). The
  state machine is mandatory; the only question is whether it's modeled
  correctly, not whether it's needed.
- **Permit transfer admission.** Pure local accounting; no protocol
  dependency. The contract is about local bookkeeping discipline; the
  falsifying test is a stress workload, not a tmux interaction.
- **Monotonic cancellation as a shared fact.** Pure local concurrency; no
  protocol dependency.

---

## 7. The minimum executable slice

The build sequence that proves the architecture with minimum work. terra's
slice (stream3 §10, continued §10) is correct but exhaustive; it bundles
load-bearing and defensible together. The *minimum* executable slice proves
the §2 load-bearing nine and nothing else.

### Slice A — framing + admission + drain (no catalog required)

**Scope.**

- Strict framing grammar (`FrameState` + transition table)
- Bounded wire inbox with byte-budgeted line reader (`max_wire_line_bytes`)
- Permit transfer admission; `SubmitError::Busy` when permits exhausted
- `ActiveWire` state machine including `Draining`
- One hand-written `ReplyPlan<RawLine>` for `list-panes` (no catalog yet)
- `execute_collect` and `execute` (streaming) — both via `QueryHandle`
- Blocking core API; no async; no `PendingOutputWatch`

**Acceptance (the §2 falsifying tests).**

1. First row observed before `%end` (catalog row from syn2).
2. Cancel A mid-block; B starts only after A's `%end`/`%error` (§2.2).
3. Fill API inbox; `SubmitError::Busy` returned; permits tracked across
   inbox → pending → active (§2.1).
4. EOF mid-block; handle observes `SessionClosed` even with full data queue
   (§2.4).
5. 100MB line; reader rejects before allocating; session dies
   `ProtocolError::LineTooLong` (§2.5).
6. `%end` outside a block; session dies `ProtocolError::UnexpectedFrame`
   (§2.6).
7. Drop a handle while API inbox is full; cancellation observed at next
   inspection (§2.3).

**Slice A proves.** framing, admission, drain, terminal handles, byte
budgets, monotonic cancellation. No catalog, no output, no projection. **The
runtime substrate is real when Slice A passes.**

### Slice B — capability probe at attach

**Scope.**

- `CapabilityProbe` catalog entry (one entry; `display-message -p
  "#{version}"` or whatever the probe establishes)
- Attach state machine through Live (continued §1.1)
- `Unsupported` returned for catalog ops absent from `Capabilities`
- `ResourceLimits` enforced at attach

**Acceptance.**

1. `attach` returns `Live`; subsequent `execute` resolves intent against
   capabilities (§2.7).
2. An op absent from capabilities → `Unsupported` pre-write.
3. Failed probe → `AttachError::Probe`; no session returned.

**Slice B proves.** capability probe before app ops; the catalog can
truthfully resolve `Unsupported`. Requires Slice A's framing.

### Slice C — output demand + output gap

**Scope.**

- `OutputControlPlan` catalog entry (one entry; `refresh-client -f` form
  per probe)
- `OutputDemand` state machine (terra §7, continued §6)
- `PendingOutputWatch` readiness boundary
- `OutputItem::{Chunk, Gap}` with `dropped_decoded_bytes`
- Per-subscription `OverflowPolicy::{Close, ReportGap}` (no `Latest`, no
  `Block`)

**Acceptance.**

1. Two watchers + one query coexist (syn2 slice 2).
2. Slow watcher gets `Gap`; fast watcher unaffected (§2.4, §2.8).
3. Last-watcher-drop during written enable: enable drains, then disable
   scheduled (§2.8).
4. Output observed before watcher-ready boundary is intentionally not
   captured (continued §6).

**Slice C proves.** output demand state machine; per-subscription backpressure;
gap semantics under overload. Requires Slice A.

### Slice D — projection evidence

**Scope.**

- `ReplySpec` declares `ProjectionCompleteness` for one pane schema
  (`Complete`, 35-field canonical set)
- `EventSpec` declares `ProjectionEffect` for two events:
  `%window-renamed` (`ReplaceFields`) and `%pane-mode-changed`
  (`Invalidate`)
- `observe_pane` with refresh fence; `ObjectState::{Known, Stale, Gone}`
  (v1: no `reason`)
- `MalformedRowPolicy` declared for the modeled command

**Acceptance.**

1. `observe_pane` after `list-panes` → `Known`.
2. Relevant event during refresh fence → `Stale`, not `Known` (§2.9).
3. `%window-close` for the observed window → `Gone`.
4. Dynamic 3-field pane query → does not publish `Known` (§2.9).

**Slice D proves.** projection evidence; `Complete`/`Partial` distinction;
`ReplaceFields` vs `Invalidate` effects; refresh fence tainting.

### Slice E — schema generation and expansion

This is terra's Gate 5, unchanged: generator emits the typed struct, the
parser, the format builder, from one schema declaration; reproducible catalog
digest; more commands migrated. **Slice E is leverage that follows the
minimum slice; it is not a prerequisite.**

### 7.1 The minimum executable slice

**A + B + C + D.** Each slice has a clear acceptance gate tied to a §2
load-bearing contract. The architecture is real when A+B+C+D pass against a
replay transport (read-side replay only per §3.5; write-side replay added
when a bug escapes).

A on its own proves the runtime substrate. B+C prove the capability/output
contracts. D proves projection evidence. **Slice E can begin only after D
passes**, because schema generation is meaningless until the projection
machinery it feeds is proven.

---

## 8. What explicitly not to do

- **Don't ship three-worker topology in v1.** Two-worker (pump+reader +
  runtime+writer) is fine until measurement shows otherwise (§3.1).
- **Don't ship `StaleReason` enum in v1.** `Stale { last_known: Option<T> }`
  is the load-bearing correction; the reason enum is sugar (§3.3).
- **Don't rename `Known` → `Fresh` in v1.** Cosmetic; the docstring does the
  work (§3.4).
- **Don't ship write-side replay in v1.** Read-side replay is critical;
  write-side is defensive (§3.5).
- **Don't offer `Block` overflow policy on any queue** (syn2 ADR-7, carried
  forward) — per-subscription `Block` stalls the single pump and reply
  framing.
- **Don't treat `refresh-client -f no-output` as per-pane** — it is
  client-global, and the `OutputDemand` state machine only manages *this
  client's* demand (§4.1, §6.1).
- **Don't let a dynamic partial row publish `Known`** (§2.9, §4.3) —
  `ProjectionCompleteness` exists to prevent this.
- **Don't skip the capability probe** (§2.7, §4.2) — the catalog cannot
  resolve `Unsupported` truthfully without it.
- **Don't `Vec::collect()` the row stream before returning to the caller**
  — rows-before-`%end` is the point of stream-native (syn2 §1).
- **Don't add new catalog data without developing it** — that is the
  disease terra's stream3 introduced on the catalog side and §4 of this doc
  closes. If a piece of catalog data is named, it gets a shape.

---

## 9. References

**Operational specification this doc audits:**

- [`stream3.gpt-5-6-terra.md`](stream3.gpt-5-6-terra.md) — terra's runtime
  operational wave: permits, `ActiveWire`, `Draining`, mailboxes, output
  demand, projection evidence, replay conformance.
- [`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md)
  — terra's protocol-contracts continuation: attach, strict framing,
  byte+item limits, blocking core, output gap, conservative projection,
  fairness, bidirectional replay.

**Strategic baseline (settled, not reopened):**

- [`stream2-syn2.glm-5-2.md`](stream2-syn2.glm-5-2.md) — the converged
  synthesis this doc extends. `SchemaCatalog`/`SessionRuntime` split,
  honest projections, req/res as `collect`, the corrections to my own
  prior syn (no authoritative map; no causation).
- [`stream2-syn2.gpt-5-6-terra.md`](stream2-syn2.gpt-5-6-terra.md) — the
  parallel converged synthesis; replay conformance direction.
- [`stream2-review.gpt-5-6-terra.md`](stream2-review.gpt-5-6-terra.md) —
  the review that established the lifetime/mutability boundary and the
  three-queue-domain model.

**Foundational (not re-litigated):**

- [`stream.md`](stream.md), [`stream2.glm.md`](stream2.glm.md),
  [`stream2.m3.md`](stream2.m3.md) — the wave's origin.
- [`proposal2-syn.glm-5-2.md`](proposal2-syn.glm-5-2.md),
  [`…-syn.gpt-5-6-terra.md`](proposal2-syn.gpt-5-6-terra.md),
  [`…-syn.glm.md`](proposal2-syn.glm.md) — the consensus Layer-0
  foundation (Invocation + tested encoder, parser-off-command, schema-driven
  replies, version-as-data).
- [`.design/parser-libraries/discussion.md`](../parser-libraries/discussion.md)
  — the stable ADR on framing vs grammar.

**Source grounding (verified this session, `[src]`):**

- Unbounded `mpsc::channel()` reader-to-pump: `control_mode/session.rs:146`.
- `refresh-client -f no-output` queued as discarded job at construction:
  `control_mode/session.rs:148-157`.
- `BufRead::lines()` reader (no line-length bound): `control_mode/session.rs:168`.
- Single `inflight` body sink, `%begin`/`%end`/`%error` framing:
  `control_mode/parser.rs:30,40-48,117-138`.
- `%window-renamed` carries new name (complete replacement);
  `%pane-mode-changed` carries id only (invalidation);
  `%sessions-changed` carries nothing (scope invalidation):
  `control_mode/notification.rs:20-22,32-34,35-40,41-43,53-62,73-75`.
- `%pause`/`%continue` (tmux 3.2+, unproven flow-control semantics):
  `control_mode/notification.rs:76-81`.

**External references (architectural sensibility):**

- Sans-IO Rust: [sans-IO](https://sans-io.readthedocs.io/); the `Parser`
  is already sans-IO on the protocol side, extended here to the catalog.
- CQRS / event-sourcing: the write/read-model split that resolves the
  backpressure dilemma (syn2 catalog row 10's queue separation) — though,
  per syn2 ADR-4, the write-model here is an honestly fallible projection,
  not an authoritative store.
- Actor model: terra's "one state-owning runtime loop" is the actor pattern
  applied to a single tmux child; the bounded wire inbox is the actor's
  mailbox.
