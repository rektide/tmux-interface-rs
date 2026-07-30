---
type: Design proposal
title: Streams with a registry — integrated pump, system-resolved decoders, subscriptions as a first-class concept
description: Forward-looking streaming architecture built around a single-threaded registry that routes every line, resolves decoders from intent (never exposed to the caller), manages query/slot and subscription lifecycles, and makes the invalid states of the streaming world unrepresentable. Synthesizes the Invocation encoder, parser-off-command, and schema source-of-truth from the prior wave into one integrated pump surface.
resource: .design/command/stream2.glm.md
tags: [architecture, streaming, registry, transport, subscriptions, decoding, control-mode, object-identity, backpressure, cancellation]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/session.rs, control_mode/parser.rs, control_mode/command.rs, control_mode/typed.rs"
    author: ai:glm
  - id: prior-wave
    title: "Prior proposals in this directory (proposal.glm.md, proposal2.*.md, proposal2-syn.glm.md, stream.md)"
    author: ai:glm + ai:deepseek-v4-pro + ai:gpt-5-6-terra + ai:m3
---

# Streams with a registry

A second-round streaming design, written after `stream.md` identified that the
pump already streams — the API just batched it — and after discussion settled
on three commitments the prior surface did not satisfy:

1. **the pump is built-in** — consumers do not pick reply decoders;
2. **an in-flight registry** routes every line, resolves decoders from intent,
   and manages the subscription ledger — the routing table the streaming world
   requires anyway;
3. **invalid states unrepresentable** — at the registry layer, where the
   streaming/lifecycle invariants live, not at the compile-time-`-F` layer that
   schema-coupling already dissolves.

This doc is a **direction**, not a spec. Names and bounds are illustrative;
the responsibilities and invariants are the commitment.

**Provenance:** `[src]` claims verified against source this session. `[inf]`
claims are design projection.

---

## 1. What's fixed, what the registry is for

### 1.1 Protocol-forced constraints `[src]`

| constraint | implication |
|---|---|
| tmux has no request-id in the control protocol | replies cannot be correlated by token; correlation is positional |
| tmux processes commands serially | one query in flight at a time; pipelining gains nothing on the server side |
| replies arrive in send order | FIFO rendezvous is the *only* available mechanism |

These are immutable. They force exactly one in-flight query slot and FIFO
response ordering. What they do **not** force — and what the current API chose
— is batching reply rows until `%end`, exiling events to a single side-channel
callback, and refusing object-scoped subscriptions. Those are the design choices
this direction changes.

### 1.2 What the registry does

The registry is **single-threaded, owned by the pump**, and communicates with
consumers via channels — the proven pattern from `[src session.rs:146-319]`.
Consumers never touch it directly. It has four responsibilities:

1. **Route every line** — body line → in-flight query's decoder; event line →
   matching subscriptions; startup drain line → discard. One dispatch decision
   per line, no ambiguity.
2. **Resolve decoders** — given a query's declared intent (type or schema),
   construct the correct decoder internally. Consumers never see decoder types.
3. **Manage the in-flight slot** — exactly one active query at a time (protocol
   forced), with a pending queue (caller convenience), FIFO service.
4. **Manage the subscription ledger** — add/remove subscriptions by filter;
   route events to all matching subscriptions.

These are not extra machinery. The pump *already* dispatches lines (the
`parser.pump_line` switch, `[src parser.rs:69-115]`), already manages an
in-flight slot (`[src parser.rs:30: inflight: Option<Box<dyn BodySink>>]`),
and already queues jobs (`[src session.rs:201: pending: VecDeque<Msg>]`).
The registry is a **consolidation of three existing, manually-coordinated
concerns into one structure**, with subscriptions added as the fourth.

---

## 2. The registry structure `[inf]`

Single-threaded; owned by the pump. No locks, no atomics. Consumer safety comes
from channels — each consumer holds a receiver; the pump holds the matching
sender. This is the pattern the current code already uses.

