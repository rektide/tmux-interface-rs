---
type: Design synthesis
title: "Stream2 synthesis — one stream-native core, req/res as its projection"
description: A best-of-breed synthesis of the stream2 wave (stream.md + stream2.glm + stream2.m3) read against the command-architecture consensus (proposal2-syn.glm / -gpt / -glm-5-2). Commits to one architecture: a stream-native core whose primitive is the row-stream and the object-scoped event stream; request/response is a degenerate, zero-friction projection (collect-the-stream) over the same core; the schema-graph registry is the single substrate that makes both safe; the object model is the lossless fold where snapshot meets delta. States the layered architecture, the registry's static+dynamic halves, the consumer surface (handles, never decoders), the invalid-states catalog enforced at the registry boundary, the decided backpressure/cancellation/async policies, and a predecessor-attribution ledger (upsides/downsides). Secondary focus: an ADR-style alternatives section contrasting this design against the transport-shaped session, call-site decoder composition, the eager content-addressed reactive registry, and batch-first-with-streaming-edges.
resource: .design/command/stream2-syn.glm-5-2.md
tags: [architecture, streaming, request-response, registry, schema-graph, object-model, subscriptions, backpressure, invalid-states, async, synthesis, adr]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: stream-md
    title: ".design/command/stream.md — the batching-boundary finding (the pump streams, the API batched)"
    author: ai:glm
  - id: stream2-glm
    title: ".design/command/stream2.glm.md — the session is a registry (handle-centric, invalid-states catalog)"
    author: ai:glm
  - id: stream2-m3
    title: ".design/command/stream2.m3.md — the registry is the substrate (content-addressed, versioned, subscribable, sans-IO)"
    author: ai:m3
  - id: syn-glm
    title: ".design/command/proposal2-syn.glm.md — command architecture deep seams (consensus foundation)"
    author: ai:glm
  - id: syn-gpt
    title: ".design/command/proposal2-syn.gpt-5-6-terra.md — invocation, query schemas, safe transports"
    author: ai:gpt-5-6-terra
  - id: syn-glm52
    title: ".design/command/proposal2-syn.glm-5-2.md — code as projection of a capability table; version-as-data; transport trait + replay"
    author: ai:glm-5-2
  - id: deepseek
    title: ".design/command/proposal2.deepseek-v4-pro.md — the coupling is the trait (call-site composition camp)"
    author: ai:deepseek-v4-pro
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/{session,parser,command,notification,typed}.rs"
    author: ai:glm-5-2
  - id: parser-adr
    title: ".design/parser-libraries/discussion.md — stable ADR: framing hand-rolled, winnow for grammars only"
    author: opencode (verified human:rektide)
---

# Stream2 synthesis — one stream-native core, req/res as its projection

A best-of-breed synthesis of the stream2 wave. Inputs: [`stream.md`](stream.md)
(the batching-boundary finding), [`stream2.glm.md`](stream2.glm.md) (the session
*is* a registry — handle-centric, invalid-states catalog), and
[`stream2.m3.md`](stream2.m3.md) (the registry *is* the substrate —
content-addressed, versioned, subscribable, sans-IO). Read against the
command-architecture consensus ([`proposal2-syn.glm`](proposal2-syn.glm.md),
[`…-gpt-5-6-terra`](proposal2-syn.gpt-5-6-terra.md),
[`…-glm-5-2`](proposal2-syn.glm-5-2.md)). Written by `ai:glm-5-2`, the same voice
that wrote the capability-table synthesis — which means where this doc diverges
from `stream2.glm.md` or `stream2.m3.md`, it is me reconciling my own earlier
instincts with theirs.

**Provenance legend:**

- `[src]` — verified against `tmux-interface` source this session (`file:line` given).
- `[inf]` — projection / opinion, not a verified fact.
- `[probe-needed]` — open question that needs an experiment.

Nothing has shipped or launched, so this doc is unconstrained by migration; it
is written to *direct* the build, not to paper over it. It commits to one shape
and marks its open questions, rather than hedging into options. The §11
ADR-style section contrasts the alternatives this shape rejects.

---

## 0. Bottom line up front

1. **There is one core, and it is stream-native.** The pump already streams every
   line tmux emits (`[src parser.rs:69-138]`); the API batched it
   (`[src session.rs:354-384]`). The architecture's primitive is therefore the
   **row-stream** (for queries) and the **object-scoped event stream** (for
   subscriptions). Request/response is *not a peer mode* — it is the degenerate,
   zero-friction projection `stream.collect()` over a fixed schema. `[src]` + `[inf]`
