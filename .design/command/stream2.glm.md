---
type: Design architecture
title: The session is a registry — an integrated, handle-centric architecture
description: A forward-looking architecture for tmux-interface-control in which the pump is built-in, the session owns a single internal Registry that holds everything in flight (the in-flight query slot, the subscription table, the live object map, and the session lifecycle), and consumers declare intent (a query type, a schema, a watch) and receive typed handles — never decoders. Integration moves from the call site into the registry. The design is specified as a catalog of invalid states made unrepresentable at the registry boundary, with the mechanism that forbids each. Streaming is first-class and load-bearing; the schema couples format and decoder; events are object-scoped subscriptions; backpressure is per-subscription and never corrupts the authoritative model. This is the direction the command-architecture wave was missing, and the layer its type work feeds.
resource: .design/command/stream2.glm.md
tags: [architecture, registry, streaming, events, subscriptions, object-identity, async, backpressure, invalid-states, schema]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/session.rs, control_mode/parser.rs, control_mode/command.rs"
    author: ai:glm
  - id: stream-concern
    title: ".design/command/stream.md — the batching-boundary finding this builds on"
    author: ai:glm
  - id: discussion
    title: "Session discussion: built-in pump, system-resolved decoders, invalid-states-unrepresentable, the registry"
    author: human:rektide + ai:glm
---

# The session is a registry — an integrated, handle-centric architecture

A forward-looking architecture for `tmux-interface-control`. This is a
**direction**, written to be built, not a survey. It commits to one shape and
marks its open questions, rather than hedging into options.

The thesis, in one line:

> **A control session is not a connection you send commands down and read
> replies from. It is a registry of everything in flight — queries,
> subscriptions, live objects — and the consumer's only job is to declare intent
> and hold the handle the registry hands back.**

Everything in this doc is downstream of that reframe. The prior wave refactored
the *types* of commands and replies; this doc is about the *runtime* that serves
them. The two are not in competition: the wave's query/schema/invocation work is
the **intent layer**; this registry is the **execution and lifecycle layer** that
turns intent into a streaming system.

**Provenance:** claims about the existing transport are verified against source
(`[src]`). The architecture is `[inf]` — design, not fact.

---

## 1. The thesis

The current code and every prior proposal share one assumption: the session is a
transport — you send a command, you block, you get a reply. The wave made that
transport's *types* better. But the actual goal — **interface control** — is a
reactive, event-driven, stream-shaped problem, and a transport-shaped session
can never serve it without a second rewrite.

The reframe: **the session owns a single internal `Registry`** that is the
authoritative ledger of all in-flight work:

- the **in-flight query slot** (one, protocol-forced) and its decoder;
- the **subscription table** (N subscriptions, object-scoped, backpressured);
- the **live object map** (panes / windows / sessions, folded from snapshots and
  deltas);
- the **session lifecycle** (attaching → live → tearing-down → dead).

The consumer **never** constructs or selects a decoder, never composes a spec
with a parser at a call site, never picks a codec. The consumer declares *intent*
— a typed query (`query::Panes`), a schema (`PaneSchema::fields(&[…])`), or a
watch (`observe_pane("%5")`) — and the registry resolves the mechanism: the
codec, the decoder, the routing, the backpressure, the lifecycle. The consumer
receives a **typed handle** (`StreamHandle<Pane>`, `SubHandle<Event>`,
`PaneHandle`) and holds it. That is the entire integration surface.

### 1.1 Integration moves from the call site into the registry

This is the fork that decides everything, stated plainly:

| where the decoder pairing happens | camp | consequence |
|---|---|---|
| **the call site** (consumer composes spec × decoder) | deepseek | maximal flexibility; maximal invalid pairings |
| **the trait / associated type** (query carries decoder) | glm2, gpt | safe-ish, but the consumer still names the decoder transitively |
| **the registry** (system resolves from intent) | **this design** | no pairing surface exists; the invalid pairing is unrepresentable |