```rust
struct Registry {
    /// The currently-streaming query and its decoder (at most one).
    inflight: Option<InflightQuery>,

    /// Queries that arrived while a query was in flight. Served FIFO.
    pending: VecDeque<PendingQuery>,

    /// Active subscriptions: filter + channel sender. Dropping the receiver
    /// signals the pump to remove the entry (done via a separate tombstone
    /// message or by checking closed senders periodically).
    subscriptions: Vec<ActiveSubscription>,

    /// Handle to tmux stdin for writing rendered invocations.
    stdin: Box<dyn Write + Send>,
}
```

### 2.1 Inflight query shape

```rust
struct InflightQuery {
    /// Channel to the consumer. Each completed row is sent here.
    row_tx: Sender<StreamItem<Row>>,
    /// The decoder driving this query. Accumulates parse state.
    decoder: Box<dyn RowDecoder>,
}

struct PendingQuery {
    /// The rendered invocation, ready to write when the slot opens.
    invocation: Invocation,
    /// Same decoder factory + channel; constructed now, driven later.
    inner: InflightQuery,
}
```

### 2.2 Subscription shape

```rust
struct ActiveSubscription {
    /// Decides whether this event line matches this subscription.
    filter: SubscriptionFilter,
    /// Channel to the consumer. Dropping the receiver eventually removes this entry.
    event_tx: Sender<StreamItem<Event>>,
}

struct SubscriptionFilter {
    /// Kind bitmask (like today's NotificationSet), but also object-id filtering.
    kinds: EventKindSet,
    /// If set, only match events referencing this pane/window/session id.
    object_id: Option<ObjectId>,
}
```

This is the first new structure relative to today: the current `Interest` is a
kind-bitmask only (`[src command.rs:84-91]`); there is no per-object filter. The
watch scenario (pane output, layout changes, lifecycle tracking) requires
object-scoped filters. The `object_id` field on `SubscriptionFilter` provides
this while staying simple (a single optional id; no regex, no wildcard — the
common cases are "all `%pane-changed`" or "events for `%5`").

### 2.3 Invariants the type system can enforce

These are the invalid states the registry makes **unrepresentable**:

| invariant | how enforced |
|---|---|
| at most one in-flight query | `inflight: Option<...>` — the type permits 0 or 1, never 2 |
| no decoder visible to a consumer | decoder is `Box<dyn RowDecoder>` inside `InflightQuery`, never returned to the caller; the caller sees `StreamItem<Row>` on a channel |
| no decoder paired with the wrong query type | decoder is constructed by the query's own `create_decoder()` method, called by the registry, matched by construction |
| a dropped handle cancels its stream | `StreamHandle::drop` sends a cancellation message to the pump; the pump retires the decoder/subscription |
| a completed query's slot is free before the next starts | `finish()` → `inflight = None` → pop from `pending` → set new `inflight` — strictly sequential, no "finished but leaked" state |

---

## 3. Queries — from intent to stream handle `[inf]`

### 3.1 The consumer's surface

```rust
impl Session {
    /// Send a query and return a stream of rows. If a query is already in
    /// flight the new query is queued (FIFO) and the handle yields rows when
    /// it reaches the head. The protocol forces at most one query active at a
    /// time; this surface hides the queueing from the caller.
    pub fn execute<Q: Query>(&self, q: Q) -> Result<QueryHandle<Q::Row>, Error>;
}
```

Three things happen atomically (relative to the pump):
1. The query's `Invocation` is registered with the registry.
2. The query's decoder factory is called (internally; the caller never sees it).
3. A `QueryHandle` wrapping the receiver channel is returned to the consumer.

The consumer pulls:

```rust
let mut panes: QueryHandle<Pane> = session.execute(query::Panes::new().all())?;
while let Some(item) = panes.next().await {
    match item {
        StreamItem::Row(pane) => { /* one pane, as soon as it's decoded */ },
        StreamItem::Complete => break,
        StreamItem::Error(e) => { /* %error block, tmux exit mid-query, etc. */ },
    }
}
```

Wait — can a query error mid-stream? Yes: tmux can emit `%error` instead of
`%end` (`[src parser.rs:127-133]`), the session can exit (`%exit`), or the pipe
can EOF. The pump maps these to `StreamItem::Error` and the handle terminates.