2. **The registry is the substrate, and it has two halves.** A *static* half —
   the **schema-graph** (what `stream2.m3` calls the content-addressed, versioned
   catalogue of commands/variables/options/events) — and a *dynamic* half — the
   **runtime ledger** (the in-flight query slot, the subscription table, the live
   object map, the lifecycle — `stream2.glm`'s four ledgers). The two halves are
   one registry: the static half *describes* tmux's surface; the dynamic half
   *tracks* a live session against it. `[inf]`
3. **The schema is the single seam between stream and req/res, and between the
   two halves of the registry.** One schema declaration emits the `#{…}` format
   string, the row decoder, the typed struct, *and* is the registry entry
   (content-addressed, version-pinned). Schema-coupling dissolves the
   format↔decoder mismatch by construction (`[src formats/formats_output.rs:40-44]`
   index-panic becomes statically impossible) and makes req/res a typed
   `.collect()` rather than a separate API. `[inf]`
4. **The consumer never selects a decoder and never composes spec × parser at a
   call site.** They declare *intent* — a query type, a schema, a watch — and
   receive a **typed handle**. Integration moves from the call site into the
   registry. This is `stream2.glm`'s fork, and it is right: the call-site
   pairing surface *is* the invalid state (you can pair `list-panes` with a
   `PanePidDecoder` and the type system shrugs). `[inf]`
5. **Backpressure is per-subscription; the authoritative model is never gated by
   a consumer.** This is the load-bearing CQRS split: the registry updates the
   object map *losslessly and internally* from every event; consumers get
   *bounded read-views*. A slow pane watcher degrades locally; the map stays
   correct and a dropped consumer re-syncs from it. `[inf]`
6. **Cancellation is RAII, gated by epochs.** Drop a handle → the registry
   removes it → the pump drains-and-discards the remainder to `%end`. A late row
   from a cancelled query can never reach a new consumer because there is no
   decoder at the old epoch to route it through. `[inf]`

The rest of this doc makes those six claims concrete, attributes every move to
its predecessor (§10), and contrasts the rejected alternatives in ADR form (§11).

---

## 1. The reframe, stated once and sharply

Every prior design — including my own — inherits a *transport-shaped* mental
model: a session is a connection you send commands down and read replies from.
`stream.md` proved the pump already streams and the API batched it; the wave then
refactored the *types* above that batching boundary without questioning the
boundary itself.

The reframe this synthesis commits to:

> **A control session is a stream-native reactor. It owns a registry that is the
> authoritative ledger of everything in flight — the schema-graph describing
> tmux's surface, plus the runtime ledger of queries, subscriptions, and live
> objects. The consumer declares intent and holds a typed handle. The stream is
> the primitive; req/res is `collect`.**

This is *not* "add streaming to a req/res library." It is the opposite: req/res
is what you get when you pull the whole stream. The reason this is the right
inversion — and not a power-user conceit — is §3's object model: the thing
*interface control* actually wants (watch pane `%5` across its lifetime) has **no
req/res shape at all** (`[src]` — today's `Interest` kind-bitmask
`command.rs:84-91` cannot express "only `%output` for `%5`"). A library whose
primitive is req/res can never express the watch scenario without a second
rewrite; a library whose primitive is the stream expresses req/res for free.

---

## 2. The layered architecture

Five layers, each a deep module, each independently landable. Names are
illustrative; the ownership boundaries are the commitment.

```mermaid
flowchart TB
    subgraph Consumer["consumer (the destination)"]
        UI["reactive UI / LSP / REPL / batch caller"]
    end
    subgraph Core["the session — one stream-native reactor"]
        L4["4. Object model<br/>PaneHandle / WindowHandle<br/>live map: snapshots ⊕ deltas"]
        L3["3. Consumer surface<br/>StreamHandle Row · SubHandle Event · collect() = req/res<br/>(the ONLY integration surface — never decoders)"]
        L2s["2a. Registry: static half<br/>schema-graph · content-addressed<br/>versioned · sans-IO"]
        L2d["2b. Registry: dynamic half<br/>query slot · subscription table<br/>object map · lifecycle · epochs<br/>(THE BRAIN — all invariants here)"]
        L1["1. Pump (built-in)<br/>owns socket · framing · sans-IO route<br/>no decoder-selection authority"]
        L0["0. Wire<br/>Invocation + tested control-line encoder<br/>(the consensus seam, adopted unchanged)"]
        L0 --> L1 --> L2d
        L2s -. resolves decoders / validates version .-> L2d
        L2d --> L3 --> L4
    end
    L4 --> UI
```

- **Layer 0 — the wire.** The structured `Invocation` (name + ordered arg words,
  never a joined string) plus a dedicated, tested control-line encoder. This is
  the consensus foundation (`[src tmux_command.rs:83-89]` joins with a bare space
  and never escapes — it is *not* that encoder). Substrate, not subject. `[src]` + `[inf]`
- **Layer 1 — the pump.** Owns the child process, the socket, the
  `%begin/%end`/`%error` framing, and sans-IO line dispatch (`[src parser.rs:69-138]`).
  It routes every line by its leading token and emits into the registry. It has
  **no** decoder-selection authority. Built-in; not a knob. `[src]` + `[inf]`
- **Layer 2a — the registry's static half (schema-graph).** The content-addressed,
  versioned, sans-IO catalogue of tmux's command/variable/option/event surface.
  `stream2.m3`'s substrate. It is *data* — constructible from a CBOR blob with no
  I/O. See §4.
- **Layer 2b — the registry's dynamic half (runtime ledger).** `stream2.glm`'s
  four ledgers — query slot, subscription table, object map, lifecycle — plus the
  epoch machinery. This is where every invalid state in the catalog (§7) is made
  unrepresentable. See §5.
- **Layer 3 — the consumer surface.** Typed handles only. `StreamHandle<Row>`,
  `SubHandle<Event>`, and `.collect()` which yields req/res. See §6.
- **Layer 4 — the object model.** The live, reactive view: snapshots ⊕ deltas
  folded into per-object handles. This is the layer *interface control* lives at,
  and the one no prior proposal before the stream2 wave engaged. See §3 / §8.

The reason to name the layers: the wave was stuck at Layers 0–3 of a
*request/response* mental model. Interface control lives at Layer 4, and Layers
2–3 are what make 4 possible without a rewrite.

---

## 3. The object model — where snapshot meets delta

This is the load-bearing layer for the project's namesake (*interface control*),
so it comes first in the conceptual tour even though it sits at the top of the
stack.

**A query is a snapshot. An event is a delta. The object map is the fold of
both.** Events refer to panes, windows, sessions, and clients by **stable id**
(`%window-id @3`, `%pane-id %5`, `%session-id $1` — `[src notification.rs:13-99]`).
A reactive consumer does not want a flat firehose of `PaneModeChanged` events; it
wants to *track pane `%5` across its lifetime* — output produced, mode changed,
closed. That is a per-object sub-stream above the event stream, and it is the
abstraction interface control actually needs.

Object handles are the home for identity:

```rust
struct PaneHandle {
    id: PaneId,                        // stable across the pane's life
    state: watch::Receiver<PaneState>, // current snapshot, live-updated from the map
    events: SubHandle<PaneEvent>,      // lifecycle deltas, scoped to this id
}
```

- `state` is the folded current value (from the map); `events` is the delta
  stream. Both are scoped to one id.
- `PaneEvent::Closed` ends the stream and marks the map entry gone. Subsequent
  `observe_pane("%5")` is refused (or returns a born-dead handle) — the
  dead-object invalid state is unrepresentable (§7).
- **Attaching a UI mid-session is trivial and race-free:** the map is warm,
  `observe_*` yields present state immediately, then live updates. There is no
  "query then subscribe and hope nothing changed in between" race — the registry
  *is* the race-free rendezvous between snapshot and delta.

This is the layer `stream.md` §2.3 named and `stream2.glm` §5 elaborated; this
synthesis makes it the *destination* the whole stack serves.

---

## 4. The registry's static half — the schema-graph

`stream2.m3`'s strongest claim is that the registry's substrate is a single
content-addressed, versioned, sans-IO graph of schema entries, and that the five
partial registries scattered across the crate today (`commands/`, `variables/`,
`control_mode::typed`, `options/`, `formats/` — plus the `Notification` enum as a
sixth `[src notification.rs:13-99]`) are *one* graph with five faces. This
synthesis adopts that claim wholesale, with two refinements.

### 4.1 The five properties, kept; their weight, recalibrated

| property | from | verdict in this synthesis |
|---|---|---|
| **Content-addressed** | m3 §2.1 | **adopted as internal identity**, not a consumer-visible concept. CIDs are the registry's stable identity for dedup, version-negotiation, and (someday) cross-language bindings. They do **not** leak into the consumer surface — a consumer says `query::Panes`, not `cid:Qm…`. This draws the line m3 left fuzzy. `[inf]` |
| **Versioned, with negotiation** | m3 §2.2 | **adopted, and unified with the cfg-lattice retirement.** Today ~35 `#[cfg(feature="tmux_X_X")]` gates are sprayed per-site (`[src notification.rs:14-99]`). Version becomes a *data dimension* keyed by the schema entry's `VersionRange`; the registry's `for_version(v)` selects the live view. This is also `proposal2-syn.glm-5-2` §3's "version-as-data." One mechanism. `[src]` + `[inf]` |
| **Subscribable** | m3 §2.3 | **deferred to a later gate.** A subscribable *schema* registry (LSP completions that update on tmux upgrade) is real but is not load-bearing for streaming. The *runtime* ledger (object map, subscriptions) is subscribable from day one; the *static* schema-graph becomes subscribable only if a forward affordance needs it. Pruning, not rejection. `[inf]` |
| **Sans-IO** | m3 §2.4 | **adopted unchanged.** The static half is pure data + pure transitions; constructible from `&[u8]`; testable without a tmux. This is the property that lets the same registry serve the runtime session, a codegen tool, and (someday) an LSP. `[inf]` |
| **Typed-invalid-states-first** | m3 §2.5 | **adopted and made central.** Every queryable view is a sum type that *includes* the invalid states (`Stable`/`Deprecated`/`Unsupported`/`Unknown`). This is the same gospel — *make invalid states unrepresentable* — applied to the schema itself. `[inf]` |

The recalibration: m3 weighted all five properties equally and lean-adopted CIDs
aggressively. This synthesis keeps content-addressing but **demotes it to an
internal mechanism** (it earns its cost through version-negotiation and dedup,
not through consumer-facing CIDs), and **defers the subscribable-*schema***
property until an affordance demands it. The other three are load-bearing from
day one.

### 4.2 The schema as lingua franca — and the line where it stops

One `SchemaDecl` emits, from one declaration:

- the `#{…}` format string and the row decoder (generated in lockstep — the
  format/decoder mismatch is statically impossible, killing the
  `[src formats/formats_output.rs:40-44]` index-panic class);
- the typed reply struct (today hand-maintained across `variables/pane/pane.rs`
  and `panes_ctl.rs`);
- the command flag/setter surface (today `commands/**`);
- and, for forward affordances, JSON Schema / TS types / doc pages.

**The line where the schema stops:** it does *not* generate version-branched
*render semantics*. tmux's `split-window -l` flips meaning at 3.1
(`[src commands/windows_and_panes/split_window.rs:320-344]`); the schema can
*record* that the flip happened, but the version-branched render hook is
hand-authored *as data* and mechanically dispatched (`proposal2-syn.glm-5-2` §3,
`proposal2.m3` §4.4). Honest limit; accept it. `[inf]`

---

## 5. The registry's dynamic half — the runtime ledger

`stream2.glm`'s four ledgers, with the epoch machinery made explicit. This is
where every catalog row (§7) is enforced by construction.

### 5.1 Ledger one — the in-flight query slot

```rust
struct QuerySlot {
    // The ONE in-flight query. tmux serializes; the protocol has no request-id,
    // so there can never be a second. (protocol-forced, [src parser.rs:30])
    inflight: Option<QueryState>,
}
struct QueryState {
    epoch: Epoch,                   // generation token; gates delivery
    decoder: Box<dyn RowDecoder>,   // owned by the slot, NOT the caller
    sink: RowSink,                  // where rows flow — a stream, not a Vec
}
```

- **Invariant:** exactly one query in flight. `Option` enforces single-occupancy;
  there is no representation for "two in flight." `[src]` (protocol-forced)
- **The decoder lives in the slot, not the caller.** The consumer declared a
  query type; the static registry resolved the decoder; the slot owns it for the
  query's lifetime. The caller never touches it. `[inf]`
- **The sink is a stream, not a `Vec`.** This is the mechanism change vs today:
  rows flow into the consumer's `StreamHandle` as they arrive (`[src parser.rs:134-136]`
  pushes lines today but the result is stashed for later retrieval `[src parser.rs:56-64]`).
  The streaming primitive exists; it is captured but never exposed. `[src]` + `[inf]`