The third row is the point. DeepSeek's flexibility — "any decoder for any spec"
— *is* the invalid state. The consumer can pair a `list-panes` invocation with a
`PanePidDecoder` and the type system shrugs. Bolting on associated types to
recover safety is fighting that design's grain. The registry model removes the
pairing surface entirely: there is no API where a caller marries a decoder to an
invocation, so there is no invalid pairing to represent. **Integration is
preserved, but it happens inside the system, giving the consumer handles instead
of components.**

Crucially, the consumer still *influences* the decoder — transitively, through
the intent they declare (a query type fixes its schema; a dynamic schema fixes
its fields). What they cannot do is express an *invalid* pairing. That is the
whole of "make invalid states unrepresentable" applied where it matters.

---

## 2. The layered architecture

Four layers, each a deep module, each independently landable. Names are
illustrative; the responsibilities are the commitment.

```
┌─────────────────────────────────────────────────────────┐
│ 4. Object model   PaneHandle / WindowHandle / SessionHandle│  reactive consumers
│                   live map: snapshots ⊕ deltas           │  (the destination)
├─────────────────────────────────────────────────────────┤
│ 3. Consumer surface   StreamHandle<Row>  SubHandle<Event> │  typed handles
│                       (the ONLY integration surface)      │  (never decoders)
├─────────────────────────────────────────────────────────┤
│ 2. Registry         query slot · subscription table       │  THE BRAIN
│                     object map · lifecycle · epochs       │  all invariants here
├─────────────────────────────────────────────────────────┤
│ 1. Pump (built-in)  owns socket · framing · sans-IO route │  no decoder choice
├─────────────────────────────────────────────────────────┤
│ 0. Wire             Invocation + tested encoder           │  (the wave's seam)
└─────────────────────────────────────────────────────────┘
```

- **Layer 0 — the wire.** The `Invocation` + dedicated, tested control-line
  encoder. Structured name + ordered arg words, never a joined string. This is
  the wave's serialization seam, adopted unchanged. Substrate, not subject.
- **Layer 1 — the pump.** Owns the child process, the socket, the `%begin/%end`
  framing, and sans-IO line dispatch. Emits every line into the registry. Has
  **no** decoder-selection authority — it routes by line shape, and the registry
  owns the rest. Built-in; not a knob.
- **Layer 2 — the registry.** The subject of this doc. See §3.
- **Layer 3 — the consumer surface.** Typed handles only. See §4.
- **Layer 4 — the object model.** The live, reactive view. See §5.

The reason to name the layers: the wave was stuck at Layers 0–3 of a
*request/response* mental model. Interface control lives at Layer 4, and Layers
2–3 are what make 4 possible without a rewrite.

---

## 3. The Registry — the brain

The registry is a single internal struct owned by the session. It holds four
ledgers, each with an invariant it enforces *by construction*. This is where
every invalid state in the catalog (§6) is made unrepresentable.

### 3.1 Ledger one — the in-flight query slot

```rust
struct QuerySlot {
    // The ONE in-flight query. tmux serializes; the protocol has no request-id,
    // so there can never be a second. (protocol-forced, [src parser.rs:30])
    inflight: Option<QueryState>,   // Option = single-occupancy, by type
}
struct QueryState {
    epoch: Epoch,                    // generation token; gates delivery
    decoder: Box<dyn RowDecoder>,    // owned by the slot, NOT the caller
    reply_tx: Sender<…>,             // the one waiter
}
```

- **Invariant:** exactly one query in flight. `Option` enforces single-occupancy;
  there is no representation for "two in flight."
- **Why the decoder lives here:** the consumer declared a query type; the
  registry resolved the decoder; the slot owns it for the query's lifetime. The
  caller never touches it.
- **Epoch:** each occupancy stamps a generation. Rows are deliverable only to the
  live epoch. Cancel = retire the decoder and bump the epoch; subsequent body
  lines are drained-and-discarded by the pump until `%end` frees the slot. A late
  row can never reach a new consumer, because there is no decoder at an old epoch
  to route it through.

### 3.2 Ledger two — the subscription table

