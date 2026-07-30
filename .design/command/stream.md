---
type: Design shift
title: Streams, not batches — the transport contract is the real subject
description: The command-architecture wave refactored types above a batching boundary it never questioned. The pump already streams (body lines into the decoder, events into a Handler); the API batched it (execute() blocks, returns Vec<Reply> at %end, events exiled to a single callback). This doc establishes streaming as a first-class, load-bearing requirement on the core architecture: the consumer must meet the row-stream and the event-stream. It covers what is protocol-forced vs design-choice, the watch/subscription scenario that has no request/reply shape at all, async/backpressure/cancellation, how each design camp lands under the requirement, and why streaming dissolves the catalog-vs-query distinction into a single schema-driven stream.
resource: .design/command/stream.md
tags: [architecture, streaming, transport, events, subscriptions, async, control-mode, schema]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/session.rs, control_mode/parser.rs, control_mode/command.rs"
    author: ai:glm
  - id: prior-wave
    title: "The command-architecture proposals in this directory (referenced lightly, not re-litigated)"
    author: ai:glm + ai:deepseek-v4-pro + ai:gpt-5-6-terra + ai:m3
---

# Streams, not batches — the transport contract is the real subject

This is a **shift**, not an increment to the command architecture. The prior
wave refactored types (construction / parser / schema) *above* a batching
boundary it never examined. That boundary is the actual leverage point, and it
is the thing that must be designed now — not deferred — because every type-level
decision is downstream of it.

The single load-bearing observation:

> **The pump already streams. The API batched it.**

Every line tmux emits is dispatched one at a time by the pump — body lines flow
row-by-row into a decoder, events flow line-by-line into a handler. But the
consumer of a query sees none of it: `execute()` parks the calling thread on a
channel until `%end`, then hands over a fully-materialized `Vec<Reply>`. Events
are exiled to a single `&mut self` callback set once at session creation. The
streaming is real; it's just not offered.

**Provenance:** claims about the transport are verified against source this
session (`[src]`). Design direction is `[inf]`.

---

## 1. The transport contract, as built `[src]`

Three facts define the ceiling. All verified in `control_mode/session.rs` and
`control_mode/parser.rs`.

1. **Exactly one in-flight slot.** `Parser` holds
   `inflight: Option<Box<dyn BodySink>>` (`parser.rs:30`). `inflight_free()`
   (`:46`) gates whether a new job may start. There is never a second slot.
2. **`execute()` blocks the caller thread.** It posts a `Msg::Job`, then
   `rx.recv()` — parked until the whole `%begin…%end` block completes
   (`session.rs:354-384`). The caller observes nothing until `%end`.