- **Epoch:** each occupancy stamps a generation. Rows deliver only to the live
  epoch. Cancel = retire the decoder and bump the epoch; subsequent body lines
  drain-and-discard until `%end` frees the slot. A late row cannot reach a new
  consumer. `[inf]`

### 5.2 Ledger two — the subscription table

```rust
struct SubTable { subs: HashMap<SubId, SubState> }
struct SubState {
    filter: EventFilter,         // by kind AND by object id (affinity)
    queue: BoundedQueue<Event>,  // per-subscription backpressure
    epoch: Epoch,
}
```

- **Affinity is object-scoped**, not kind-scoped. The filter is `(Kind,
  Option<ObjectId>)` where `ObjectId` is a `PaneId`/`WindowId`/`SessionId`. This
  is what the watch scenario needs and today's kind-only `Interest` bitmask
  (`[src command.rs:84-91]`) cannot express. `[src]` + `[inf]`
- **Invariant:** an event delivers only to a `SubId` present in the table at its
  epoch. Cancellation = remove the `SubId`; the next dispatch finds no entry. No
  representation for "deliver to a cancelled subscription." `[inf]`

### 5.3 Ledger three — the live object map

The **fold of snapshots (query replies) and deltas (events)** into one
authoritative, lossless view. This is the CQRS split that resolves the
backpressure dilemma:

- The registry updates the map from *every* event, losslessly, internally —
  before and independent of any consumer delivery. The map is the **write-model**;
  it never desyncs.
- Consumers subscribe to bounded **read-views**. If a consumer's queue overflows,
  that consumer may miss events, but the map stays correct — and the consumer can
  always re-sync from it.

The map is **lazy**: it warms from whatever queries and events have flowed, and
`observe()` triggers a targeted query only if the object isn't cached — so a
minimal consumer never pays for a list-everything. `[inf]`

### 5.4 Ledger four — the lifecycle

```rust
enum Lifecycle { Attaching, Live, TearingDown, Dead }
```

Every operation checks it. `execute` on a `TearingDown` session is refused; a
`%exit` (`[src parser.rs:85-90]`) transitions to `Dead` and fails all outstanding
handles with a typed `SessionError`. No representation for "query against a dead
session that silently hangs." `[src]` + `[inf]`

---

## 6. The consumer surface — handles, and req/res as their projection

The *entire* integration surface is three handle types. The consumer holds one;
everything else is internal.

```rust
// A query: declare intent, receive a row-stream. One in flight (protocol), but
// the consumer meets rows as they arrive — not a batch at %end.
let mut rows = session.execute(query::Panes::new().all())?;   // StreamHandle<Pane>
while let Some(row) = rows.next().await { /* incremental */ }

// Req/res is the projection. Zero friction, fully typed, same core:
let panes: Vec<Pane> = session.execute(query::Panes::new().all())?.collect().await?;

// A subscription: declare a watch, receive an object-scoped event stream.
let mut out = session.watch_output("%5")?;                     // SubHandle<PaneOutput>
while let Some(bytes) = out.next().await { /* indefinite */ }

// An object: observe across its lifetime. Warm from map, then live deltas.
let pane = session.observe_pane("%5")?;                        // PaneHandle
```

Properties that fall out:

- **Req/res is not a second API.** It is `.collect()` over a fixed schema. The
  power user's dynamic schema and the typed query are the *same mechanism* at two
  field-widths — the schema couples format and decoder (§4.2), so the
  catalog/query distinction of the batch world dissolves into one
  schema-driven stream (`stream.md` §6.3). `[inf]`
- **A blocking req/res ergonomic is preserved for the simple case.** See §9.1 —
  the registry is runtime-agnostic; a sync `collect()` parks the caller while the
  pump feeds rows, exactly as today's `execute()` does, but over the stream
  primitive. Streaming does not punish the batch-shaped caller. `[inf]`
- **Dropping a handle cancels it (RAII).** A dropped `StreamHandle` retires the
  decoder and frees the slot; a dropped `SubHandle` removes the subscription.
  Cancellation is not a separate API; it is the absence of the handle. `[inf]`
- **The escape hatch is at the edge, not the core.** For an unknown command or a
  one-off invocation, `execute_raw(invocation)` yields `StreamHandle<String>` of
  raw lines. This is the call-site flexibility the factored camp wanted
  (`proposal2.deepseek`) — **preserved as an explicit edge hatch, not the
  composition primitive at the core.** The 90+ known commands get system-resolved
  decoders; the long tail gets raw lines. The moment a raw command gets a
  registered schema, it graduates to the typed surface with no consumer-visible
  API change. `[inf]`

---

## 7. The invalid-states catalog — the design spec

The heart of the architecture, stated as the gospel the whole wave keeps
invoking: **make invalid states unrepresentable — at the registry boundary.**
Each row names an invalid state and the mechanism that forbids it. This table
*is* the spec; if a row can't be guaranteed by construction, the design has a
hole.

| # | invalid state | mechanism that forbids it |
|---|---|---|
| 1 | two queries in flight | the query slot is `Option<QueryState>`; single-occupancy is a type fact (`[src parser.rs:30]`, protocol-forced) |
| 2 | wrong decoder paired with a query | no API surface pairs a decoder with an invocation; the schema determines the decoder; there is no `execute(spec, decoder)` |
| 3 | wrong codec for a command/version | the schema declares its codec(s) + version availability; the registry validates against the negotiated tmux version → `CodecError::Unsupported`, never a mis-parse |
| 4 | subscribe to a dead object | the object map knows the id is gone; `observe()` is refused or returns a born-dead handle |
| 5 | late row from a cancelled query leaks to a new consumer | the decoder is retired with the slot; the epoch gates delivery; the pump drains-and-discards to `%end` |
| 6 | event delivered to a cancelled subscription | dispatch looks up `SubId` in the live table; a removed `SubId` has no entry |
| 7 | stream ends mid-row as a silent partial value | the stream terminates with a typed `StreamError::Incomplete`, not a half-filled `Vec` |
| 8 | query against a tearing-down session | the lifecycle gate refuses `execute` on `TearingDown`; `%exit` → `Dead` fails all handles with `SessionError` |
| 9 | a format variable the running tmux lacks | schema availability vs negotiated version → `CodecError::Unsupported` at resolution time, not a runtime row mismatch |
| 10 | backpressure silently unbounded (DoS) | every subscription has a `BoundedQueue` with a declared full-policy; unbounded is not constructible |
| 11 | consumer backpressure corrupts the state model | the registry owns the map losslessly (write-model); consumers get bounded views (read-model); the two never share a queue |
| 12 | correlating an event with the query that caused it | events carry the epoch/causal token the registry stamps; a `%pane-changed` resulting from *my* `split-window` is linkable to that query's epoch |

Row 12 deserves emphasis: today, "the `%pane-changed` that resulted from my
mutation" is on a disjoint channel from the query that caused it — there is no
join (`[src command.rs:1-8]` — the two-stream seam, "no `on_block`"). Stamping
events with the causal epoch makes causality representable: the difference
between an event firehose and an event *log*.