```rust
struct SubTable {
    subs: HashMap<SubId, SubState>,
}
struct SubState {
    filter: EventFilter,             // by kind AND by object id (affinity)
    queue: BoundedQueue<Event>,      // per-subscription backpressure
    epoch: Epoch,
}
```

- **Invariant:** an event is delivered only to a `SubId` present in the table at
  its epoch. Cancellation = remove the `SubId`; the very next dispatch finds no
  entry and drops the event for that consumer. There is no representation for
  "deliver to a cancelled subscription."
- **Affinity:** the filter is object-scoped (`%5`, `@3`, `$1`), not just
  kind-scoped. This is what the watch scenario needs and today's kind-only
  `Interest` bitmask (`command.rs:84-91`) cannot express. `[src]`
- **Backpressure is per-subscription and local.** See §6.3.

### 3.3 Ledger three — the live object map

```rust
struct ObjectMap {
    panes: HashMap<PaneId, PaneState>,
    windows: HashMap<WindowId, WindowState>,
    sessions: HashMap<SessionId, SessionState>,
}
```

The map is the **fold of snapshots (query replies) and deltas (events)** into a
single authoritative, lossless view of tmux state. This is the CQRS-ish split
that resolves the backpressure dilemma:

- The **registry** updates the map from *every* event, losslessly, internally —
  before and independent of any consumer delivery. The map is the write-model;
  it never desyncs.
- **Consumers** subscribe to bounded *read-views* over the event stream. If a
  consumer's queue overflows, that consumer may miss events, but the map stays
  correct — and the consumer can always re-sync from it.

Because the registry owns the model losslessly, consumer backpressure can never
corrupt the model. (More in §6.3.) The map is **lazy**: it warms from whatever
queries and events have flowed, and `observe()` triggers a targeted query only
if the object isn't cached — so a minimal consumer never pays for a
list-everything. (Eager-full-model is a considered alternative, deferred; see §8.)

### 3.4 Ledger four — the lifecycle

```rust
enum Lifecycle { Attaching, Live, TearingDown, Dead }
```

Every operation checks it. `execute` on a `TearingDown` session is refused; a
`%exit` transitions to `Dead` and fails all outstanding handles with a typed
`SessionError`. There is no representation for "query against a dead session
that silently hangs."

---

## 4. The consumer surface — handles, not decoders

The entire integration surface is three handle types. The consumer holds one of
these; everything else is internal.

```rust
// A query: declare intent, receive a row-stream. One in flight (protocol), but
// the consumer meets rows as they arrive — not a batch at %end.
let mut rows: StreamHandle<Pane> = session.execute(query::Panes::new().all())?;
while let Some(row) = rows.next().await { … }        // incremental

// A subscription: declare a watch, receive an object-scoped event stream.
let mut out: SubHandle<PaneOutput> = session.watch_output("%5")?;
while let Some(bytes) = out.next().await { … }       // indefinite

// An object: observe a pane across its lifetime.
let pane: PaneHandle = session.observe_pane("%5")?;   // warm from map, then live
while let Some(ev) = pane.events().await {
    match ev { PaneEvent::Output(b) => …, PaneEvent::Closed => break, … }
}
```

Properties that fall out:

- **`execute_collect`** is a convenience — `stream.collect()` over a fixed schema
  — for the batch-shaped caller. It is sugar atop the stream, not the foundation.
- **Dropping a handle cancels it** (RAII). A dropped `StreamHandle` retires the
  decoder and frees the slot; a dropped `SubHandle` removes the subscription.
  Cancellation is not a separate API; it is the absence of the handle.
- **The typed `Vec<Pane>` is `StreamHandle<Pane>.collect()`** over a fixed
  schema. The power user's dynamic schema and the typed query are the *same*
  mechanism at two field-widths — the schema couples format and decoder (§6.1),
  so the catalog/query distinction of the batch world dissolves into one
  schema-driven stream.

---

## 5. The object model — snapshots ⊕ deltas, folded live

This is the layer interface-control actually wants, and the one no prior
document engaged.

