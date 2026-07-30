---
type: Design synthesis (converged)
title: "Stream2 converged synthesis — catalog + runtime, honest projections, req/res as collect"
description: Second-order synthesis resolving the two stream2 syntheses (stream2-syn.glm-5-2 + stream2-syn.gpt-5-6-terra). The two independently reached ~80% identical architecture; this doc takes terra's SchemaCatalog + SessionRuntime as the backbone (the cleaner lifetime/mutability split, the operationally-concrete Draining state, the global-bounded-ingress backpressure model, the explicitly-fallible object projections), folds in glm-5-2's invalid-states-as-spec discipline, Layer-4 destination framing, and the req/res-coexistence treatment, and applies two correctness corrections glm-5-2 got wrong: object state must be honestly fallible (ObjectState Unknown/Known/Stale/Gone), and request-to-event causation cannot be claimed (no server revision/causal token). Build-ready, not a survey.
resource: .design/command/stream2-syn2.glm-5-2.md
tags: [architecture, streaming, request-response, schema-catalog, session-runtime, object-projections, subscriptions, backpressure, invalid-states, async, synthesis, converged]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: syn-glm52
    title: ".design/command/stream2-syn.glm-5-2.md — one stream-native core, req/res as projection (my prior syn)"
    author: ai:glm-5-2
  - id: syn-terra
    title: ".design/command/stream2-syn.gpt-5-6-terra.md — streaming control sessions with a catalog and a runtime registry"
    author: ai:gpt-5-6-terra
  - id: stream-md
    title: ".design/command/stream.md — the batching-boundary finding"
    author: ai:glm
  - id: stream2-glm
    title: ".design/command/stream2.glm.md — the session is a registry"
    author: ai:glm
  - id: stream2-m3
    title: ".design/command/stream2.m3.md — the registry is the substrate"
    author: ai:m3
  - id: consensus
    title: ".design/command/proposal2-syn.{glm,gpt-5-6-terra,glm-5-2}.md — the command-architecture consensus foundation"
    author: ai:glm + ai:gpt-5-6-terra + ai:glm-5-2
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/{session,parser,command,notification,typed}.rs"
    author: ai:glm-5-2
---

# Stream2 converged synthesis — catalog + runtime, honest projections, req/res as collect