3. **Rendezvous is positional, not token-based.** A single `current_tx` slot
   (`session.rs:197`); the reply to "whatever is in flight" goes to "whoever is
   waiting." Jobs arriving mid-block queue in `pending: VecDeque` (`:201`) and
   start strictly in FIFO order as each block finishes (`:282-289`). The module
   doc states it bluntly (`session.rs:8-9`): *"command/reply correlation is
   trivial (FIFO + tmux's own block serialization)."*

### 1.1 What is protocol-forced vs design-choice

This distinction matters because it bounds what the architecture can ever do.

| property | status | implication |
|---|---|---|
| one query in flight at a time | **protocol-forced** | tmux control mode has no request-id / correlation token. Replies come in send order; the server processes serially. True concurrency is impossible without re-inventing correlation against a server that offers no handle. Pipelining gains nothing on the tmux side. |
| consumer meets rows as they arrive | **design choice (currently batched)** | the pump pushes lines into the decoder incrementally; nothing forces the API to withhold them until `%end`. Fixable. |
| events as a composable stream | **design choice (currently one callback)** | `Handler::on_*` is a single `&mut dyn Handler` (`command.rs:123-126`). Fixable. |
| object-scoped subscriptions | **design choice (currently kind-filter only)** | `Interest` is a `NotificationSet` bitmask of *kinds* (`command.rs:84-91`), not a filter by pane/window/session id. Fixable. |
| backpressure | **design choice (currently unbounded)** | the pump's `mpsc::channel()` is unbounded (`session.rs:146`); under event load it grows without bound. Must be decided. |

The protocol forces serialization of *queries*. It does not force — and cannot
justify — batching *replies*, exiling *events*, or refusing *subscriptions*.
Those are the API's choices, and they are the subject of this design.

### 1.2 What the prior wave inherited

Every proposal — including my own synthesis — is built *on top of* this
contract. They refactor command/reply **types** (parser off the command, the
`Invocation` encoder, the catalog/query split, schema-driven replies) but
inherit the **transport** wholesale: `session.execute(query) -> Reply`, blocking,
one-in-flight, batched return, events on a side channel. None propose a stream
API. None address that `execute` blocks. None propose row-streaming to the
consumer, pipelining, subscriptions, object identity, or backpressure.

So the designs don't *break* streaming — they stop at the ceiling the current
code already has. They refactor above the batching boundary; the boundary itself
was never the subject.

---

## 2. The shift: the consumer must meet the stream

There are two streams that must reach the consumer, and a third that emerges
once object identity is taken seriously.

### 2.1 The reply row-stream

For a query, the consumer should consume rows as the `%begin…%end` body streams,
not wait for `%end`. A large `list-panes` or `capture-pane` should not park the
caller while an entire reply materializes in memory before the first row is
usable. The decoder (fresh per execution — already the convergent move of the
wave) is the *producer*; the consumer should own the *receiving end* as a
stream, not wait for an internally-driven batch.

Today the decoder is driven by the pump (`parser.rs:134-136`, `cmd.push_line`)
and its result stashed for later retrieval (`take_reply`, `parser.rs:56-64`).
The streaming primitive exists; it is captured but never exposed.

### 2.2 The event stream

Notifications and output are a **perpetual push stream** for the life of the
session — `%pane-changed`, `%output`, `%layout-change`, `%client-session-changed`,
… The consumer should subscribe/unsubscribe, receive typed events, and filter
them. This is an observable/broadcast/channel shape — *not* a single `&mut self`
trait object set once at `new()`.

Today events *do* flow while `execute()` blocks, because the pump runs on its
own thread and dispatches to the `Handler` there while the caller is parked on
`rx.recv()`. So there is *accidental* concurrency between "caller waiting for
reply" and "handler receiving events" — but on different threads, into a shared
mutable object, with no relationship between them. You cannot, for example,
correlate "the `%pane-changed` that resulted from *my* `split-window`" with your
query. They are on disjoint channels with no join.

### 2.3 The object stream (emerges from identity)

Events refer to panes, windows, and sessions by **stable id** (`%window-id @3`,
`%pane-id %5`, …). A reactive consumer does not want a flat firehose of
`PaneModeChanged` events; it wants to track *pane %5 across its lifetime* —
added, output produced, mode changed, closed. That is a per-object sub-stream,
and it is the abstraction above the event stream that interface-control
actually needs (see §3).

---

## 3. The watch scenario — the driver that has no request/reply shape

The clearest argument that this is a streaming system, not a request/response
system with streaming edges:

> **"Watch pane %5" has no reply.**

It is a *subscription*: give me `%output` for this pane, indefinitely, until I
stop watching. There is no command whose `%end` completes it. There is no
`Vec<Reply>` to return. The shape is a long-lived stream of `PaneOutput` events
scoped to one object id, plus the pane's lifecycle events (so the consumer knows
when the pane dies and the stream should end).

Concretely, the things an interface-control consumer wants to *watch*:

| watch | event source | shape |
|---|---|---|
| pane output (terminal bytes) | `%output` / `%extended-output` for a pane id | indefinite byte stream, scoped by id |
| pane lifecycle | `%window-add` / `%window-close` / `%window-pane-changed` / `%pane-mode-changed` | events for one id, until close |
| layout of a window | `%layout-change` for a window id | indefinite, scoped by id |
| session roster | `%sessions-changed` / `%session-renamed` | indefinite, session-scoped |
| client attachment | `%client-session-changed` / `%client-detached` | indefinite, client-scoped |

**None of these is a query.** None returns. All are subscriptions over the event
stream, filtered by object id. Today's `Interest` is a *kind* bitmask
(`NotificationSet`); it cannot express "only `%output` for `%5`." A watch needs
**object-scoped subscription affinity**, which the current model has no concept
of.

This is the scenario that must be accounted for, and it is the one the entire
prior wave is silent on. It is not addressable by any refinement of
`execute(query) -> Reply`. It requires subscriptions as a first-class concept.

---

## 4. Async, backpressure, cancellation — the parts that force the surface

These three are not features; they are the constraints that determine the trait
shapes.

### 4.1 Async