**Where the batch-world flagship mismatch went.** The `-F`/decoder mismatch
("caller sets a custom `-F`, the fixed decoder misreads it") does not appear in
the catalog because **streaming dissolved it** (§4.2): when the schema emits the
format string and the row decoder from one declaration, they cannot disagree. The
effort that represented is redirected to the lifecycle/registry invariants
streaming actually depends on.

---

## 8. Backpressure, cancellation, async — the decided policies

Decided *at the registry*, not left to the consumer.

### 8.1 Backpressure

Every subscription has a bounded queue with a declared full-policy:

- **`Latest`** — drop oldest, keep newest. Right for high-volume telemetry
  (terminal output), where recency dominates and stale frames are worthless.
- **`Block`** — apply pressure back toward the pump. **Only safe for the sole
  consumer of a stream**, else head-of-line blocking stalls everyone.
- **`Close`** — signal overload and end the subscription (fail loud, not silent).

The registry's own model updates are **lossless and unbounded internally** (they
are small: state transitions, not byte streams); only consumer-facing *delivery*
is bounded. The all-or-nothing `no-output` opt-out (`[src session.rs:149-157]`,
`[src command.rs:85-88]`) is replaced by per-subscription flow control. `[src]` + `[inf]`

> `[probe-needed]` Whether `%output` (the one genuinely high-volume, byte-heavy
> stream) needs a coalescing policy that merges adjacent byte chunks, or a
> `Latest`-frame policy, is the highest-risk backpressure decision (§13).

### 8.2 Cancellation

RAII, everywhere. Drop a handle → registry removes it → pump discards subsequent
lines for that epoch. A cancelled query's remaining `%begin…%end` block is
drained-and-discarded (tmux emits it regardless) until `%end` frees the slot.
Cancellation-safety is the argument for the decoder living in the *slot*
(droppable) rather than fused to the command (not) — which is the consensus
"parser-off-command" move, repurposed. `[inf]`

### 8.3 Async — runtime-agnostic core, adapting handles

The registry and pump are runtime-agnostic; the handles are the adaptation layer.
Internally the pump is a thread driving the registry; the surface exposes
channels/streams so a **sync** consumer can `recv()`/`collect()` (parking the
caller exactly as today) and an **async** consumer can `.await`. The trait shapes
are async-neutral — they never assume the consumer is a blocking thread, because
interface-control consumers overwhelmingly are not. No mandated runtime (tokio vs
async-std vs hand-rolled); the handle adapts. `[inf]`

This is the resolution of the tension between `stream.md`/`stream2.glm` (full
async-neutral) and `proposal2-syn.glm-5-2` §5 (keep `execute()` sync, only the
event path streams): **the core is sync-internal and runtime-agnostic; the stream
primitive means req/res and events share one mechanism; the simple req/res path
retains a blocking ergonomic via `collect()`.** Neither camp's extreme; the
stream primitive subsumes the debate.

---

## 9. How req/res and streams coexist without one punishing the other

The user's explicit requirement — "do streams and req/res nicely" — deserves its
own section, because the failure mode is real: a stream-first design that makes
the simple `list-panes -> Vec<Pane>` case awkward has lost the plot.

The resolution is three commitments:

1. **The stream is primitive; `collect` is sugar, but sugar that compiles to the
   same code path as today's `execute`.** A sync `collect()` parks on a oneshot
   until `%end` and hands back `Vec<Row>` — behaviorally identical to
   `[src session.rs:371-384]`, but over the stream primitive. The batch caller
   writes one extra `.collect()` and notices nothing else. `[inf]`
2. **The typed query is the common case; the dynamic schema is the power path.**
   Both are `StreamHandle` over a schema; the typed path fixes the schema at
   compile time, the dynamic path fixes it at runtime. No second product, no
   hidden `-F` (`stream.md` §6.3). `[inf]`
3. **Events never contaminate the req/res path.** Today there is *accidental*
   concurrency between a caller parked on `rx.recv()` and a `Handler` receiving
   events on the pump thread (`[src session.rs:265-295]`), but on disjoint
   channels with no join. In this design, events are subscriptions on their own
   handles; a req/res call that doesn't subscribe sees no event machinery. The
   bilateral nature of control mode is opt-in, not ambient. `[src]` + `[inf]`

The net: a consumer who only wants req/res writes code as simple as today's, gets
strict typed errors instead of panics/skips, and pays nothing for the streaming
machinery until they reach for a `watch_*` or `observe_*`.

---

## 10. Predecessor-attribution ledger — what I am using, and the upsides/downsides

The prompt asked to highlight the bits and pieces and their tradeoffs. Every
load-bearing move below is attributed; "↑ adopted" / "↓ rejected" / "∩
recalibrated."