### 3.2 The `Query` trait

```rust
trait Query {
    /// The row type this query produces. For a fixed schema this is a struct
    /// (e.g. `Pane`); for a dynamic schema it's a generic `Row` with checked
    /// field accessors.
    type Row;

    /// The invocation sent to tmux (encoder applied internally by the pump).
    fn invocation(&self) -> Invocation;

    /// Construct a fresh decoder. Called by the registry; exposed here only so
    /// the query type can carry its own decoder knowledge. Consumers never call
    /// this.
    fn create_decoder(&self) -> Box<dyn RowDecoder>;
}
```

The consumer's `QueryHandle<Pane>` is generic over `Q::Row`. The decoder type
never appears in the consumer's type signature. This is the separation of
concerns the prior wave's "factored internally, integrated externally" phrase
captured — and it is the structural guarantee that the consumer cannot pair the
wrong decoder with the wrong invocation, because the consumer never sees a
decoder type.

### 3.3 The `RowDecoder` trait

```rust
trait RowDecoder: Send {
    /// Feed one body line (between %begin and %end/%error). Returns `Some(row)`
    /// when a complete row is assembled; `None` when the line doesn't complete
    /// a row (most single-line rows return immediately; multi-line accumulators
    /// like raw output may need several lines).
    fn push_line(&mut self, line: &str) -> Result<Option<Row>, DecodeError>;

    /// Called at `%end`. The decoder may check invariants (expected row count,
    /// trailing metadata), then return Ok. Does NOT return accumulated rows —
    /// those were already sent via `push_line`.
    fn finish(self) -> Result<(), DecodeError>;
}
```

Why `push_line` returns `Option<Row>` rather than accumulating internally and
returning a `Vec` at `finish`? Because the streaming guarantee is that **rows
reach the consumer as they are decoded, not at `%end`.** A 1000-pane
`list-panes` should yield individual pane structs to the consumer as the pump
reads lines, not park the consumer until all 1000 are in memory. The decoder
accumulates only enough state to assemble one row; once a row is complete it is
sent and the accumulator resets.

This is a stricter contract than today's `Command::push_body_line → finish`
(`[src command.rs:28-32]`), which accumulates everything into a `Vec` and only
exposes it at `finish()`. The streaming decoder pushes rows eagerly; `finish` is
a validation step only.

Comparison to today's `BodySink` (`[src command.rs:41-48]`): the `BodySink` is
type-erased (`take_reply() -> Option<Result<Box<dyn Any+Send>>>`), stashes the
reply until the pump explicitly calls `take_reply`, and requires the session to
downcast (`[src session.rs:380-383]`). The streaming decoder replaces the
stash-then-downcast model with eager row emission through a typed channel — no
stash, no downcast, no `Any` boxing for rows.

### 3.4 Lifecycle inside the pump

```
caller          pump/registry           tmux
  |                 |                     |
  |--execute(q)---->|                     |
  |                 |--(queue if busy)    |
  |                 |--write invocation-->|
  |                 |                     |--%begin-->
  |                 |  push_line(line)    |
  |<--StreamItem(r)-|    => Some(row)     |
  |                 |  push_line(line)    |
  |<--StreamItem(r)-|    => Some(row)     |
  |                 |                     |--%end-->
  |                 |  finish()           |
  |<--Complete------|                     |
  |                 |--(pop next pending) |
```

Key property: **rows arrive at the consumer as the pump produces them**, not at
`%end`. The channel is the rendezvous; the pump never blocks waiting to send a
row (channels are unbounded for reply rows — see §6.3 for the backpressure
rationale, which is that the reply body is bounded by the query).

### 3.5 Cancellation

`QueryHandle::drop` sends a cancellation message to the pump. The pump's
response:

- **If the query is in `pending`**: remove it from the queue. The decoder was
  never driven; no drain needed.