`%output` is a continuous terminal byte stream. A reactive consumer is
overwhelmingly async in the Rust ecosystem. The moment the consumer must meet a
row-stream *and* an event-stream *without parking a thread*, the sync blocking
`execute() -> Reply` is the ceiling — you cannot have two non-blocking streams
on that surface. The trait shapes should be **async-neutral**: the decoder/event
interfaces should be expressible as `Stream`/channels so a sync consumer can park
while an async pump feeds it, and an async consumer can await incrementally. The
transport need not mandate a runtime (tokio vs async-std vs a hand-rolled pump),
but the surface must not assume the consumer is a blocking thread.

The prior wave's "no async signal, don't async the transport" answered the wrong
question — it described the *current* code, not the *target* consumer. For an
interface-control library, async-capable is the destination.

### 4.2 Backpressure

The pump reads tmux stdout; it cannot slow tmux down. Today the channel is
unbounded (`session.rs:146`), so under output load memory grows without limit,
mitigated only by the global `no-output` opt-out (`command.rs:85-88`,
`session.rs:149-157`). That opt-out is all-or-nothing — you either get no output
anywhere, or unbounded output everywhere. A real streaming design must decide:

- **bounded channels** with a policy when full (block the pump — but blocking the
  pump stalls *all* consumers, including queries; drop — lossy; window —
  complex), or
- **per-subscription** flow control (a slow watcher of pane %5 must not stall a
  fast query; the slow watcher gets its own bounded queue and a drop/window
  policy local to it).

This is a genuine open design question, not a detail. The unbounded channel is a
correctness/DoS liability under the output volumes a real terminal produces.

### 4.3 Cancellation

- A **watch subscription** must be cancellable by dropping its handle (RAII
  unsubscribe).
- A **query stream** must be cancellable mid-flight. tmux will still emit the
  full `%begin…%end` block; the pump must drain and discard the remainder without
  blocking the slot longer than necessary, and without a late row leaking to a
  consumer who has moved on.

Cancellation-safety is an argument *for* the parser-off-command move (a fresh
decoder per execution is trivially droppable) and *against* any fused
parser-on-command state. This connects §4.3 directly to the wave's convergent
move: the architecture that survives streaming is the one where decoder lifetime
≠ command lifetime.

---

## 5. How the prior camps land under this requirement

The streaming requirement **inverts** the wave's ergonomic debate. What was a
cost above the batching boundary is leverage below it.

| camp | streaming-readiness | why |
|---|---|---|
| **factored, call-site composition** | **gains most** | the consumer *owns* the decoder; nothing assumes the pump drives it internally. The "verbose call-site" property every other camp penalized is exactly what lets the consumer receive a stream instead of a batch. |
| **parser/decoder off the command** (fresh decoder per execution) | **gains, needs reframing** | the fresh decoder is a streaming primitive (`push_line`/`finish`). It must be *exposed* as the consumer's stream, not driven internally and stashed. The mechanism is ready; the framing wasn't. |
| **reply-side schema** | **neutral on transport; essential to streaming** | the schema is what couples format+decoder so they cannot disagree — see §6. Streaming needs this; the camp that owns the schema owns a streaming prerequisite. |
| **integrated `Command` trait (render+push_body_line+finish fused)** | **suffers most** | reply materialized at `finish()`, maximally request/response-shaped. Streaming breaks the trait anyway. |

**The irony worth naming:** the camp whose main weakness was "ergonomics" is the
one whose architecture is most streaming-ready, because what looked like
verbosity in a request/response world is consumer-control — the precondition for
streaming. The wave spent its ergonomics debate on the wrong axis.

---

## 6. The crack streaming opens in the catalog-vs-query distinction

This is the conceptual heart of how streaming reshapes the type-level debate.

### 6.1 Why a user would ever `.format()` themselves

Four real reasons, none redundant with typed queries:

- **The long tail** — tmux has ~200 format variables; no fixed schema models them
  all. `.format("#{pane_pid}")` reaches a field the crate doesn't.
- **Selection/perf** — full-fat `Pane` is 35 fields; wanting 3 over control mode
  means paying wire bytes for 32 you discard.
- **Computed columns** — tmux's format language is rich (`#{=session_name}`,
  conditionals, arithmetic); power users want it.
- **Forward-compat** — a new tmux adds `#{pane_new_thing}` before the crate's
  schema knows it; `.format()` is the user's escape hatch without a release
  waiting on the crate.

So `.format()` is the **power-user / forward-compat / long-tail hatch**, serving
a different consumer than the typed query.