| move | source | verdict | upside | downside / risk |
|---|---|---|---|---|
| **stream is the primitive; API batched it** | `stream.md` §1 | ↑ adopted | the core insight the whole stack rests on; proven against source | inverts the mental model — req/res fans must relearn "collect, don't block" |
| **pump already streams; expose the row-stream** | `stream.md` §2.1, `[src parser.rs:134-136]` | ↑ adopted | mechanism already exists; captured but unexposed | none mechanism-side; surface design only |
| **schema couples format↔decoder → dissolves catalog/query** | `stream.md` §6.3 | ↑ adopted | kills `[src formats_output.rs:40-44]` index-panic by construction | schema must be the single source or it re-drifts |
| **session IS a registry; handle-centric; invalid-states catalog** | `stream2.glm` §1,§6 | ↑ adopted | the strongest safety story; integration moves into the registry | "registry" is an overloaded word — this doc splits it static/dynamic to disambiguate |
| **four ledgers (slot/sub/map/lifecycle) + epochs** | `stream2.glm` §3,§8 | ↑ adopted | clean cancellation, no late-row leak | epoch machinery is the most subtle runtime code; needs the §12 slice |
| **CQRS split: lossless internal model, bounded read-views** | `stream2.glm` §6.3/row11 | ↑ adopted | consumer backpressure can never corrupt the model | two queues per stream = more allocation; justified by the `%output` volume case |
| **per-subscription bounded queues (Latest/Block/Close)** | `stream2.glm` §8, `stream.md` §4.2 | ↑ adopted | kills the unbounded `[src session.rs:146]` DoS; local degradation | `%output` coalescing policy is open (§13) |
| **registry IS the substrate; five properties** | `stream2.m3` §2 | ∩ recalibrated | content-addressing + version-negotiation + sans-IO are real leverage | subscribable-*schema* deferred; CIDs demoted to internal (don't leak to consumers) |
| **schema-graph as one graph, five faces** | `stream2.m3` §1 | ↑ adopted | collapses the 5-catalogue scatter (`commands/`+`variables/`+`typed`+`options`+`formats`+`Notification`) | large upfront data-modelling effort; gated behind §12 |
| **typed-invalid-states-first (`Stable`/`Unsupported`/…)** | `stream2.m3` §2.5 | ↑ adopted | no silent corruption; forward-compat without a release cycle | sum-type ergonomics; consumers must handle the variants |
| **content-addressing (CIDs) as identity** | `stream2.m3` §2.1 | ∩ recalibrated | dedup, version-negotiation, reproducible builds, future bindings | **risk of over-engineering**; contained by keeping CIDs internal `[probe-needed]` on profile |
| **Invocation + tested control-line encoder** | consensus (`-syn.glm`, `-syn.gpt`, `-syn.glm-5-2`) | ↑ adopted | the Layer-0 seam; `[src tmux_command.rs:83-89]` is provably not it | none — this is settled ground |
| **parser off command (fresh decoder per execution)** | consensus, `[src command.rs:21-33]` | ↑ adopted | cancellation-safety; decoder lives in the slot, droppable | none; repurposed for streaming |
| **transport trait + replay transport** | `-syn.glm-5-2` §4 | ↑ adopted (orthogonal) | cross-transport parity in CI without a tmux; insurance for future transports | the pump is the control adapter; replay must feed the same registry |
| **version-as-data (retire the cfg lattice)** | `-syn.glm-5-2` §3 | ↑ adopted | one mechanism version-gates commands *and* variables (`[src notification.rs:14-99]`) | the version-branched *render* stays hand-authored (§4.2) |
| **events/live-query as differentiator** | `-syn.glm-5-2` §5 | ↑ subsumed | live query falls out of object map ⊕ event subscription | folded into §3's object model rather than a separate `watch(query)` |
| **call-site decoder composition** | `proposal2.deepseek` | ↓ rejected at the core | maximal flexibility | the pairing surface *is* the invalid state; kept only as `execute_raw` edge hatch |
| **schema-as-Rust-type (trait associated decoder)** | `-syn.glm`, `-syn.gpt` | ∩ subsumed | safe-ish; consumer names the decoder transitively | replaced by schema-graph resolving it — removes even the transitive naming |
| **`execute() -> Reply` as the foundation** | today's code `[src session.rs:354]` | ↓ rejected as foundation | simple, familiar | it *is* the batching boundary; survives only as `collect()` sugar |
| **single `Handler` callback + kind-only `Interest`** | today's code `[src command.rs:84-135]` | ↓ rejected | simple | incomposable, unfilterable by object, uncancelable |
| **unbounded pump channel** | today's code `[src session.rs:146]` | ↓ rejected | zero backpressure code | memory/DoS liability under real `%output` volume |

The convergence this synthesis represents: **`stream2.glm`'s dynamic half
(handle-centric registry, invalid-states, CQRS) + `stream2.m3`'s static half
(schema-graph substrate, versioning, sans-IO) + the consensus Layer-0
(Invocation/encoder/parser-off-command) + the forward affordances
(transport-trait/replay, version-as-data) — with the call-site-composition camp
preserved only as the raw edge hatch.**

---

## 11. Alternative designs (ADR-style)

Architecture Decision Records, one per load-bearing fork. Each states the
context, the decision this synthesis makes, and the alternatives considered with
their consequences. This is where the design is contrasted against its rivals.

### ADR-1 — Where does decoder selection happen?

**Context.** A query produces rows that must be decoded into typed values. The
wave split three ways on *who pairs the decoder with the invocation*.

**Decision.** The **registry resolves** the decoder from declared intent. There
is no `execute(spec, decoder)` API; no call-site composition. The schema
determines the decoder; the slot owns it. Invalid pairings are unrepresentable
because the pairing surface does not exist.

**Alternatives considered.**

- **A1: call-site composition (DeepSeek's camp — `proposal2.deepseek`).** The
  consumer composes `session.execute(cmd, PanesParser::new())` at the call site.
  - *Consequence (upside):* maximal flexibility — any decoder for any spec; the
    consumer *owns* the receiving end, which `stream.md` §5 notes is the most
    streaming-ready shape.
  - *Consequence (downside):* the pairing surface *is* the invalid state. You
    can pair `list-panes` with a `PanePidDecoder` and the type system shrugs.
    Bolting associated types to recover safety fights the design's grain.
  - *Resolution in this design:* the flexibility is preserved as `execute_raw`
    (the edge hatch, §6); the 90+ known commands get system-resolved decoders.
- **A2: trait associated decoder (the glm/gpt consensus — `proposal2-syn.*`).**
  The query carries its decoder as an associated type.
  - *Consequence (upside):* safe-ish; the consumer still names the decoder
    transitively via the query type.
  - *Consequence (downside):* the consumer still names the decoder transitively;
    the schema and the trait can drift.
  - *Resolution in this design:* subsumed — the schema-graph resolves the
    decoder, removing even transitive naming.

### ADR-2 — Is the session transport-shaped or registry-shaped?

**Context.** Today the session is a transport: `execute()` posts a job and blocks
on `rx.recv()` (`[src session.rs:354-384]`); events are a single `Handler`
callback (`[src command.rs:123-126]`); `Interest` is kind-only
(`[src command.rs:84-91]`).

**Decision.** **Registry-shaped.** The session owns the static schema-graph and
the dynamic runtime ledger; the consumer declares intent and holds a handle. The
pump is a built-in adapter, not the abstraction.

**Alternatives considered.**

- **B1: transport-shaped session, keep `execute() -> Reply` as foundation.**
  - *Consequence (upside):* zero migration; familiar req/res ergonomics.
  - *Consequence (downside):* the batching boundary bakes into every trait shape
    (as it has into today's `Command` trait `[src command.rs:21-33]`); the watch
    scenario (§3) is unexpressible; reaching streaming later forces a second
    rewrite. `stream.md` §8.1 is explicit: deferring streaming bakes the boundary
    into the types.
- **B2: batch-first with streaming edges (add `subscribe()` alongside
  `execute()`).**
  - *Consequence (upside):* incremental; req/res untouched.
  - *Consequence (downside):* two mental models coexist; the duplication of
    state-tracking between the batch path and the stream path is where bugs live;
    the object model (§3) has no home.

### ADR-3 — How central is content-addressing?

**Context.** `stream2.m3` made CIDs a first-class, consumer-adjacent property.
The risk is over-engineering a tmux library with IPFS-grade machinery.

**Decision.** **CIDs are the registry's internal identity**, used for dedup,
version-negotiation, and (someday) cross-language bindings. They do **not** leak
into the consumer surface — a consumer says `query::Panes`, never `cid:Qm…`.

**Alternatives considered.**

- **C1: CIDs as consumer-visible (m3's lean).**
  - *Consequence (upside):* reproducible consumer-side pinning; maximum
    interop with the CAS ecosystem.
  - *Consequence (downside):* cognitive load; a tmux caller should not need to
    know what a CID is to list panes. Leaks an implementation detail upward.
- **C2: no content-addressing; identity by name.**
  - *Consequence (upside):* simplest; matches today.
  - *Consequence (downside):* name-based identity has four failure modes m3 named
    (case, version, format collision, rename); version-negotiation and dedup lose
    their foundation.

### ADR-4 — Eager or lazy object model?

**Context.** The live object map (§5.3) can warm eagerly (list-everything at
attach) or lazily (warm on demand from queries/events that flow).

**Decision.** **Lazy, warm-on-demand.** A minimal consumer never pays for a
list-everything; `observe()` triggers a targeted query only if the object isn't
cached.

**Alternatives considered.**

- **D1: eager full model at attach.**
  - *Consequence (upside):* every `observe_*` is instantly warm; no first-read
    latency.
  - *Consequence (downside):* a consumer that watches one pane pays the wire cost
    of enumerating the whole server; couples attach latency to server size.

### ADR-5 — Is the schema-graph subscribable from day one?

**Context.** `stream2.m3` §2.3 made the *static* schema registry subscribable
(schema change-events). This is the foundation m3 proposed for LSP/docgen.

**Decision.** **Deferred.** The *runtime* ledger (object map, subscriptions) is
subscribable from day one; the *static* schema-graph becomes subscribable only
when a forward affordance (LSP, live docgen) needs it.

**Alternatives considered.**

- **E1: subscribable schema-graph from day one (m3's lean).**
  - *Consequence (upside):* unblocks the LSP/REPL affordances immediately.
  - *Consequence (downside):* machinery with no streaming load on it; violates
    the falsifiable-slice discipline. Pruning now, not rejection.

### ADR-6 — Sync or async mandate?

**Context.** The wave split: `stream.md`/`stream2.glm` wanted async-neutral;
`proposal2-syn.glm-5-2` §5 wanted `execute()` to stay sync and only the event
path to stream.

**Decision.** **Runtime-agnostic core; adapting handles; req/res retains a
blocking `collect()`.** The stream primitive means req/res and events share one
mechanism; the simple path stays blocking.

**Alternatives considered.**

- **F1: mandate tokio/async-std.**
  - *Consequence (upside):* one runtime; simplest stream ergonomics for async
    consumers.
  - *Consequence (downside):* forecloses sync/embedded/WASM consumers; a heavy
    dependency for a library that today is sync (`[src session.rs]`).
- **F2: keep `execute()` sync, events stream-only (`-syn.glm-5-2`).**
  - *Consequence (upside):* the ADR's "no async on the command path" intact.
  - *Consequence (downside):* two mechanisms (batch req/res + stream events); the
    stream primitive's unifying benefit is lost.

---

## 12. What to build first — the falsifiable slice

A forward-looking design is unfalsifiable as a sketch. The slice is what makes
it falsifiable. The prototype stays private, but it is now a **streaming slice**,
not a request/response slice (`stream.md` §8):

1. **A registry with a real query slot and a real subscription table** — one
   in-flight query + two subscriptions, coexisting.
2. **One streaming query** — `list-panes`, consumed as a row-stream (not a batch)
   while a `%output` watcher on one pane flows concurrently.
3. **`collect()` proving req/res is zero-friction** — the same query, blocking,
   returning `Vec<Pane>`, over the same core.
4. **One object handle** — `observe_pane`, warm-from-map + live deltas, ending
   cleanly on `%window-close` (`[src notification.rs:33-34]`).
5. **A decided backpressure policy** exercised under realistic `%output` volume —
   the highest-risk decision; the one most likely to falsify a naive design.
6. **Every catalog row testable cheaply** — especially row 5 (cancelled query, no
   late-row leak) and row 6 (cancelled subscription, no stale delivery).

**Decision gate:** advance only if the consumer meets the row-stream, two
subscriptions coexist with a query, `collect()` is as ergonomic as today's
`execute()`, the object handle is race-free, and the backpressure policy holds
under load. If it fails, fix the registry — do not bolt streams onto a
batch-shaped trait.

**Ordering.** Streaming is not Phase N. It is the load-bearing constraint the
type refactor must serve. Designing query/schema types first and bolting streams
on later is the failure mode: the batching boundary bakes into the trait shapes
(as it did into today's `Command` trait) and forces a second rewrite. **Settle
the registry and streaming surface first; then let the wave's type work serve
it.**

---

## 13. What I am not yet sure of

Honest `[probe-needed]` list:

- **The `%output` coalescing/backpressure policy.** This is the single highest-
  risk runtime decision. `%output` is the one genuinely high-volume, byte-heavy
  stream; a naive bounded queue may drop semantically-important bytes (escape
  sequences split across chunks). The slice must prototype `Latest`-frame vs
  chunk-coalescing under real terminal volume. This is the most likely thing to
  falsify the design.
- **CID profile weight.** DASL strict (SHA-256 only) is conservative; full
  multiformats (BLAKE3) is more flexible but adds codec choices. Leaning DASL,
  but the §12 slice should measure the cost of computing CIDs for the schema
  graph at construction. If it is non-trivial, the lazy-construction story needs
  work. `[probe-needed]`
- **tmux's unsubscribe asymmetry.** tmux has no first-class "unsubscribe" for
  `%output` — you suppress via `set-option -g no-output` / `refresh-client -f
  no-output` (`[src session.rs:149-157]`), which is global. RAII-drop-unsubscribes
  is clean on the *crate* side; the *tmux*-side adapter for per-pane suppression
  needs a prototype. tmux 3.2+'s `%pause`/`%continue` (`[src notification.rs:77-81]`)
  may help; unconfirmed.
- **Causal-epoch stamping (catalog row 12).** Linking a `%pane-changed` to the
  `split-window` that caused it is high-value but depends on tmux emitting the
  event strictly after the reply, with no interleaving. Needs verification
  against a live tmux under concurrent sessions.
- **Schema-graph cycles.** CID canonicalization requires acyclical declarations.
  tmux's surface is almost certainly acyclic, but the registry should validate
  this against the real catalogue rather than assume.
- **Whether `collect()` ergonomics survive without a dedicated req/res trait.**
  The bet is that `StreamHandle::collect()` is as ergonomic as `execute() ->
  Reply`. The slice's gate item 3 exists to falsify this precisely.

---

## 14. What explicitly not to do

- **Don't keep `execute() -> Reply` as the foundation.** It is the batching
  boundary. It survives only as `collect()` sugar atop a stream.
- **Don't expose decoder selection to the consumer.** No `execute(spec,
  decoder)`, no call-site composition. The pairing surface is the invalid state.
- **Don't let a single consumer's backpressure block the pump globally.**
  Per-subscription bounded queues; the registry's model updates are never gated
  by a consumer.
- **Don't mandate an async runtime.** The registry is runtime-agnostic; handles
  adapt to sync or async consumers.
- **Don't pursue concurrent queries.** The protocol forbids it (no request-id,
  serial server — `[src session.rs:8-9]`). The win is concurrent *streams* (rows
  + events + watches), not concurrent *queries*.
- **Don't build the eager-full object model first.** The map is lazy/warm-on-
  demand; a minimal consumer must not pay for a list-everything.
- **Don't let consumer delivery and model-maintenance share a queue.** That is
  the corruption path (catalog row 11).
- **Don't make CIDs a consumer-visible concept.** Content-addressing earns its
  cost internally; exposing it upward leaks an implementation detail (ADR-3).

---

## 15. References

**Transport mechanics verified this session (`[src]`):**

- Single in-flight slot, blocking `execute`, FIFO queue, positional rendezvous:
  `control_mode/session.rs:146,197,201,282-289,354-384`; module doc
  `session.rs:1-9`.
- Sans-IO line dispatch (body → `BodySink`, events → `Handler`); the `inflight`
  slot: `control_mode/parser.rs:30,40-48,69-138`.
- `%begin/%end/%error` framing and body-line push; `take_reply` stashing:
  `control_mode/parser.rs:56-64,117-138`.
- Two-stream seam ("no `on_block`"), kind-only `Interest`, single-callback
  `Handler`, no object affinity: `control_mode/command.rs:1-8,81-135`.
- `Command` trait fusing render+`push_body_line`+`finish`; `RawCommand` proving
  the factored pattern already exists in-tree:
  `control_mode/command.rs:21-33,50-79`.
- Unbounded pump channel + all-or-nothing `no-output` opt-out:
  `control_mode/session.rs:146-157`.
- The four row codecs chosen ad hoc per command (`#{q:}`+shlex, tab-separated,
  single-buffer, default-output): `control_mode/typed.rs:9-24`.
- The 21-variant `Notification` enum carrying object ids (`@window`/`%pane`/
  `$session`), the sixth partial-registry: `control_mode/notification.rs:13-99`.
- `TmuxCommand::Display` (not a safe control-line encoder — joins with a bare
  space, never escapes): `commands/tmux_command.rs:83-89`.

**Wave artifacts this synthesis builds on (not re-litigated):**

- [`stream.md`](stream.md) — the batching-boundary finding; the row/event/object
  stream model; the schema as catalog-vs-query unifier.
- [`stream2.glm.md`](stream2.glm.md) — the session is a registry; the four
  ledgers; the invalid-states catalog; the CQRS backpressure split.
- [`stream2.m3.md`](stream2.m3.md) — the registry is the substrate; the five
  properties; the schema-graph as one graph with five faces.
- [`proposal2-syn.glm.md`](proposal2-syn.glm.md),
  [`…-syn.gpt-5-6-terra.md`](proposal2-syn.gpt-5-6-terra.md),
  [`…-syn.glm-5-2.md`](proposal2-syn.glm-5-2.md) — the consensus foundation
  (Invocation + tested encoder, parser-off-command, schema-driven replies,
  catalog/query dissolved by streaming, transport trait + replay, version-as-data).
- [`proposal2.deepseek-v4-pro.md`](proposal2.deepseek-v4-pro.md) — the
  call-site-composition camp, preserved here as the `execute_raw` edge hatch.
- [`.design/parser-libraries/discussion.md`](../parser-libraries/discussion.md)
  — the prior stable ADR on framing vs grammar.

**External references (architectural sensibility):**

- Sans-IO Rust: the [sans-IO](https://sans-io.readthedocs.io/) pattern; the
  `Parser` here is already sans-IO on the protocol side.
- CQRS / event-sourcing: the write-model/read-model split that resolves the
  backpressure dilemma (§5.3, catalog row 11).
- Content addressing: [IPFS CID](https://docs.ipfs.tech/concepts/content-addressing/);
  the [DASL CID profile](https://github.com/GoogleCloudPlatform/knowledge-catalog/blob/main/okf/SPEC.md).
- Schema-driven code generation: [buf](https://buf.build/),
  [JSON Schema 2020-12](https://json-schema.org/draft/2020-12/json-schema-core).