- **If the query is `inflight`**: mark the decoder as cancelled. The pump
  continues to push body lines into it (tmux doesn't know we cancelled), but
  the decoder discards them. At `%end` the slot is freed normally; the decoder's
  `finish` is a no-op for a cancelled decoder. Any rows that reached the channel
  before cancellation are lost (the channel sender is dropped, so they'll error
  on send — no leak).

RAII: dropping the handle is the cancellation mechanism. No explicit
`cancel()` call is exposed.

---

## 4. Subscriptions — the watch world `[inf]`

### 4.1 The consumer's surface

```rust
impl Session {
    /// Subscribe to events matching the filter. Returns a stream that yields
    /// indefinitely until dropped. No request/reply; purely push.
    pub fn subscribe(&self, filter: SubscriptionFilter) -> Result<SubHandle<Event>, Error>;
}
```

```rust
// A pane-output watcher (continuous byte stream, object-scoped)
let watcher: SubHandle<Event> = session.subscribe(
    SubscriptionFilter {
        kinds: EventKindSet::OUTPUT,
        object_id: Some(ObjectId::Pane("%5".into())),
    }
)?;
while let Some(event) = watcher.next().await {
    match event {
        Event::Output(bytes) => render(bytes),
        Event::Pressure { dropped } => warn!("missed {dropped} output events"),
    }
}
// dropping `watcher` unsubscribes
```

### 4.2 `SubscriptionFilter` as the sole subscription control

No separate `Interest` struct, no `NotificationSet` bitmask exposed to the
caller, no all-or-nothing `no-output` toggle. One filter type:

```rust
struct SubscriptionFilter {
    /// Which event kinds to receive.
    kinds: EventKindSet,
    /// If set, only events mentioning this object id.
    object_id: Option<ObjectId>,
    /// Backpressure policy for this subscription (output watchers differ from
    /// lifecycle watchers).
    backpressure: BackpressurePolicy,
}

enum BackpressurePolicy {
    /// Unbounded. Used for reply rows and low-volume lifecycle events.
    Unbounded,
    /// Bounded, drop oldest when full. Notify the consumer of each batch
    /// dropped via a `Pressure` event.
    BoundedDrop { capacity: usize },
}
```

The call-site picks the policy: output watchers use `BoundedDrop` (output is
high volume); lifecycle watchers use `Unbounded` (layout/session events are
infrequent). This replaces `<Interest as Default>::output: false` with a
conscious per-subscription choice.

### 4.3 Routing inside the pump

On each non-body line, the registry iterates the subscription list. For each
`ActiveSubscription`, if the filter matches, the event is sent on that
subscription's channel. If the channel is full (for bounded subscribers), the
policy is applied: oldest event dropped, and a counter incremented. When the
counter reaches a threshold, a `Pressure` event is sent on the same channel
(instead of the dropped event), and the counter resets.

The iteration is O(N) for N subscriptions. With at most a few dozen active
watchers this is fine. If N grows large (hundreds), a secondary index
(`HashMap<ObjectId, Vec<usize>>`) can be added; that is an optimization, not an
architecture change.

### 4.4 The existing events this subsumes `[src]`

Today's `Handler::on_notification` and `Handler::on_output` (`[src command.rs:123-126]`)
receive all events the `Interest` mask permits, with no per-object filtering, no
channel isolation, and RAII cancellation. The subscription ledger replaces both
methods and the `Handler` trait entirely: events are dispatched to specific
subscription channels by the registry. If no subscription matches an event line,
it is dropped (no allocation, no decode). This preserves the property from
today's `Interest` ("`no-output` → parser skips them entirely — no decode, no
allocation," `[src command.rs:85-88]`) but makes it per-subscription rather than
global.

---

## 5. Object identity — `PaneHandle` above subscriptions `[inf]`

Subscriptions are the raw mechanism. The watch scenario is better expressed one
level up: a `PaneHandle` tracks a named pane across its lifetime, provides a
combined stream of output + lifecycle events, and terminates when the pane
closes.

```rust
impl Session {
    /// Observe a pane by id. Returns a handle that yields output bytes and
    /// lifecycle events until the pane closes. Built atop subscriptions
    /// internally; implementable without changes to the registry.
    pub fn observe_pane(&self, pane_id: &str) -> Result<PaneHandle, Error>;
}

struct PaneHandle {
    /// Combined stream of PaneEvents.
    stream: Receiver<PaneEvent>,
}

enum PaneEvent {
    Output(Vec<u8>),
    ModeChanged,
    Closed,
    // ...
}

impl PaneHandle {
    /// A stream that terminates when the pane closes.
    pub fn events(&mut self) -> impl Stream<Item = PaneEvent> { ... }
}
```

Internally, `observe_pane` creates **two subscriptions** against the registry:
one for `%output/%extended-output` with `object_id = pane`, and one for
lifecycle events (`%window-pane-changed`, `%pane-mode-changed`). Both channels
feed into a multiplexed `PaneEvent` stream. When a lifecycle subscription
yields a "pane closed" event, the combined stream terminates. `PaneHandle::drop`
cancels both subscriptions.

This layer does not require registry changes. It is a consumer of the
subscription surface, not a modification of it. It belongs in the design doc
because it is the primary motivation for object-scoped filters: the watch
scenario is the use case, and `PaneHandle` is the ergonomics.

---

## 6. The pump — one thread, one registry, one dispatch loop `[inf]`

The pump is a single thread running a loop:

```
loop {
    msg = channel.recv()
    match msg {
        Line(text)      => dispatch_line(registry, text),
        RegisterQuery(q)=> registry.register(q),
        CancelQuery(id) => registry.cancel(id),
        Subscribe(f)    => registry.add_subscription(f),
        Unsubscribe(id) => registry.remove_subscription(id),
        Eof | %exit     => drain_and_stop(registry),
    }
}
```

### 6.1 Line dispatch

```
fn dispatch_line(reg: &mut Registry, line: &str) {
    if reg.in_block {
        // body line for the inflight query
        match reg.inflight.decoder.push_line(line) {
            Ok(Some(row)) => {
                let _ = reg.inflight.row_tx.send(StreamItem::Row(row));
            }
            Ok(None) => {}   // partial row; decoder accumulating
            Err(e) => {
                let _ = reg.inflight.row_tx.send(StreamItem::Error(e.into()));
            }
        }
        if line.starts_with("%end") || line.starts_with("%error") {
            reg.inflight.decoder.finish();
            reg.inflight.row_tx.send(StreamItem::Complete);
            reg.inflight = None;
            start_next_pending(reg);
        }
        return;
    }

    // non-body line: check subscriptions
    if let Some(event) = parse_event(line) {
        for sub in &mut reg.subscriptions {
            if sub.filter.matches(&event) {
                let sent = sub.event_tx.send(StreamItem::Event(event.clone()));
                // handle backpressure: if send fails (bounded full), apply policy
            }
        }
    }
}
```

Note: this sketch merges body-line dispatch and event dispatch into one function
for clarity. Today they are separated into `pump_block_line` and the outer
`pump_line` (`[src parser.rs:69-138]`). The merged version preserves the
property: body lines go to the decoder *only*; event lines go to subscriptions
*only*; no line is ambiguously dispatched.

### 6.2 Starting an in-flight query

```
fn start_query(reg: &mut Registry, pending: PendingQuery) {
    let line = pending.invocation.to_control_line();  // the tested encoder
    reg.stdin.write_all(line.as_bytes());
    reg.stdin.write_all(b"\n");
    reg.inflight = Some(pending.inner);
}
```

The `to_control_line()` call is the **Invocation encoder** — the missing deep
module from the prior wave, gpt's core contribution. Today the pump calls
`format!("{}\n", rendered)` on a raw string (`[src session.rs:209]`); the
encoder is the tested boundary that prevents this from being injection-unsafe.
It is the only place control-line quoting is decided.

### 6.3 Backpressure rationale

- **Reply rows:** unbounded. A reply body is bounded by the query itself
  (you're not going to have a million-row `list-panes`; and `capture-pane`
  content is tokenised to rows). The channel grows but within the bounds of the
  reply volume. No backpressure needed.
- **Output events:** bounded with drop-oldest. `%output` is a terminal byte
  stream that can produce tens of thousands of events per second. The watcher
  picks the capacity and the policy. A slow consumer sees `Pressure` events and
  knows bytes were lost; a fast consumer sees every event. The pump never blocks
  because a consumer is slow — the policy absorbs the pressure locally.
- **Lifecycle events:** unbounded. They are infrequent; a slow consumer can
  buffer a few hundred without concern. If a consumer is so slow that
  lifecycle events accumulate unboundedly, the consumer is broken and the
  unbounded channel is a deliberate "let it grow and fail visibly" choice.

This is a conscious departure from today's model: the global `no-output`
opt-out (`[src session.rs:149-157]`, `[src command.rs:85-88]`) is replaced by
per-subscription policy. A session can have one output watcher using
`BoundedDrop` and be unaffected by another.

---

## 7. How the hard cases resolve `[inf]`

### 7.1 Cancellation mid-flight

The caller drops the `QueryHandle`. The pump receives the cancel message.
Scenarios:

- **Query still queued** (`pending`): remove it. The decoder was never driven.
- **Query is `inflight`**: the decoder's next `push_line` call returns an
  immediate `Ok(None)` (cancelled decoder skips all lines). At `%end` or
  `%error`, `finish` is a no-op, the slot is freed, and the next pending query
  starts. The cancelled query's channel sender is dropped; late rows error
  harmlessly on send. No row from the cancelled query reaches any consumer.
- **Cancelled during `%output` drain**: same thing. The pump must drain the
  block to free the slot (because tmux will still emit `%end`), but the
  cancelled decoder discards everything.

This is the structural guarantee that a cancelled query's rows cannot leak to a
subsequent consumer — the decoder is per-query and retires with the query. No
shared mutable parse state.

### 7.2 Output backpressure

A watcher picks `BoundedDrop { capacity: 1024 }`. When the pump sends the 1025th
event and the channel is full: the send fails. The pump increments a per-
subscription `dropped` counter in the registry. When `dropped % 256 == 0`, the
pump sends a `Pressure { dropped }` event on the *same channel* (replacing what
would have been an output event), and `dropped` resets to 0. The watcher sees
`Pressure` and knows "I lost N events; redraw from the last full frame." The
pump never blocks on a slow output consumer.

### 7.3 Dynamic schemas (the power-user path)

A caller wants 3 of 35 `Pane` fields, not the focused 6. They build a schema:

```rust
let schema = PaneSchema::fields(&[
    Field::PaneId,
    Field::SessionName,
    Field::PanePid,
]);
let stream: QueryHandle<Row> = session.execute(schema)?;
while let Some(item) = stream.next().await {
    let row = item.unwrap_row();
    let pid: u32 = row.get(Field::PanePid)?;   // checked typed accessor
}
```

The `PaneSchema` is a `Query` whose `create_decoder()` returns a decoder that
knows exactly these three fields. The format string is generated from the same
field list. There is no `.format()` method that can desync from the decoder —
the schema is the single source. This is the unified path from §6 of
`stream.md`: the power user's field selection and the typed `query::Panes` are
the same mechanism.

### 7.4 Versioned codecs

The current typed module documents four row codec shapes (`[src typed.rs:9-24]`):
`#{q:}`+shlex, tab-separated, single-buffer, and default-output. The registry
doesn't pick codecs — the query type does, via `create_decoder`. A
`query::Panes` knows it uses `#{q:}`+shlex for tmux ≥ X and tab-separated for
older; the decoder factory checks the feature gates and constructs the right
codec. The registry is codec-agnostic. Codec knowledge lives in the query
types, which is where per-command version-branching already lives
(`[src commands/windows_and_panes/split_window.rs:322-344]`).

### 7.5 The raw/custom escape hatch

For commands the crate has no typed decoder for (the long tail of ~90 commands,
or newly-added tmux commands), a `RawQuery` wraps an arbitrary `Invocation` and
returns raw body lines:

```rust
let raw = session.execute(RawQuery::new(
    Invocation::named("list-panes").arg("-F").arg("#{pane_id}"),
))?;
while let Some(item) = raw.next().await {
    match item {
        StreamItem::Row(row) => { /* raw line text */ },
        ...
    }
}
```

`RawQuery`'s decoder is the identity decoder (each line is a row). This is the
escape hatch — deepseek's flexibility at the edge, not the core. Callers who
need a custom decoder for a raw command construct their own decoder and build a
custom query type — but that's the 1% path.

### 7.6 No request-id — honest handling

The protocol doesn't have one. The registry doesn't fake one. The in-flight
slot and FIFO ordering are the only correlation mechanism available, and the
type system enforces "at most one." A consumer who sends a query and drops the
handle before it starts is cancelling, not leaking. A consumer who holds two
handles (one active, one queued) doesn't need a request-id — the FIFO order is
the implicit correlation. This is not a shortcoming of the design; it's the
honest acknowledgement of the protocol's limit.

---

## 8. The consumer surface in one view `[inf]`

```rust
// --- fixed query (the common case) ---
let panes: QueryHandle<Pane> = session.execute(query::Panes::new().all())?;
while let Some(item) = panes.next().await {
    match item {
        StreamItem::Row(pane) => render_pane(pane),
        StreamItem::Complete => break,
        StreamItem::Error(e) => handle_err(e),
    }
} // handle dropped here → cancellation if query still in flight

// --- watch / subscription ---
let watcher: SubHandle<Event> = session.subscribe(SubscriptionFilter {
    kinds: EventKindSet::OUTPUT | EventKindSet::PANE_CHANGED,
    object_id: Some(ObjectId::Pane("%5".into())),
    backpressure: BackpressurePolicy::BoundedDrop { capacity: 1024 },
})?;
while let Some(event) = watcher.next().await {
    match event {
        Event::Output(bytes) => { ... }
        Event::PaneChanged(pane_id) => { ... }
        Event::Pressure { dropped } => { /* redraw from scratch */ }
    }
} // handle dropped → unsubscribed

// --- object identity ---
let pane: PaneHandle = session.observe_pane("%5")?;
while let Some(ev) = pane.events().await {
    match ev {
        PaneEvent::Output(bytes) => { ... }
        PaneEvent::Closed => break,
    }
} // handle dropped → subscriptions cancelled

// --- dynamic schema (power user) ---
let schema = PaneSchema::fields(&[Field::PaneId, Field::SessionName]);
let rows: QueryHandle<Row> = session.execute(schema)?;
while let Some(item) = rows.next().await {
    let name = item.unwrap_row().get(Field::SessionName)?;
}

// --- raw escape hatch ---
let raw: QueryHandle<String> = session.execute(RawQuery::new(
    Invocation::named("list-panes").arg("-F").arg("#{pane_id} #{session_name}"),
))?;
```

---

## 9. Connection to the command-architecture wave `[inf]`

This registry design does not re-do the prior wave's work. It **installs it in
the pump** at the seams the wave identified:

| wave contribution | where it lives in this design |
|---|---|
| **parser off the command** (fresh decoder per execution) | `Query::create_decoder()` returns a fresh decoder; the decoder is the parsing unit, not the command struct |
| **Invocation + tested encoder** deep module | `Invocation::to_control_line()` called once in `start_query` (§6.2); the only control-line encoding boundary |
| **schema as source of truth** (one declaration → format + decoder) | the dynamic schema path (§7.3) and `FeatureGateSchema` (§7.4); query types delegate to schemas internally |
| **two products, one mechanism** (catalog vs query distinction reframed) | catalog is a subprocess adapter (invocation → `to_argv()` — outside the registry); query is the typed streaming path above; both build `Invocation` |
| **control-mode-primary, subprocess-adapter** | the registry is control-mode-only; subprocess is a separate transport that calls `Invocation::to_argv()` — no registry, no streaming, no subscriptions (batch by nature) |
| **reply-text-is-identical (Seam B)** | the decoder's `push_line` codepath does not differ per transport; the subprocess adapter feeds captured-stdout lines to the same decoder (non-streaming, but same codec) |

The wave's conversation — about `Command` traits, decoder placement, schemas —
produced the primitives. The registry composes them into a surface where the
consumer doesn't pick them and the invalid states (wrong decoder, leaked rows,
unbounded memory, subscription-to-nothing) are unrepresentable by construction.