**A query is a snapshot. An event is a delta. The object map is the fold of
both.** A reactive consumer should almost never issue a query directly; it
should read the map (current state) and stream deltas (changes). Attaching a UI
mid-session is then trivial: the map is warm, `observe_*` yields present state
immediately, then live updates — no query round-trip, no "query then subscribe
and hope nothing changed in between" race. The registry *is* the race-free
rendezvous between snapshot and delta.

Object handles are the home for identity:

```rust
struct PaneHandle {
    id: PaneId,                       // stable across the pane's life
    state: watch::Receiver<PaneState>,// current snapshot, live-updated
    events: SubHandle<PaneEvent>,     // lifecycle deltas
}
```

- `state` is the folded current value (from the map); `events` is the delta
  stream. Both are scoped to one id.
- `PaneEvent::Closed` ends the stream and marks the map entry gone. Subsequent
  `observe_pane("%5")` is refused or returns a born-dead handle — the dead-object
  invalid state is unrepresentable (§6).

The map is maintained by the registry from events alone once warm, so the
common case ("I care about these three panes") costs no full-system query.

---

## 6. The invalid-states catalog — the design spec

This is the heart of the architecture, stated as the principle the user keeps
invoking: **make invalid states unrepresentable — at the registry boundary.**
Each row names an invalid state and the mechanism that makes it unrepresentable.
This table *is* the spec; if a row can't be guaranteed by construction, the
design has a hole.

| # | invalid state | mechanism that forbids it |
|---|---|---|
| 1 | two queries in flight | the query slot is `Option<QueryState>`; single-occupancy is a type fact, not a check (`[src parser.rs:30]`, protocol-forced) |
| 2 | wrong decoder paired with a query | no API surface pairs a decoder with an invocation; the schema determines the decoder; there is no `execute(spec, decoder)` |
| 3 | wrong codec for a command/version | the schema declares its codec(s) and version availability; the registry validates against the negotiated tmux version → `CodecError::Unsupported`, never a mis-parse |
| 4 | subscribe to a dead object | the object map knows the id is gone; `observe()` is refused or returns a born-dead handle |
| 5 | late row from a cancelled query leaks to a new consumer | the decoder is retired with the slot; the epoch gates delivery; the pump drains-and-discards to `%end` |
| 6 | event delivered to a cancelled subscription | dispatch looks up `SubId` in the live table; a removed `SubId` has no entry; no representation for stale delivery |
| 7 | stream ends mid-row as a silent partial value | the stream terminates with a typed `StreamError::Incomplete`, not a half-filled `Vec` |
| 8 | query against a tearing-down session | the lifecycle gate refuses `execute` on `TearingDown`; `%exit` → `Dead` fails all handles with `SessionError` |
| 9 | a format variable the running tmux lacks | schema availability vs negotiated version → `CodecError::Unsupported` at schema-resolution time, not a runtime row mismatch |
| 10 | backpressure silently unbounded (DoS) | every subscription has a `BoundedQueue` with a declared full-policy; unbounded is not constructible |
| 11 | consumer backpressure corrupts the state model | the registry owns the map losslessly (write-model); consumers get bounded views (read-model); the two never share a queue |
| 12 | correlating an event with the query that caused it | events carry the epoch / causal token the registry stamps; a `%pane-changed` resulting from *my* `split-window` is linkable to that query's epoch |

Row 12 deserves emphasis: today, "the `%pane-changed` that resulted from my
mutation" is on a disjoint channel from the query that caused it — there is no
join. Stamping events with the causal epoch makes causality representable, which
is the difference between an event firehose and an event *log*.

### 6.1 Where the `-F`/decoder mismatch went

The batch world's flagship invalid state — "caller sets a custom `-F`, the fixed
decoder misreads it" — does not appear in the catalog because **streaming
dissolved it**. When the schema emits the format string and the row decoder from
one declaration (rows 2–3), they cannot disagree; there is no longer a typed
query with a hidden fixed format to desync. The gospel's batch-world target is
obsolete — and the effort it represented is redirected here, to the lifecycle
and registry invariants that streaming actually depends on.