A second-order synthesis. The two first-order syntheses —
[`stream2-syn.glm-5-2.md`](stream2-syn.glm-5-2.md) ("one stream-native core, req/res
as projection", mine) and [`stream2-syn.gpt-5-6-terra.md`](stream2-syn.gpt-5-6-terra.md)
("catalog + runtime registry", terra's) — were written independently and reached
**~80% identical architecture**. That convergence is itself the strongest evidence
the foundation is right. This doc does not re-derive that foundation; it resolves
the 20% where the two disagree, picks a backbone, and states the result as one
build-ready design.

Written by `ai:glm-5-2`, the same voice that wrote the prior syn — which means
where this doc diverges from `stream2-syn.glm-5-2.md`, **it is me correcting my own
spec**, with terra's arguments and the tmux protocol as the authority.

**Provenance legend:**

- `[src]` — verified against `tmux-interface` source this session (`file:line`).
- `[inf]` — projection / opinion, not a verified fact.
- `[probe-needed]` — open question that needs an experiment.

---

## 0. Bottom line up front

1. **The backbone is terra's two-module split: `SchemaCatalog` (immutable,
   shared, sans-IO) + `SessionRuntime` (session-local, mutable, actor-like).**
   They have opposite lifetimes, synchronization needs, and test harnesses, and
   they must be separate types — not "two halves of one registry" as my prior syn
   framed it. The overloaded word "registry" is retired for one of them.
   `[inf]`
2. **The stream is the primitive; req/res is `collect`.** Both syntheses agreed;
   this is settled. The consumer declares intent and holds a typed handle; rows
   arrive before `%end`; `execute_collect` is bounded convenience, not the
   transport primitive. `[src]` + `[inf]`
3. **Two of my prior syn's claims are wrong, and this doc corrects them:**
   - The "lossless authoritative object map" (syn-glm52 catalog row 11) is an
     **overclaim**. tmux's events are information-incomplete
     (`[src notification.rs:20-22,73-75]`); a folded map cannot be authoritative
     about fields the events never carry. Object state must be **honestly
     fallible**: `ObjectState::{Unknown, Known, Stale, Gone}`. (§6, §7.)
   - Request-to-event **causation** (syn-glm52 catalog row 12) **cannot be
     claimed**. tmux sends no request-id, revision, or causal token
     (`[src session.rs:8-9]`); with a second client attached, a `%pane-changed`
     may not be from your request. Local ordering is for *diagnostics only*,
     never a correctness invariant. (§7, catalog.)
4. **What survives from my prior syn, folded into terra's backbone:** the
   invalid-states catalog as the spec discipline (de-rowed to 10 after the two
   corrections), the Layer-4 destination framing (the object model is the
   *interface-control* namesake the whole stack serves), and the §9 treatment of
   how req/res and streams coexist without mutual punishment. `[inf]`
5. **Content-addressing is deferred to the codegen gate, not adopted upfront.**
   terra is right that CIDs are not load-bearing for streaming correctness. A
   reproducible catalog **digest** appears when generation needs it; a full
   content-addressed/distributable registry is a later, separately-justified
   decision. This retires my "[probe-needed] CID profile" open question from the
   critical path. `[inf]`

---

## 1. The convergence (settled ground, stated once)

The two syntheses independently converged on this foundation. Stated compactly
so the rest can build on it; not re-derived.

- **Stream-native core.** The pump already streams every line (`[src parser.rs:69-138]`);
  the API batched it (`[src session.rs:354-384]`). The primitive is the row-stream
  and the object-scoped event stream. `execute() -> Reply` survives only as
  `collect()`. `[src]` + `[inf]`
- **Handle-centric surface; system-resolved decoders.** The consumer declares
  intent (a query type, a schema, a watch) and receives a typed handle. There is
  **no** `execute(spec, decoder)` API; the schema determines the decoder; the
  runtime owns it for the request's lifetime. The invalid invocation/decoder
  pairing is unrepresentable because the pairing surface does not exist.
  `[inf]`
- **`execute_raw` as the explicit edge hatch.** Unregistered commands yield a
  `QueryHandle<RawLine>`; the caller owns line interpretation. The moment a raw
  command gets a catalog entry it graduates to the typed surface with no
  consumer-visible API change. (DeepSeek's call-site-composition flexibility,
  preserved at the edge, not the core.) `[inf]`
- **One query slot, protocol-forced.** tmux control mode has no request-id; at
  most one reply block is in flight; requests are FIFO
  (`[src parser.rs:30,40-48]`, `[src session.rs:8-9,197,201]`). No concurrent
  queries; the win is concurrent *streams*. `[src]`
- **Per-subscription bounded queues; RAII cancellation; async-neutral core.**
  Both agreed; details refined in §8. `[inf]`
- **Invocation + tested control-line encoder (consensus Layer 0).** `[src tmux_command.rs:83-89]`
  is provably not that encoder (bare space, no escaping). `[src]` + `[inf]`
- **Parser off command** (consensus): a fresh `ReplyPlan` per execution, owned by
  the runtime's active request — droppable, which is what makes cancellation safe.
  `[src command.rs:21-33]` (the current fused trait) + `[inf]`

Everything below is the resolution of the 20% disagreement, then the build-ready
architecture.

---

## 2. The two disagreements, resolved

### 2.1 Object state: lossless authority vs. honest fallibility

**My prior syn claimed** a "lossless, authoritative" object map — the fold of
snapshots and deltas into "a single view that never desyncs," and that a consumer
"can always re-sync from it" to current truth.

**This is an overclaim, and the tmux protocol proves it.** Control-mode events
are a mix of *complete replacements* and *bare invalidation signals*:

| event | payload | foldable into current state? |
|---|---|---|
| `%window-renamed @window name` (`[src notification.rs:41-43]`) | complete new name | yes — field replacement |
| `%layout-change @window layout …` (`:53-62`) | complete layout string | yes |
| **`%sessions-changed`** (`:20-22`) | **none** — "something changed" | **no** — signal only |
| **`%pane-mode-changed %pane`** (`:73-75`) | **id only** — mode changed, not to what | **no** — signal only |
| **`%window-pane-changed @window %pane`** (`:35-40`) | which pane is active, nothing else | partial |

A map that "folds deltas" cannot update `pane_current_mode` from
`%pane-mode-changed`, because the event does not carry the new mode. The map can
record *that the object changed*, but not *into what*. Calling such a map
"authoritative current truth" silently invents certainty the transport never
provided.

**Resolution:** adopt terra's `ProjectionStore` + `ObjectState`. The fold is
still the right *mechanism* (`ProjectionStore` applies every event effect that is
semantically justified), and the CQRS backpressure argument still survives (the
runtime applies events to its internal store independently of consumer delivery —
catalog row 11, reframed). What changes is the store's **output honesty**: an
entry is `Known(T)` only when its fields are justified by a complete replacement;
a bare-change event flips it to `Stale(T)`; an unknown event or an overflow during
reconciliation yields `Stale`, never a false `Known`. `[src]` + `[inf]`

### 2.2 Causation: claimed vs. impossible

**My prior syn claimed** (catalog row 12) that stamping events with the query's
epoch makes "the `%pane-changed` from *my* `split-window`" linkable to the
query — i.e., causation.

**That conflates temporal ordering with causation.** tmux attaches no request-id,
revision, or causal token to notifications (`[src session.rs:8-9]`). The moment a
second tmux client is attached — common in real use — a `%pane-changed` arriving
after your `split-window` may have been caused by the *other* client, or by a
prior server transition. Local ordering cannot distinguish the cases.

**Resolution:** adopt terra's position. A local monotonic sequence may be attached
to observations **for diagnostics/logging only**. The library must not surface a
correctness claim that an event was caused by a request. Consumers needing causal
certainty must validate via a subsequent query, or wait for a tmux capability that
does not currently exist. **Catalog row 12 is retracted as an invariant.** `[inf]`

---

## 3. The architecture

Terra's module split, with my Layer-4 destination framing grafted on. The
dependency direction is fixed; crate paths are flexible.

```mermaid
flowchart TB
    User["consumer<br/>(reactive UI / LSP / REPL / batch caller)"]
    subgraph Cat["SchemaCatalog — immutable, shared, sans-IO"]
        Spec["OperationSpec / EventSpec<br/>RowLayout + CodecSpec<br/>Availability + MalformedRowPolicy"]
    end
    subgraph Sess["SessionRuntime — session-local, mutable, one pump event loop"]
        Life["lifecycle + capabilities"]
        Act["ActiveRequest<br/>(Idle/AwaitingBegin/Streaming/Draining)"]
        Sub["SubscriptionTable<br/>+ OutputDemand"]
        Proj["ProjectionStore<br/>ObjectState fallible"]
    end
    subgraph Wire["protocol"]
        Enc["Invocation + tested encoder"]
        Frame["sans-IO framing<br/>Begin/Body/End/Error/Event/Exit"]
    end
    User -->|"intent: query / schema / watch / observe"| Resolve["QueryIntent::resolve"]
    Resolve --> Cat
    Cat -->|"Invocation + ReplyPlan"| Inbox["bounded command inbox"]
    Inbox --> Sess
    Reader["tmux stdout reader"] -->|"bounded wire inbox"| Sess
    Sess -->|"stdin"| Tmux["tmux -C"]
    Sess --> QueryH["QueryHandle Row"]
    Sess --> SubH["SubscriptionHandle Event"]
    Proj --> ObjH["Pane/Window/Session handle"]
    QueryH & SubH & ObjH --> User
    Enc --> Frame
    Frame --> Sess
```

### 3.1 `SchemaCatalog` (immutable, shared, sans-IO)

The source of truth for library-known protocol knowledge. Immutable after
construction, `Send + Sync`, cheap to share, contains no process/thread/channel/
session state. It resolves a caller's typed or dynamic intent to an `Invocation`
and a `ReplyPlan` — without exposing a decoder-selection API. (Terra §1.)

```rust
pub struct OperationSpec {
    pub id: OperationId,
    pub availability: Availability,         // tmux-version range + feature conditions
    pub invocation: InvocationSpec,
    pub reply: ReplySpec,
}
pub struct ReplySpec {
    pub framing: ReplyFraming,
    pub layout: RowLayout,                  // -F field order, separator, quoting, types
    pub codec: CodecSpec,                   // q/shlex | tab | single-buffer | default-output
    pub malformed_row: MalformedRowPolicy,  // SKIP (preserve today's behavior) | FAIL
    pub end_policy: EndPolicy,
}
pub struct EventSpec {
    pub kind: EventKind,
    pub availability: Availability,
    pub payload: EventLayout,               // complete-replacement | invalidation-only
    pub affinity: AffinityExtractor,        // PaneId | WindowId | SessionId | global
    pub projection_effect: ProjectionEffect,// Apply | MarkGone | MarkStale | InvalidateScope
}
```

Two contributions folded in from my prior syn / the consensus:

- **`MalformedRowPolicy` / `EndPolicy` (terra) — migration safety.** Today some
  commands *skip* malformed lines (`[src typed.rs:96]`). A uniformly-strict
  generated decoder would silently change that behavior. Modeling the policy in
  the spec makes the choice explicit, testable, and preserves behavior by
  declaration. This is the kind of detail that bites during migration if unnamed.
- **`payload` and `projection_effect` on `EventSpec` — the §2.1 correction made
  data.** Whether an event is a complete replacement or a bare invalidation
  signal is now a first-class field. `ProjectionStore` consults it to decide
  `Apply` vs. `MarkStale`. This is the mechanism that makes honest object state
  enforceable rather than aspirational.

**Content-addressing.** Deferred. The catalog uses plain `OperationId` identity +
`Availability` version metadata. A reproducible catalog **digest** appears at the
codegen gate (§9) for reproducible generation; a full content-addressed/
distributable/subscribable registry is a later, separately-justified decision
(ADR-3). This retires the CID open question from the critical path. `[inf]`

### 3.2 `SessionRuntime` (session-local, mutable, one pump event loop)

A private actor-like state machine. One pump event loop owns all mutation; public
`ControlSession` clones submit commands; handles own only their receiver and a
cancellation token. (Terra §2.)

```rust
struct SessionRuntime {
    lifecycle: Lifecycle,                   // Attaching | Live | TearingDown | Dead
    capabilities: Capabilities,             // the negotiated tmux version snapshot
    active: ActiveRequest,
    pending: VecDeque<PendingRequest>,      // FIFO; tmux serializes
    subscriptions: SubscriptionTable,
    projections: ProjectionStore,
    output_demand: OutputDemand,            // ref-counts active output subs
}
enum ActiveRequest {
    Idle,
    AwaitingBegin(RequestState),
    Streaming(RequestState),
    Draining { request: RequestId, terminal: TerminalState },  // the load-bearing state
}
```

**`Draining` is first-class** (terra) — and this corrects a soft spot in my prior
syn, which mentioned drain-and-discard in prose but did not model it as an
explicit state. Dropping a query handle does **not** make the slot `Idle`: tmux
still owns the positional block until `%end`/`%error`. The runtime retires
delivery, discards remaining rows, and starts the next queued request **only after
framing closes the block**. Modeling `Draining` explicitly is what prevents the
subtle bug of starting the next query before tmux has closed the current block.
`[src]` (drain logic implicit at `[src session.rs:282-289]`) + `[inf]`

The event loop performs a **bounded, fair receive** across two work kinds: parsed
wire lines (from the reader) and API messages (resolved requests, subscription
changes, cancellations, shutdown). API requests must not be starved by sustained
`%output`; incoming lines must not be ignored while a caller creates subscriptions.
The implementation may use a runtime-neutral channel/select primitive; this is an
internal choice, not a Tokio commitment. `[inf]`

---

## 4. The consumer surface — handles, and req/res as their projection

The *entire* integration surface is handles. The consumer holds one; everything
else is internal.

```rust
// A query: declare intent, receive a row-stream. Rows arrive before %end.
let mut panes = session.execute(query::ListPanes::all())?;   // QueryHandle<Pane>
while let Some(pane) = panes.next().await? { render(pane); }

// Req/res is the projection — same core, bounded convenience.
let panes: Vec<Pane> = session.execute_collect(query::ListPanes::all(), LIMIT)?;

// Dynamic schema (power path) — same mechanism, runtime field selection.
let rows = session.execute(DynamicQuery::panes(fields))?;

// A subscription: object-scoped event stream.
let mut out = session.watch_output(pane_id)?;                 // SubscriptionHandle<PaneOutput>
while let Some(chunk) = out.next().await? { consume(chunk.bytes); }

// An object: observe across its lifetime.
let pane = session.observe_pane(pane_id)?;                   // PaneHandle
match pane.state() {
    ObjectState::Known(s)  => render(s),
    ObjectState::Stale(s)  => render_stale(s),
    ObjectState::Unknown   => { pane.refresh()?; }
    ObjectState::Gone      => return,
}

// The edge hatch.
let raw = session.execute_raw(Invocation::new("display-message", words))?;  // QueryHandle<RawLine>
```

`execute_raw` does **not** accept a custom row decoder — it yields raw lines.
Downstream crates wanting proprietary interpretation consume raw lines themselves,
or propose a catalog entry. This keeps the safe path non-extensible-by-decoder
(ADR-2) while preserving an escape hatch. `[inf]`

---

## 5. How req/res and streams coexist without mutual punishment

(Directly answering the project's central requirement — "do streams and req/res
nicely." Folded in from syn-glm52 §9; terra treats this more thinly.)

The failure mode is real: a stream-first design that makes the simple
`list-panes -> Vec<Pane>` case awkward has lost the plot. Three commitments
prevent it:

1. **The stream is primitive; `collect` is sugar that compiles to today's path.**
   A blocking `execute_collect` parks on the row stream until `%end` and hands
   back `Vec<Row>` — behaviorally identical to today's `[src session.rs:371-384]`,
   but over the stream primitive. It carries an explicit `CollectLimit` so batch
   convenience cannot make allocation unbounded by accident (terra §4). The batch
   caller writes `.collect()` and notices nothing else. `[src]` + `[inf]`
2. **Typed query is the common case; dynamic schema is the power path.** Both are
   `QueryHandle` over a schema resolved by the catalog; the typed path fixes the
   schema at compile time, the dynamic path at runtime. One mechanism; no hidden
   `-F` (stream.md §6.3). `[inf]`
3. **Events never contaminate the req/res path.** Today there is *accidental*
   concurrency between a caller parked on `rx.recv()` and a `Handler` receiving
   events on the pump thread (`[src session.rs:265-295]`), but on disjoint
   channels with no join. In this design, events are subscriptions on their own
   handles; a req/res call that doesn't subscribe sees no event machinery. The
   bilateral nature of control mode is opt-in, not ambient. `[src]` + `[inf]`

The net: a consumer who only wants req/res writes code as simple as today's, gets
strict typed errors instead of panics/skips, and pays nothing for streaming until
they reach for a `watch_*` or `observe_*`.

---

## 6. The object model — honest projections (Layer 4)

This is the layer the project's namesake — *interface control* — lives at, and
the one no proposal before the stream2 wave engaged. **The whole stack exists to
make this layer possible.** That destination framing is the contribution from my
prior syn; the *honesty* of the layer is terra's correction.

`PaneHandle`, `WindowHandle`, `SessionHandle` are **projection handles**, not
distributed-consistency handles:

```rust
pub enum ObjectState<T> { Unknown, Known(T), Stale(T), Gone }
pub struct PaneHandle {
    id: PaneId,
    state: WatchReceiver<ObjectState<PaneSnapshot>>,
    events: SubscriptionHandle<PaneEvent>,
}
```

`ProjectionStore` applies only event effects that are semantically justified,
driven by `EventSpec.projection_effect`:

| event information (from `EventSpec.payload`) | projection effect |
|---|---|
| complete replacement field | `Apply` → field set, entry stays `Known` |
| object removed (`%window-close`) | `MarkGone` → entry `Gone` |
| identifies object, lacks fields (`%pane-mode-changed`) | `MarkStale` → entry `Stale` |
| global invalidation (`%sessions-changed`) | `InvalidateScope` → affected collection `Stale` |
| unknown event | preserve known data, mark relevant scope `Stale` when safe |

### 6.1 The observe race, worked through honestly

`observe_pane` creates a **filtered event subscription before** it submits a
refresh query. While the refresh is in flight, it buffers matching deltas in the
subscription's bounded queue. After the snapshot returns, it applies **only** the
deltas observed after the subscription-activation boundary.

This is the best available mechanism — but it is **not linearizable**: tmux events
carry no revision comparable to a query result. Therefore a buffer overflow, an
unknown event, a session restart, or an ambiguous ordering yields `Stale`, not a
false `Known`. My prior syn *asserted* "race-free rendezvous"; terra *worked
through the race* and reached the honest conclusion. `[inf]`

### 6.2 Lazy, warm-on-demand

The store warms from whatever queries and events have flowed; `observe()` triggers
a targeted query only if the object isn't cached — so a minimal consumer never
pays for a list-everything. (syn-glm52 §5.3, retained.) `[inf]`

---

## 7. The invalid-states catalog — the corrected spec

The catalog form is my contribution (syn-glm52 §7) — each row is an invalid state
+ the mechanism that forbids it, and "if a row can't be guaranteed by
construction, the design has a hole." Terra's invariants table is good; the
catalog framing is a stronger spec discipline. **Two rows are corrected vs my
prior syn:** row 11 is reframed (the CQRS *queue* separation survives; the
"authoritative model" claim does not), and the old row 12 (causation) is
**retracted** as an invariant (§2.2). The catalog is now 10 rows.

| # | invalid state | mechanism that forbids it |
|---|---|---|
| 1 | two reply blocks with a producer | `ActiveRequest` has one active variant; the writer starts a pending request only after framing closes the prior block (`[src parser.rs:30]`, protocol-forced) |
| 2 | wrong decoder paired with a query | no API pairs a decoder with an invocation; the catalog creates invocation-layout and reply-plan from one `ReplySpec`; there is no `execute(spec, decoder)` |
| 3 | wrong codec for a command/version | the schema declares its codec(s) + `Availability`; the runtime validates against the negotiated version → `Unsupported`, never a mis-parse |
| 4 | subscribe to / observe a gone object | the projection store knows the id is `Gone`; `observe()` is refused or returns a born-dead handle |
| 5 | late row from a cancelled query leaks to a new consumer | the producer is retired; the active state becomes `Draining`; a new request cannot become active until `%end`/`%error` |
| 6 | event delivered to a cancelled subscription | dispatch looks up the `SubId` in the live table; a removed entry has none; a queued event may be discarded after removal |
| 7 | stream ends mid-row as a silent partial value | framing ends → typed `QueryError::Incomplete`, never a half-filled `Vec` |
| 8 | query against a tearing-down session | the lifecycle gate refuses on `TearingDown`; `%exit` → `Dead` fails all handles with a session error (`[src parser.rs:85-90]`) |
| 9 | a format variable the running tmux lacks | `Availability` vs negotiated version → `Unsupported` at resolution time, not a runtime row mismatch |
| 10 | backpressure silently unbounded (DoS) | every stream has a bounded queue + declared overflow policy; the reader→runtime wire inbox is bounded (OS-pipe backpressure); unbounded is not constructible |

**Reframed (was row 11):** the CQRS *queue separation* survives — the runtime
updates its internal projection store from every event independently of consumer
delivery, so a slow consumer cannot corrupt what the store records. But the store
is an **honestly fallible projection**, not an authoritative model; "corruption"
now means "the store's `ObjectState` is wrong," and the store defends against that
by marking `Stale` rather than asserting `Known` on incomplete information. `[inf]`

**Retracted (was row 12):** request-to-event causation is **not** an invariant.
The runtime may attach a local monotonic sequence for diagnostics; it must not
present it as server-proven causation (§2.2). `[inf]`

> **Terra's note on a non-claim, endorsed:** the library cannot reliably label a
> notification as caused by a particular request. Do not build controller logic
> that depends on it.

---

## 8. Backpressure, cancellation, async — the decided policies

### 8.1 Backpressure — global bounded ingress + per-subscription drop/gap/close

Terra's model is cleaner than my prior syn's, and it corrects a real danger: I
offered per-subscription `Block` ("apply pressure back toward the pump"); terra
shows this is unsafe by default because blocking an individual delivery blocks the
**single pump**, delaying reply framing and *every* other subscription.

The correct layering (terra §backpressure):

1. **The reader→runtime wire inbox is bounded.** When full, the reader stops
   reading stdout, applying **OS-pipe backpressure** to tmux. This is the *only*
   safe place to block, and it is global, not per-subscription. It replaces
   today's unbounded `[src session.rs:146]` channel — a memory/DoS liability.
2. **The API inbox is independently bounded** so callers get `SubmitError::Busy`
   instead of an unlimited pending queue.
3. **Per-handle queues are bounded** with a declared overflow policy, and are the
   final fan-out boundary.

```rust
pub enum OverflowPolicy { Close, Latest, ReportGap }
```

Safe defaults differ by event family:

| stream family | default | reason |
|---|---|---|
| lifecycle / layout / state-invalidating | `Close` | losing one can make a derived view wrong; force resubscribe/refresh |
| pane output (`%output`) | `ReportGap` | high-volume bytes; dropping is allowed only via a typed `OutputGap`, never silent |
| idempotent current-value telemetry | `Latest` | recency useful; intermediate values disposable |

**No `Block` default.** A future explicit lossless output sink may use a dedicated
worker + bounded disk spool with quota, but it must state its storage/failure
semantics — it is not an in-memory queue hidden behind `watch_output`. `[src]` + `[inf]`

> `[probe-needed]` Whether `%output` needs chunk-coalescing in addition to
> `ReportGap` (escape sequences split across chunks) is the highest-risk
> backpressure decision (§11).

### 8.2 Cancellation — RAII, with `Draining`

Drop a handle → the runtime removes it on the event loop → delivery stops → the
active state becomes `Draining` → the block is drained to `%end`/`%error` → the
next queued request starts. A cancelled query's remaining rows never reach a new
consumer (catalog row 5). The `Draining` state is what makes this enforceable
rather than prose. `[inf]`

### 8.3 Async — runtime-neutral core, adapting handles

The pump and runtime are concurrent and stream-shaped but mandate no particular
async runtime. Provide a blocking consumer path first; add an optional
`futures_core::Stream` adapter once the core ownership rules are proven, without
changing routing or ownership. What is architectural is that **rows are available
before `%end` and terminal conditions are values**, not that a specific executor is
required. The crate works in existing synchronous applications and remains
adaptable to Tokio/async-std/other. `[inf]`

---

## 9. Migration — vertical slices, no catalog required to prove the core

Terra's five-slice plan is more concrete than my prior syn's slice, and it gets
the ordering right: **no generated catalog or object model is required to prove the
transport core.** With one addition from my prior syn: a `collect()`-ergonomics
gate to prove req/res isn't punished.

### Slice 1 — protocol + streaming reply slot
Introduce `Invocation` + tested control-line encoder; separate framing from the
public command trait; replace the completed-reply channel with a bounded row
channel; one simple query with a hand-written `ReplyPlan`.
**Acceptance:** first decoded row observed before `%end`; two queries FIFO; dropping
the first handle drains its block and the second receives only its own rows; EOF
and `%error` end the handle with typed errors; **a blocking `collect()` is as
ergonomic as today's `execute()`** (the req/res gate).

### Slice 2 — subscription table + output demand
Replace `Interest` + one `Handler` with subscription registration + per-handle
bounded queues; pane-output affinity + lifecycle events.
**Acceptance:** two pane watchers + one query coexist; dropping one watcher doesn't
affect the other; a slow watcher gets a typed gap/closure per its policy; output
enable/disable transitions are serialized and tested against a mock.

### Slice 3 — catalog-backed schemas
Add `SchemaCatalog`; model one row type (panes); generate `-F` layout + decoder
from one `ReplySpec`; preserve codec-specific behavior + `MalformedRowPolicy` in
the spec; typed `ListPanes` + dynamic field selection resolve through it.
**Acceptance:** adding/reordering/removing a field cannot produce a format string
whose decoder reads a different order; a capability mismatch yields `Unsupported`
before the command is written; existing malformed-row behavior explicitly
preserved or deliberately changed with tests.

### Slice 4 — projection handles
Add `PaneHandle` with `Unknown`/`Known`/`Stale`/`Gone`; targeted refresh + event
buffering (subscription-before-query); start with invalidation before partial
field patching.
**Acceptance:** a close event ends the stream and marks `Gone`; a broad/incomplete
event marks affected state `Stale`; an overflow during reconciliation yields
`Stale`, not `Known`.

### Slice 5 — generation + availability expansion
Only after one complete schema path is stable: expand catalog declarations;
generate convenience types/docs where it removes duplicated maintenance; add the
version probe. **A reproducible catalog digest is introduced here** (the codegen
gate for content-addressing, §3.1).
**Acceptance:** generation is checked in CI or output is not committed; the
authored spec is visibly the single source for format/decoding/docs; capability
probing covered by real-version and mock fixtures.

---

## 10. Alternatives as ADRs (the resolved decisions)

The converged position on each fork, with the rejected alternatives and their
consequences. (Synthesizes terra's ADRs with my prior syn's; the resolutions are
shared.)

### ADR-1 — One mutable registry for catalog and session state — **rejected**
**Decision:** `SchemaCatalog` (immutable description) + `SessionRuntime`
(session-local mutable routing). **Why:** opposite lifetimes, synchronization
needs, failure modes, test harnesses. A catalog should not need a running tmux; a
session runtime should not expose code-gen concerns. **Upside:** clear ownership,
sans-IO catalog, no confusion over whether `subscribe` means schema updates or
pane output. **Downside:** two concepts to learn; resolution crosses a module
boundary at submit. *(This retires my prior syn's "two halves of one registry"
framing — terra's hard type split is clearer.)*

### ADR-2 — Caller-selectable decoder composition — **rejected at core; raw-line hatch retained**
**Decision:** registered intent resolves to an internal `ReplyPlan`; raw
operations expose lines, not a decoder plug-in. **Why:** the format/codec/decoder
triple is a protocol contract; exposing two independent caller choices recreates
the invalid pairing schemas eliminate. **Downside:** downstream crates cannot plug
a custom typed decoder into a known operation — they use raw lines or propose a
catalog entry.

### ADR-3 — Content-addressed, subscribable global schema registry — **deferred**
**Decision:** reproducible catalog **digest** at the codegen gate (Slice 5); no
CIDs, remote distribution, or catalog subscriptions in the runtime architecture.
**Why:** the primary problem is a correct streaming tmux session; tmux version
does not mutate within a live child process. A mutable global schema protocol adds
dependencies/security questions without solving reply routing or backpressure.
**Upside:** smaller first implementation; fewer irreversible format choices.
**Downside:** cross-language catalog distribution / external tooling need a later
format decision. *(Corrects my prior syn's "CIDs as internal identity from day
one" — that was premature.)*

### ADR-4 — Authoritative, lossless live object map — **rejected**
**Decision:** projection cache with explicit `Unknown`/`Known`/`Stale`/`Gone`;
refresh when truth matters. **Why:** several notifications are partial
invalidations (`[src notification.rs:20-22,73-75]`), and no shared server revision
lets the client prove a snapshot + event sequence is linearizable. Keeping an
unbounded internal history to simulate losslessness only moves the memory risk.
**Upside:** honest, bounded, ergonomic for controllers/UIs that tolerate a
refresh. **Downside:** consumers cannot assume an object handle is a perfect
replica; some operations need an explicit refresh. *(Corrects my prior syn's
catalog row 11 overclaim — §2.1.)*

### ADR-5 — Require an async runtime — **rejected**
**Decision:** concurrent pump + stream-shaped handles, but no particular async
runtime; blocking consumer path first, optional `Stream` adapter later. **Why:**
runtime selection is an integration concern; bounded routing, terminal errors,
and cancellation safety are architectural. **Downside:** initial handle API is
less idiomatic for any one async ecosystem.

### ADR-6 — Claim request-to-event causal correlation — **rejected**
**Decision:** local request IDs / observation sequences for **diagnostics only**;
no correctness claim that an event was caused by a request. **Why:** tmux attaches
no request id, revision, or causal token (`[src session.rs:8-9]`); local ordering
cannot distinguish an event caused by this client, another client, or a prior
transition. **Upside:** no false transactional guarantee leaks into controller
code. **Downside:** clients needing causal certainty must validate via a
subsequent query. *(Retracts my prior syn's catalog row 12 — §2.2.)*

### ADR-7 — Per-subscription `Block` backpressure — **rejected as default**
**Decision:** global bounded ingress (OS-pipe backpressure) + per-subscription
`Close`/`Latest`/`ReportGap`. **Why:** blocking an individual delivery blocks the
single pump, delaying reply framing and every other subscription. **Upside:** the
pump always makes framing progress. **Downside:** a genuine lossless sink must be
explicit (dedicated worker + stated spool semantics), not a hidden in-memory
queue. *(Corrects my prior syn's offering of `Block` as a safe policy.)*

---

## 11. What I am not yet sure of

Honest `[probe-needed]` list:

- **`%output` coalescing vs. `ReportGap`.** The single highest-risk runtime
  decision. `%output` is the one genuinely high-volume, byte-heavy stream; a
  naive bounded queue may split escape sequences across chunks, and `ReportGap`
  must define the gap boundary meaningfully for a terminal byte stream. Slice 2
  must prototype this under real terminal volume. Most likely thing to falsify a
  naive design.
- **tmux's per-pane output suppression asymmetry.** tmux has no first-class
  "unsubscribe" for `%output` — suppression is global via `no-output` /
  `refresh-client -f no-output` (`[src session.rs:149-157]`). RAII-drop is clean
  on the crate side; the `OutputDemand` ref-counting adapter (terra §5) must turn
  the global switch on at first sub and off at last sub, serialized against the
  request slot. tmux 3.2+'s `%pause`/`%continue` (`[src notification.rs:77-81]`)
  may offer finer control; unconfirmed. `[probe-needed]`
- **Whether `collect()` ergonomics truly match `execute()`.** The bet that
  `execute_collect` is as ergonomic as `execute() -> Reply`. Slice 1's gate exists
  to falsify this precisely.
- **`MalformedRowPolicy` audit.** Determining, per existing command, whether
  today's behavior is SKIP or FAIL, is an empirical catalog-population task
  (`[src typed.rs:96]` and friends). Must be done as Slice 3 populates the catalog,
  not assumed.
- **Schema-graph acyclicity.** If/when CIDs arrive at the codegen gate, canonical
  hashing requires acyclical declarations. tmux's surface is almost certainly
  acyclic, but the catalog should validate rather than assume.

---

## 12. What explicitly not to do

- **Don't keep `execute() -> Reply` as the foundation** — it is the batching
  boundary; survives only as bounded `collect`.
- **Don't put catalog and session state in one mutable type** (ADR-1) — opposite
  lifetimes.
- **Don't expose decoder selection to the consumer** (ADR-2) — the pairing surface
  is the invalid state.
- **Don't claim the object map is authoritative current truth** (ADR-4) — events
  are information-incomplete; use `ObjectState`.
- **Don't offer per-subscription `Block` as a default** (ADR-7) — it stalls the
  pump and reply framing.
- **Don't claim request-to-event causation** (ADR-6) — no server causal token.
- **Don't let a single consumer's backpressure grow an unbounded hidden buffer**
  (catalog row 10) — bounded ingress + per-handle queues.
- **Don't mandate an async runtime** (ADR-5).
- **Don't pursue concurrent queries** — protocol-forced serialization
  (`[src session.rs:8-9]`); the win is concurrent *streams*.
- **Don't make CIDs a day-one runtime dependency** (ADR-3) — digest at the codegen
  gate, not before.
- **Don't build the eager-full object model** — lazy/warm-on-demand (§6.2).

---

## 13. References

**Transport mechanics verified this session (`[src]`):**

- Single in-flight slot, blocking `execute`, FIFO queue, positional rendezvous,
  no request-id: `control_mode/session.rs:8-9,146,197,201,282-289,354-384`.
- Sans-IO line dispatch (body → `BodySink`, events → `Handler`); the `inflight`
  slot; `take_reply` stashing: `control_mode/parser.rs:30,40-48,56-64,69-138`.
- `%begin/%end/%error` framing: `control_mode/parser.rs:117-138`; `%exit`:
  `control_mode/parser.rs:85-90`.
- Two-stream seam ("no `on_block`"), kind-only `Interest`, single-callback
  `Handler`, no object affinity: `control_mode/command.rs:1-8,81-135`.
- `Command` trait fusing render+`push_body_line`+`finish`; `RawCommand` proving
  the factored pattern already exists in-tree:
  `control_mode/command.rs:21-33,50-79`.
- Unbounded pump channel + all-or-nothing `no-output` opt-out:
  `control_mode/session.rs:146-157`.
- The four row codecs chosen ad hoc per command: `control_mode/typed.rs:9-24`;
  skip-on-malformed behavior: `control_mode/typed.rs:96`.
- The 21-variant `Notification` enum — the mixed complete-replacement /
  bare-invalidation payloads that defeat an "authoritative" fold:
  `control_mode/notification.rs:13-99` (esp. `:20-22` `%sessions-changed`,
  `:35-40` `%window-pane-changed`, `:53-62` `%layout-change`,
  `:73-75` `%pane-mode-changed`).
- `TmuxCommand::Display` (not a safe control-line encoder): `commands/tmux_command.rs:83-89`.

**Synthesis artifacts this doc resolves:**

- [`stream2-syn.glm-5-2.md`](stream2-syn.glm-5-2.md) — my prior syn (stream-native
  core, req/res as projection, two-halves registry, 12-row catalog). This doc
  takes its catalog discipline, Layer-4 framing, and §9 req/res treatment; corrects
  its rows 11/12 and retires its "two halves" framing.
- [`stream2-syn.gpt-5-6-terra.md`](stream2-syn.gpt-5-6-terra.md) — terra's syn
  (catalog + runtime registry, honest projections). This doc takes its backbone:
  `SchemaCatalog`/`SessionRuntime`, `Draining`, `ObjectState`, global-bounded
  ingress, `MalformedRowPolicy`, subscription-before-refresh, terminal-outcomes.

**Foundational artifacts (not re-litigated):**

- [`stream.md`](stream.md), [`stream2.glm.md`](stream2.glm.md),
  [`stream2.m3.md`](stream2.m3.md) — the stream2 wave this all builds on.
- [`proposal2-syn.glm.md`](proposal2-syn.glm.md),
  [`…-syn.gpt-5-6-terra.md`](proposal2-syn.gpt-5-6-terra.md),
  [`…-syn.glm-5-2.md`](proposal2-syn.glm-5-2.md) — the consensus Layer-0
  foundation (Invocation + tested encoder, parser-off-command, schema-driven
  replies, version-as-data).
- [`.design/parser-libraries/discussion.md`](../parser-libraries/discussion.md)
  — the stable ADR on framing vs grammar.

**External references:**

- CQRS / event-sourcing: the write/read-model split (catalog row 10's queue
  separation) — though, per ADR-4, the write-model here is an honestly fallible
  projection, not an authoritative store.
- Sans-IO Rust: [sans-IO](https://sans-io.readthedocs.io/); the `Parser` is
  already sans-IO on the protocol side, extended here to the catalog.