---

## 10. What's load-bearing now vs deferred

**Load-bearing** — must be settled before the query/schema types are drawn:

1. The registry as the single pump-owned routing/dispatch structure (§2).
2. `Query` separated from `Decoder`; decoder internal, consumer sees rows (§3.2–3.3).
3. `SubscriptionFilter` with object-id affinity and per-subscription backpressure policy (§4.2).
4. The `Invocation` encoder as the single control-line serialization boundary (§6.2).
5. Row emission at `push_line`, not at `finish` (§3.3) — the streaming guarantee.
6. RAII cancellation via handle drop (§3.5, §4).

**Deferred** — implementation choices that don't change the architecture:

- Exact channel types (tokio `mpsc` vs `std::sync::mpsc` vs `crossbeam`).
- The `PaneHandle` API surface (depends on which tmux events carry lifecycle info).
- The codec-registry proposal from earlier (§7.4's versioned codec dispatch within `create_decoder` — each query type owns its own codec knowledge; centralization can wait).
- The secondary subscription index (`HashMap<ObjectId, ...>`) — only if profiling shows O(N) routing is hot.
- The generator (commands and format-variables) — targets the query types and schemas that implement `Query`, which are downstream of this design.
- `bon` on construction structs — orthogonal; applies to `Invocation` construction, not the streaming surface.
- `target::` wiring — orthogonal construction cleanup.

---

## 11. What not to do `[inf]`

- **Don't expose decoder types to consumers.** The consumer picks a query
  type or schema. The decoder is constructed internally by `create_decoder`.
  There is no surface where a consumer can pair a decoder with an invocation
  — that surface IS the invalid state.
- **Don't keep the single-callback `Handler` for events.** Replace with the
  subscription ledger (§4). One callback is neither composable nor filterable
  nor cancellable.
- **Don't batch rows until `%end`.** Rows are emitted via `push_line` as they
  are decoded (§3.3). `finish` validates, it does not return data.
- **Don't make backpressure a global toggle.** Output volume is per-watcher;
  the policy is per-subscription (§4.2, §6.3). The global `no-output` opt-out
  is retired.
- **Don't assume the consumer is a blocking thread.** The `QueryHandle` and
  `SubHandle` are channel-based; async and sync consumers both pull from
  channels. No trait mandates a runtime.
- **Don't pursue concurrent queries as a goal.** The protocol has no request-id
  and processes serially (§1.1). One query in flight, FIFO queued — honest,
  protocol-respecting, and the type system enforces it.
- **Don't fuse parse state into the query struct.** The decoder is a separate
  object created fresh per execution — the convergent move of the prior wave,
  now structural to cancellation-safety and the streaming guarantee.

---

## 12. References `[src]`

- Pump threading model + mpsc job channel + blocking `execute`:
  `control_mode/session.rs:1-8,146,197,201,282-289,354-384`
- Sans-IO line dispatch + in-flight slot:
  `control_mode/parser.rs:30,40-48,69-138`
- `BodySink` stash + type-erased reply:
  `control_mode/command.rs:41-48`
- Two-stream split (solicited returned, unsolicited pushed):
  `control_mode/command.rs:1-8`
- `Interest` as kind-bitmask, single `Handler` callback:
  `control_mode/command.rs:81-135`
- Four row codec shapes documented:
  `control_mode/typed.rs:9-24`
- `RawCommand` as the existing escape hatch:
  `control_mode/command.rs:50-79`
- Global `no-output` opt-out via `refresh-client -f no-output`:
  `control_mode/session.rs:149-157`
- Per-command `shell_quote` helper (not a reusable boundary):
  `control_mode/typed.rs:39-47`

Prior artifacts in this directory are not re-litigated. `stream.md` is the
diagnosis; this doc is the forward direction.