---

## 7. Decoder resolution — the "intelligent decoder" concretely

The consumer never picks a decoder, but the system picks an *intelligent* one.
The resolution is a pure function the registry owns:

```
query type Q            ──associated──▶  Q::Schema
Schema + tmux version   ──resolve─────▶  Codec          (q:+shlex | tab | single-buffer | default-output)
Schema + Codec          ──build───────▶  Decoder        (concrete, owned by the query slot)
```

The caller names `Q` (or supplies a dynamic `Schema`); everything below the
first arrow is internal. The codec knowledge currently scattered per-command in
`typed.rs` (`[src typed.rs:9-24]` — the four row shapes, chosen ad hoc per impl)
centralizes into one schema→codec table, parameterized by version. Consequences:

- **A new command** is "register its schema (fields, codec, availability)," not
  "pick a decoder at every call site." Consistency by construction.
- **Version-awareness unifies.** The cfg-gate lattice that today gates command
  *flags* migrates to schema *availability* — one mechanism version-gates both
  the `commands/` and the `variables/` worlds. This is a large, previously
  un-named convergence.
- **The dynamic path is intent, not a decoder.** The power user declares
  `PaneSchema::fields(&[…])`; the system builds the decoder. γ survives intact,
  as intent.

---

## 8. Backpressure, cancellation, async — the decided policies

These are decided *at the registry*, not left to the consumer.

**Backpressure.** Every subscription has a bounded queue with a declared
full-policy:

- `Latest` — drop oldest, keep newest. Right for high-volume telemetry (terminal
  output), where recency dominates and stale frames are worthless.
- `Block` — apply pressure back toward the pump. **Only safe for the sole
  consumer of a stream**, else head-of-line blocking stalls everyone.
- `Close` — signal overload and end the subscription (fail loud, not silent).

The registry's own model updates are **lossless and unbounded internally** (they
are small: state transitions, not byte streams); only consumer-facing *delivery*
is bounded. The all-or-nothing `no-output` opt-out (`[src session.rs:149-157]`)
is replaced by per-subscription flow control. Open question to prototype:
whether `%output` (the one genuinely high-volume, byte-heavy stream) needs a
coalescing policy that merges adjacent byte chunks, or a `Latest` frame policy —
this is the highest-risk backpressure decision (§9).

**Cancellation.** RAII. Drop a handle → the registry removes it → the pump
discards subsequent lines for that epoch. A cancelled query's remaining
`%begin…%end` block is drained-and-discarded (tmux will emit it regardless) until
`%end` frees the slot. Cancellation-safety is the argument for the decoder living
in the slot (droppable) rather than fused to the command (not) — which is
exactly the wave's parser-off-command move, repurposed.

**Async.** The registry is runtime-agnostic; the handles are the adaptation
layer. Internally the pump is a thread driving the registry; the surface exposes
channels/streams so a **sync** consumer can `recv()` and an **async** consumer
can `.await`. The trait shapes are async-neutral — they never assume the consumer
is a blocking thread, because interface-control consumers overwhelmingly are
not. No mandated runtime (tokio vs async-std vs hand-rolled); the handle adapts.

---

## 9. The escape hatch — deepseek's flexibility at the edge

The registry resolves decoders for everything it knows. For what it does not —
a command with no registered schema, a one-off tmux invocation — there is a raw
path:

```rust
let raw: StreamHandle<String> = session.execute_raw(invocation)?;
```

Here the caller *does* own the decoding (the rows are raw lines), because the
system has no knowledge to resolve from. This is deepseek's flexibility —
**preserved as an explicit escape hatch at the edge, not the composition
primitive at the core.** The 90+ known commands get system-resolved decoders and
typed handles; the long tail gets raw lines. Flexibility where it's needed,
safety by default. The moment a raw command gets a registered schema, it
graduates from the escape hatch to the typed surface with no consumer-visible
API change — the handle just gains a typed `Row`.

---

## 10. How this relates to the command-architecture wave

Not a replacement — a repositioning.