### 6.2 The batch-world defense (correct, but bounded)

The prior wave's strongest type-safety argument: a typed reply is a contract
over a fixed output format, so a typed query must *own* its `-F` and not expose
`.format()`. Otherwise a caller sets a custom format the fixed decoder then
misreads — silent data corruption (the decoder reads `fields[1]` as
`window_index` but the caller asked for `session_name`). The defense: hide
`.format()` on typed queries; keep it only on a raw catalog that returns
untyped rows. Correct **for batch**.

### 6.3 Streaming dissolves the distinction

In a batch world, "typed reply" means a schema frozen at compile time →
`Vec<Pane>`, and defending it means hiding `.format()`. But in a streaming
world, the natural shape is:

> **The schema couples the format string and the row decoder at runtime — they
> are emitted from one declaration, so they cannot disagree.**

The invalid state (format says X, decoder reads Y) is unrepresentable not by
*hiding* `.format()` but by *coupling* it to the decoder. And the typed
`Vec<Pane>` becomes just `stream.collect()` over a fixed schema.

So what looked like **two products** (raw catalog with `.format()` vs typed query
without) was an artifact of batch thinking. Under streaming they are **one
mechanism** — *schema → format + decoder + stream* — parameterized by field
selection:

```rust
// fixed schema (the common case): convenience, maximal static typing
let panes: Vec<Pane> = query::Panes::new().all().execute_collect(&session)?;

// dynamic schema (the power user): same mechanism, runtime field selection
let schema = PaneSchema::fields(&[Field::PaneId, Field::SessionName]);
let rows: Stream<Row> = session.stream(schema)?;
let name = rows.next().await?.get(Field::SessionName)?;  // checked accessor
```

The power user's `.format("#{pane_pid}")` and the typed `query::Panes` become
the **same path**: build a schema (fixed or dynamic), receive a stream of rows
with checked accessors. The escape hatch and the typed path unify. There is no
second product.

### 6.4 The invalid states worth chasing *shift*

The `-F`/decoder mismatch was the batch-world target. In a streaming /
interface-control system, the unrepresentable states that actually bite are
**runtime and lifecycle**, and the type system can pursue them too:

| invalid state | batch world | streaming world |
|---|---|---|
| format/decoder disagree | the target; solved by coupling (schema) | dissolved by the schema mechanism |
| subscribe to a pane id that no longer exists | n/a (no subscriptions) | real; needs liveness in the subscription type |
| a stream ending mid-row (partial `%end`, tmux crash) | n/a (batch gets all or error) | real; needs a typed `StreamError::Incomplete` |
| a format variable the running tmux doesn't support | compile-time cfg gate | runtime; needs a `CodecError::Unsupported` and version-aware schemas |
| backpressure (consumer slower than the pump) | n/a (unbounded) | real; needs bounded queues + a documented policy |
| correlate an event with the query that caused it | n/a (disjoint channels) | real; needs causal/trace linkage |

Following the "make invalid states unrepresentable" gospel faithfully **in a
streaming world** targets a richer, different set than the batch framing. The
schema-coupling move is what lets you pursue both: it solves the batch mismatch
*and* is the substrate the runtime invalid states are expressed against.

---

## 7. Target direction `[inf]`

Not a spec — a direction with concrete enough shape to falsify. Names and bounds
deliberately uncommitted.

### 7.1 Two consumer-facing streams

```rust
// A query produces a row-stream the consumer owns (not a batch).
// The decoder is the producer; the consumer pulls/awaits rows.
trait Query {
    type Row;
    type Decoder: RowDecoder<Row = Self::Row>;
    fn invocation(&self) -> Invocation;
    fn decoder(&self) -> Self::Decoder;   // fresh per execution
}
// execute returns a stream handle, not a Reply. One in flight (protocol-forced),
// but the consumer meets rows as they arrive.
fn execute<Q: Query>(&self, q: Q) -> StreamHandle<Q::Row>;

// Events are a subscription stream, not a callback. Object-scoped.
trait Subscription {
    type Event;
    fn filter(&self) -> EventFilter;   // by kind AND by object id
}
fn subscribe<S: Subscription>(&self, s: S) -> SubHandle<S::Event>;
// dropping the handle unsubscribes (RAII cancellation).
```

### 7.2 Object identity above the event stream

Events name panes/windows/sessions by stable id. Above the raw event stream
sits an object layer:

```rust
// track pane %5 across its lifetime — a per-object sub-stream
let pane: PaneHandle = session.observe_pane("%5")?;
while let Some(ev) = pane.events().await {
    match ev { PaneEvent::Output(bytes) => …, PaneEvent::Closed => break, … }
}
```

`PaneHandle` is the home for object identity: a stable id, a lifecycle stream, a
way to know when the object is gone. This is the layer the watch scenario (§3)
needs; it is absent today and in every prior proposal.

### 7.3 Schema as the unifying substrate

One schema declaration emits the format string, the row decoder, *and* (for
fixed schemas) the typed convenience struct. This is what couples
format↔decoder (§6.3), unifies the typed and dynamic paths, and is the substrate
against which runtime invalid states (`Unsupported`, `Incomplete`) are expressed.
It is also where version-awareness lives: a field's availability is a property
of the schema, so cfg-gating migrates from command flags to the schema layer —
unifying the `commands/` and `variables/` versioning under one mechanism.

### 7.4 Backpressure as a first-class policy decision

Per-subscription bounded queues with a documented full-policy (block / drop /
window). The pump never blocks on a single slow consumer globally; a slow pane
watcher degrades locally. The all-or-nothing `no-output` opt-out is replaced by
per-subscription flow control. This is the part most likely to need a real
prototype to settle (see §8).

---

## 8. What this changes about the path forward

The prior wave's prototype gate was: *"can one invocation serve both transports,
with a tested encoder and a strict codec."* Under streaming, the gate must also
include:

- **can the consumer meet the row-stream?** — i.e., can `execute` hand back a
  stream the caller consumes incrementally, while the pump pushes rows into the
  decoder, without the caller parking until `%end`?
- **can two subscriptions coexist with a query?** — i.e., does a pane-output
  watcher keep flowing while a `list-panes` query streams its rows?
- **what is the backpressure policy under realistic output volume?** — the
  part most likely to falsify a naive design.

The prototype remains private and falsifiable (the prior discipline holds), but
its scope expands: it is no longer just a request/response slice, it is a
*streaming* slice — one query stream + one event subscription, concurrent, with
a decided backpressure policy. If that fails, the architecture changes again.

### 8.1 Ordering implication

Streaming is not Phase N. It is a load-bearing constraint on the core
architecture that the type refactor must **serve**, not precede. Designing the
query/schema types first and bolting streams on later is the failure mode: the
batching boundary would be baked into the trait shapes (as it is in today's
`Command` trait) and would have to be broken to reach streaming. The order is:
**settle the streaming surface, then let the type refactor serve it.**

---

## 9. What explicitly not to do

- **Don't preserve `execute() -> Reply` as the primary surface.** It is the
  batching boundary. Keep it as a convenience (`execute_collect`) atop a stream,
  not the foundation. `[inf]`
- **Don't keep the single `Handler` callback as the event surface.** It is
  incomposable, unfilterable by object, and uncancelable. `[src]` + `[inf]`
- **Don't treat the unbounded pump channel as adequate.** Under real `%output`
  volume it is a memory/DoS liability. `[src]`
- **Don't assume the consumer is a blocking thread.** Sync and async consumers
  must both be expressible; the trait shapes must be async-neutral. `[inf]`
- **Don't pursue pipelining/concurrent queries as a goal.** The protocol forbids
  it (no request-id); client-side serialization is forced. The win is not more
  concurrent *queries*, it is concurrent *streams* (rows + events + watches).
  `[src]`
- **Don't defer streaming to "after the type refactor."** That ordering bakes the
  batching boundary into the types and guarantees a second rewrite. `[inf]`

---

## 10. References

Transport mechanics verified this session (`[src]`):

- One in-flight slot, FIFO queue, blocking `execute`, positional rendezvous:
  `control_mode/session.rs:146,197,201,282-289,354-384`; module doc
  `session.rs:1-9`.
- Sans-IO line dispatch (body lines → `BodySink`, events → `Handler`):
  `control_mode/parser.rs:69-138`; the `inflight` slot at `parser.rs:30,40-48`.
- The two-stream seam (solicited returned, unsolicited pushed; "no `on_block`"):
  `control_mode/command.rs:1-8`.
- Single-callback `Handler`, kind-only `Interest`, no object affinity:
  `control_mode/command.rs:81-135`.
- Unbounded pump channel + all-or-nothing `no-output` opt-out:
  `control_mode/session.rs:146-157`.

Sibling artifacts in this directory are referenced conceptually, not re-litigated.