| the wave (types) | this (runtime) |
|---|---|
| construction (`cmd::`/`query::`) | the **intent** the consumer declares |
| `Invocation` + encoder | Layer 0, adopted unchanged |
| schema (format + decoder coupling) | the registry's decoder-resolution input |
| parser off the command (fresh decoder) | repurposed: decoder lives in the query slot, enabling cancellation |
| integrated ergonomics | preserved as *handles*, not decoder-pairing |

The wave's type work is **necessary and feeds the registry.** The registry is
what turns that type work into a streaming system instead of a nicer batch API.
Build order reflects this: settle the registry and the streaming surface first
(§11), because the wave's query/schema types must be shaped to *serve* it — a
`Query` here yields a `StreamHandle`, not a `Reply`.

---

## 11. What to build first — the revised gate

The prior gate was "one invocation serves both transports." The registry adds a
harder, more load-bearing gate. The prototype is still private and falsifiable,
but it is now a **streaming slice**, not a request/response slice:

1. **A registry with a real query slot and a real subscription table** — one
   in-flight query + two subscriptions, coexisting.
2. **One streaming query** — `list-panes`, consumed as a row-stream (not a batch)
   while a `%output` watcher on one pane flows concurrently.
3. **One object handle** — `observe_pane`, warm-from-map + live deltas, ending
   cleanly on `%window-close`.
4. **A decided backpressure policy** exercised under realistic `%output` volume —
   the highest-risk decision; the one most likely to falsify a naive design.
5. **Every catalog row that can be tested cheaply** — especially 5 (cancelled
   query, no late-row leak) and 6 (cancelled subscription, no stale delivery).

**Decision gate:** advance only if the consumer meets the row-stream, two
subscriptions coexist with a query, the object handle is race-free, and the
backpressure policy holds under load. If it fails, fix the registry — do not
bolt streams onto a batch-shaped trait.

### Ordering

Streaming is not Phase N. It is the load-bearing constraint the type refactor
must serve. Designing query/schema types first and bolting streams on later is
the failure mode: the batching boundary bakes into the trait shapes (as it did
into today's `Command` trait) and forces a second rewrite. **Settle the
registry; then let the wave's type work serve it.**

---

## 12. What explicitly not to do

- **Don't keep `execute() -> Reply` as the foundation.** It is the batching
  boundary. It survives only as `execute_collect` sugar atop a stream.
- **Don't expose decoder selection to the consumer.** No `execute(spec, decoder)`,
  no call-site composition. The pairing surface is the invalid state.
- **Don't let a single consumer's backpressure block the pump globally.**
  Per-subscription bounded queues; the registry's model updates are never gated
  by a consumer.
- **Don't mandate an async runtime.** The registry is runtime-agnostic; handles
  adapt to sync or async consumers.
- **Don't pursue concurrent queries.** The protocol forbids it (no request-id,
  serial server). The win is concurrent *streams* (rows + events + watches), not
  concurrent *queries*.
- **Don't build the eager-full object model first.** The map is lazy/warm-on-
  demand; a minimal consumer must not pay for a list-everything.
- **Don't let consumer delivery and model-maintenance share a queue.** That is
  the corruption path (row 11).

---

## 13. References

Existing transport mechanics verified this session (`[src]`):

- Single in-flight slot, FIFO queue, blocking `execute`, positional rendezvous:
  `control_mode/session.rs:146,197,201,282-289,354-384`.
- Sans-IO line dispatch (body → `BodySink`, events → `Handler`); the `inflight`
  slot: `control_mode/parser.rs:30,40-48,69-138`.
- Two-stream seam ("no `on_block`"), kind-only `Interest`, single-callback
  `Handler`, no object affinity: `control_mode/command.rs:1-8,81-135`.
- Unbounded pump channel + all-or-nothing `no-output`: `control_mode/session.rs:146-157`.
- The four row codecs chosen ad hoc per command: `control_mode/typed.rs:9-24`.

Sibling artifacts referenced conceptually, not re-litigated:
`.design/command/stream.md` (the batching-boundary finding this builds on).
