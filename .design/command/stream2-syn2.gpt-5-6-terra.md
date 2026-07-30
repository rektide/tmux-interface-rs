---
type: Architecture synthesis
title: Stream-native tmux control with catalog-resolved handles
description: Selected architecture for an advanced tmux control-mode Rust library. An immutable schema catalog resolves protocol intent, while an actor-like session runtime owns positional replies, bounded streams, subscriptions, lifecycle, and staleable object projections. Request/response is bounded collection over the same row-stream core.
resource: /.design/command/stream2-syn2.gpt-5-6-terra.md
tags: [architecture, synthesis, control-mode, streaming, request-response, schema, backpressure, replay]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: selected-baseline
    resource: /.design/command/stream2-syn.gpt-5-6-terra.md
    title: Streaming control sessions with a catalog and a runtime registry
    author: ai:gpt-5-6-terra
  - id: architecture-review
    resource: /.design/command/stream2-review.gpt-5-6-terra.md
    title: Review of the Stream2 syntheses
    author: ai:gpt-5-6-terra
  - id: stream-native-synthesis
    resource: /.design/command/stream2-syn.glm-5-2.md
    title: Stream2 synthesis - one stream-native core, req/res as its projection
    author: ai:glm-5-2
  - id: stream-runtime
    resource: /.design/command/stream2.glm.md
    title: The session is a registry
    author: ai:glm
  - id: catalog-substrate
    resource: /.design/command/stream2.m3.md
    title: The registry is the substrate
    author: ai:m3
  - id: live-transport
    resource: /src/control_mode/session.rs
    title: Current control-mode transport
    author: project
---

# Stream-native tmux control with catalog-resolved handles

## Executive Decision

The library should become a stream-native control system with this shape:

```text
intent                              session-owned execution
------                              -----------------------
typed query                         one positional reply slot
dynamic field selection  ->        bounded row handle
raw invocation                      FIFO and drain state
event subscription                  object-affinity routing
                                   bounded event handle
SchemaCatalog                       staleable object projections
```

There are two modules with a narrow boundary:

1. `SchemaCatalog` is immutable, sans-I/O protocol knowledge. It validates an
   operation against session capabilities and resolves intent to an `Invocation`,
   `ReplyPlan`, or `EventPlan`.
2. `SessionRuntime` is an actor-like state machine owned by one `tmux -C` session.
   It is the only owner of positional reply framing, pending requests, stream
   routing, subscription state, output demand, projections, and lifecycle.

The public API exposes handles, not decoder composition. A typed request returns
a `QueryHandle<Row>` that yields rows as tmux emits them. `collect(limit)` is the
ordinary request/response convenience over that same handle. Subscriptions yield
`SubscriptionHandle<Event>`. Object handles expose a cached projection with
explicit freshness, not a false promise of a perfectly current replica.

This is the selected synthesis because it preserves the stream-native product
insight while making the boundaries and failure behavior precise enough to
implement and test.

## Non-Negotiable Constraints

The design follows the control-mode wire protocol rather than reshaping it into
multiplexed RPC.

| Wire fact | Architecture consequence |
|---|---|
| Reply blocks are positional `%begin ... %end` or `%error` sequences with no request ID | Exactly one request owns a reply producer at a time. Submitted requests queue locally in FIFO order. |
| Reply body lines arrive incrementally | The producer emits row values before `%end`; a `Vec` is optional collection work. |
| Notifications and pane output are unsolicited | They route through a subscription table, never through the active query decoder. |
| A cancelled request still has a reply block on the wire | The runtime drains through the terminator before it starts the next request. |
| Notifications can be incomplete and have no common revision | Object projections must become `Stale` when certainty is lost. |
| Tmux can outproduce user code | Every ingress and egress queue has a finite capacity and an observable full policy. |

The current parser already has one in-flight `BodySink` and sees each body line
incrementally. The current session batches the result by waiting until that sink
finishes. The redesign retains the parser's positional discipline and moves the
batching boundary from the transport core to an opt-in collection helper.

## Architecture

```mermaid
flowchart TB
    Caller[Caller] --> Intent[Query, dynamic schema, raw invocation, or subscription]
    Intent --> Catalog[SchemaCatalog]
    Catalog --> Resolved[Resolved invocation and plans]
    Resolved --> ApiInbox[Bounded API inbox]

    Reader[ControlTransport reader] --> WireInbox[Bounded wire inbox]
    ApiInbox --> Runtime[SessionRuntime]
    WireInbox --> Runtime
    Runtime --> Writer[ControlTransport writer]
    Writer --> Tmux[tmux -C]

    Runtime --> Rows[QueryHandle Row]
    Runtime --> Events[SubscriptionHandle Event]
    Runtime --> Projections[ProjectionStore]
    Projections --> Objects[Pane/Window/Session handles]
```

### Module dependency direction

```text
protocol     <- schema
protocol     <- runtime <- query / subscription / object public facades
transport    <- runtime
```

- `protocol` owns structured invocation words, control-line encoding, framing,
  raw event recognition, and typed identifiers. It does not know a catalog,
  channel, child process, or public query type.
- `schema` owns `SchemaCatalog`, operations, row and event layouts, codecs,
  availability, and generation input. It does not own session state or I/O.
- `transport` represents the live child and replay traces. It does not decode
  typed replies or make public routing decisions.
- `runtime` composes the previous modules and owns all mutation for one session.
- The public facades declare intent and hold handles. They cannot install a
  decoder for a registered operation.

This dependency direction is the architectural seam. A schema tool can run with
no tmux. A runtime replay test can use a small in-memory catalog. A new transport
can exercise the same runtime rather than fork query and subscription semantics.

## The Immutable Catalog

`SchemaCatalog` is the common description of the operations the library knows.
It is one graph of related declarations, but it is not a networked registry and
does not need to be mutable at runtime.

```rust
pub struct OperationSpec {
    pub id: OperationId,
    pub availability: Availability,
    pub invocation: InvocationSpec,
    pub reply: ReplySpec,
}

pub struct ReplySpec {
    pub framing: ReplyFraming,
    pub layout: RowLayout,
    pub codec: CodecSpec,
    pub malformed_row: MalformedRowPolicy,
    pub end_policy: EndPolicy,
}

pub struct EventSpec {
    pub kind: EventKind,
    pub availability: Availability,
    pub payload: EventLayout,
    pub affinity: AffinityExtractor,
    pub projection_effect: ProjectionEffect,
}
```

### Catalog responsibilities

The catalog must resolve all parts of a registered protocol contract together:

```text
typed or dynamic intent
        |
        v
availability validation against session capabilities
        |
        v
Invocation + ReplyPlan<Row> or EventPlan<Event>
```

`ReplyPlan<Row>` is a factory for a fresh row producer. The active request owns
the producer after resolution. It is never a caller-provided `dyn Decoder`.

This means the following cannot be expressed for known operations:

```rust
// This API must not exist.
session.execute(list_panes_invocation, arbitrary_decoder)
```

The format layout, the codec, and the decoder are one protocol contract. The
catalog emits them from the same `ReplySpec`; callers choose a known typed query
or a dynamic field selection, not a separately composable parser.

### Schema is richer than a Rust struct

`RowLayout` must record the wire decisions that current hand-written decoders
embed inconsistently:

- The exact `-F` field order and format expressions.
- Separator and quoting strategy.
- Scalar conversion and field optionality.
- Codec: q/shlex, tab-separated, single buffer, default output, or bespoke.
- Malformed-row behavior: reject the stream, skip the row, or represent a field
  error.
- End-of-block behavior and whether a response is row-shaped at all.

The catalog can generate typed query wrappers, dynamic field accessors, docs,
format layouts, and decoder scaffolding. It cannot safely generate every render
rule. When tmux changes the semantic meaning of a flag, the schema selects a
tested hand-authored rendering hook instead of encoding a fragile conditional in
a generic generator.

### Availability is data, progressively

Every catalog declaration has `Availability`. A session resolves it against two
facts:

1. The maximum catalog compiled into this build.
2. The tmux version and capabilities observed when attaching.

The result is `Supported`, `Deprecated`, or a typed `Unsupported` reason before
an invocation is written. This is the right direction for replacing scattered
version guards, but it should be migrated operation by operation. Do not first
rewrite every existing feature flag, and do not claim the runtime supports code
that this build did not compile.

A deterministic digest of the catalog is useful for generated-output checks and
diagnostics. Content-addressed distribution, remote update protocols, and
runtime catalog subscriptions are deferred until a concrete tool needs them.

## The Session Runtime

`SessionRuntime` is a single-owner state machine. All runtime mutation happens
on its event loop; public clones of `ControlSession` submit messages and own
receivers or cancellation tokens only.

```rust
struct SessionRuntime {
    lifecycle: Lifecycle,
    capabilities: Capabilities,
    active: ActiveRequest,
    pending: VecDeque<PendingRequest>,
    subscriptions: SubscriptionTable,
    projections: ProjectionStore,
    output_demand: OutputDemand,
}

enum ActiveRequest {
    Idle,
    AwaitingBegin(RequestState),
    Streaming(RequestState),
    Draining { request: RequestId, terminal: TerminalState },
}

enum Lifecycle {
    Attaching,
    Live,
    TearingDown,
    Dead,
}
```

### Request state machine

The runtime may accept multiple requests into a bounded local queue, but writes
only one invocation that expects a block. Its transitions are:

```text
Idle -- accepted request --> AwaitingBegin
AwaitingBegin -- %begin --> Streaming
Streaming -- valid row --> Streaming and deliver row
Streaming -- %end --> finish normally, then Idle
Streaming -- %error --> finish error, then Idle
Streaming -- receiver dropped/full/decode error --> Draining
Draining -- body line --> discard
Draining -- %end or %error --> Idle
any state -- EOF or %exit --> Dead and fail every handle
```

The `Draining` state is mandatory. It records that local delivery is finished
while wire ownership remains active. The next queued request cannot start until
the terminal frame arrives. This protects the positional protocol without
requiring false concurrent-query support.

### Lifecycle is a broadcast terminal event

When the runtime sees EOF, a transport error, or `%exit`, it transitions to
`Dead` once. That transition must complete every outstanding handle exactly once:

- The active query receives `QueryError::SessionClosed`.
- Pending queries receive `SubmitError::SessionClosed` or the corresponding
  terminal query error, according to whether a handle has already been issued.
- Every subscription receives `SubscriptionError::SessionClosed`.
- Object projections become `Stale` or terminal `Gone` only where the event
  evidence supports it; the session itself is no longer usable either way.

No caller may remain parked because the pump exited before it sent a reply. This
fixes a failure mode hidden by the current per-request blocking channel.

## Control Transport And Replay

The runtime owns the protocol semantics; `ControlTransport` is the narrow line
source and sink it drives.

```rust
trait ControlTransport {
    fn send(&mut self, invocation: EncodedInvocation) -> Result<(), TransportError>;
    fn recv(&mut self) -> Result<TransportLine, TransportError>;
    fn close(&mut self);
}
```

`ChildTransport` adapts `tmux -C` stdin and stdout. `ReplayTransport` yields a
scripted sequence of lines, EOF, and transport failures. They feed exactly the
same runtime, framing parser, subscription routing, and terminal-handle logic.

Replay is not merely a test double. It makes the most important protocol claims
deterministic:

| Trace | Expected result |
|---|---|
| Begin, two valid rows, end | First row is available before end; collection returns both rows. |
| Cancel A, A body, A end, begin B, B body, B end | No A row arrives at B; B begins only after A end. |
| Output flood and reply block | Watcher overflow does not prevent reply framing. |
| EOF with one active and two queued requests | All three handles receive a terminal error. |
| Unknown notification between replies | Framing remains synchronized; no reply row is lost. |
| Event during object refresh with reconciliation overflow | Object becomes `Stale`, never falsely `Known`. |

The trait should stay internal until a genuine non-child transport requires
downstream extensibility. Its immediate value is parity between production and
deterministic tests.

## Query Handles And Request/Response

The stream is the core primitive. A query returns promptly when accepted into the
bounded API queue and begins yielding rows once it reaches the wire.

```rust
pub struct QueryHandle<Row> {
    receiver: Receiver<Result<Row, QueryError>>,
    cancel: CancelRequest,
}

impl ControlSession {
    pub fn execute<Q: QueryIntent>(&self, query: Q)
        -> Result<QueryHandle<Q::Row>, SubmitError>;

    pub fn execute_collect<Q: QueryIntent>(
        &self,
        query: Q,
        limit: CollectLimit,
    ) -> Result<Vec<Q::Row>, QueryError>;
}
```

`execute_collect` must invoke `execute` and collect its returned handle. It is
not a second query implementation. This keeps capability resolution, codec
selection, errors, queueing, and cancellation behavior identical for stream and
batch callers.

`CollectLimit` includes at least row and byte budgets. A request/response helper
that constructs a `Vec` without a resource limit would reintroduce the same
unbounded-memory failure the streaming redesign removes elsewhere.

### Query terminal outcomes

| Condition | Result | Runtime follow-up |
|---|---|---|
| `%end` after valid rows | Normal end | Start next pending request. |
| `%error` | `QueryError::Tmux` | Start next pending request. |
| Decode error | `QueryError::Decode` | Stop delivery and drain current block. |
| Consumer drops handle | No more delivery | Drain current block. |
| Query queue overflows | `QueryError::ConsumerTooSlow` | Stop delivery and drain current block. |
| EOF or `%exit` | `QueryError::SessionClosed` | Terminate the session. |
| Invalid framing or truncated block | `QueryError::Incomplete` | Terminate or desynchronize according to framing policy. |

Every non-normal route is an observable value. A client never receives an
indistinguishable partial collection.

### Dynamic and raw queries

Known typed queries and dynamic selected-field queries resolve through the
catalog:

```rust
let panes = session.execute(ListPanes::in_window(window_id))?;
let subset = session.execute(DynamicQuery::panes([PaneField::Id, PaneField::Title]))?;
```

The explicit escape hatch is raw lines:

```rust
let lines = session.execute_raw(invocation)?;
```

Raw access provides framing, FIFO, bounded delivery, cancellation, and session
lifecycle guarantees. The application owns semantic interpretation of its lines.
There is intentionally no registered-operation API that joins arbitrary caller
decoder logic to a known invocation.

## Subscription Handles

Subscriptions are independent of the single reply slot. They are stored in one
runtime table and filter typed events by event kind and optional object affinity.

```rust
pub struct SubscriptionSpec<Event> {
    kinds: EventKinds,
    affinity: Option<ObjectId>,
    overflow: OverflowPolicy,
    event_plan: EventPlan<Event>,
}

pub enum OverflowPolicy {
    Close,
    Latest,
    ReportGap,
}
```

The runtime parses an incoming notification once, derives its affinity keys, and
delivers the typed value only to matching live entries. Dropping a handle sends a
runtime cancellation message that removes the subscription. Its API promise is
local: after cancellation is processed, no later event is delivered to that
handle. It must not pretend every tmux notification source has a remote
unsubscribe operation.

### Overflow policy is part of event semantics

| Event family | Default policy | Meaning |
|---|---|---|
| Lifecycle, layout, and state invalidation | `Close` | Missing an event ends the subscription; the caller must refresh/reopen. |
| Pane bytes | `ReportGap` | The handle reports missing byte ranges/chunks; bytes are never silently replaced. |
| Explicitly replaceable telemetry | `Latest` | Newest state replaces older state only because the type declares it safe. |

`Block` is not a general subscription policy. Waiting for a slow consumer on the
single runtime loop delays framing, request progress, and all other watchers. A
future lossless recording sink is possible only as an explicitly separate
bounded/quota-managed storage component, with its own error model.

### Output demand

Pane output requires tmux-level configuration rather than merely local event
routing. `OutputDemand` reference-counts active output watchers and serializes
the corresponding `no-output` configuration transition through the request slot.

A watcher is considered live only after the runtime has completed the enabling
transition. When the last watcher is removed, output can be disabled through the
same serialized mechanism. This replaces construction-time, session-global
`Interest::output` with a defined lifecycle for output production. The exact
tmux commands and version compatibility belong in a focused protocol experiment.

## Object Projections

Object handles are a convenience view above snapshots and subscriptions. They
must preserve useful identity without overstating consistency.

```rust
pub enum ObjectState<T> {
    Unknown,
    Known(T),
    Stale(T),
    Gone,
}

pub struct PaneHandle {
    id: PaneId,
    state: WatchReceiver<ObjectState<PaneSnapshot>>,
    events: SubscriptionHandle<PaneEvent>,
}
```

### Projection effects

Catalog event declarations describe only effects the library can justify:

| Event evidence | Effect |
|---|---|
| Complete replacement field or unambiguous delta | Apply the field/delta and preserve `Known`. |
| Confirmed object removal | Move to `Gone` and finish object event delivery. |
| Object ID with no complete new value | Keep the old snapshot but move to `Stale`. |
| Collection-level invalidation | Mark the collection and affected objects stale. |
| Unknown or out-of-scope event | Preserve cached data and mark scope stale when identifiable. |

`observe_pane` first installs the local event filter, then starts a targeted
snapshot query. It buffers matching events during the refresh and reconciles
them after the snapshot completes. If the buffer overflows, framing is ambiguous,
or the session reconnects, the result is `Stale` rather than `Known`.

This is intentionally not a linearizable object store. Tmux does not attach a
shared revision to query responses and notifications, so the runtime cannot
prove snapshot/event ordering in every case. Users who need current truth call
`refresh`; users who can render a last-known value receive an ergonomic object
handle without a lie in its type.

## Queueing And Fairness

The runtime bounds all three queue domains:

```text
tmux stdout reader -- bounded wire inbox --> SessionRuntime
application calls  -- bounded API inbox  --> SessionRuntime
SessionRuntime     -- bounded handle queues --> callers
```

When the wire inbox is full, the reader stops reading so OS-pipe backpressure
applies rather than memory growing without limit. When the API inbox is full,
submission returns `SubmitError::Busy`. When a handle queue is full, its typed
policy runs locally.

The event loop must service both wire and API work fairly. It cannot indefinitely
process a sustained output flood while ignoring cancellation, but it also cannot
postpone reply framing behind arbitrary API submissions. Use a bounded wire
batch followed by at least one pending API control message where available. The
exact select/channel library is an implementation detail; the fairness test is
not.

## Explicit Non-Goals

The following are not part of the initial architecture:

- Concurrent reply blocks or client-side pipelining. The protocol offers no
  correlation ID, so this would be a false capability.
- A consumer-visible CID, remote schema registry, or live catalog subscription.
  A deterministic catalog digest is sufficient until a real tooling need exists.
- A lossless unbounded internal event log or an authoritative object replica.
- Request-to-notification causal attribution. Local sequence IDs aid tracing but
  do not prove tmux causality.
- A required async runtime. The runtime may use threads internally; a blocking
  iterator can ship first and an optional async `Stream` adapter can follow.
- A public arbitrary-decoder plug-in API for registered operations.

These are deferrals, not claims that the capabilities are impossible. They do not
block a correct stream-capable control session and should not delay its proof.

## Implementation Gates

### Gate 1: replayed streaming request slot

Build structured `Invocation`, tested line encoding, framing, internal
`ControlTransport`, `ReplayTransport`, `SessionRuntime`, and one hand-authored
`ReplyPlan` for `list-panes`.

Pass only if:

- A row reaches `QueryHandle` before `%end`.
- Collection receives the same rows through the same handle path.
- Two requests are written and completed in FIFO block order.
- Cancellation and consumer overflow enter `Draining`; the next request begins
  only after the prior terminator.
- EOF and `%exit` fail active and pending handles exactly once.

### Gate 2: subscriptions under load

Replace session-wide `Interest` and callback `Handler` with the subscription
table. Add pane-output filtering, bounded queues, `ReportGap`, and output-demand
transitions.

Pass only if:

- Two output watchers and one query coexist.
- One slow watcher cannot prevent a query row or a fast watcher from progressing.
- Dropping one watcher does not alter the other.
- Output enable/disable ordering works in replay and live tmux fixtures.

### Gate 3: one catalog-backed reply family

Add `SchemaCatalog` for panes. Generate its `-F` layout and reply producer from
one `ReplySpec`; route fixed `ListPanes` and dynamic field selection through it.

Pass only if:

- A format field reorder cannot produce a positional decoder mismatch.
- Codec and malformed-row policy remain explicit and test-covered.
- An unsupported capability fails before a command is written.
- Generated artifacts are reproducible or omitted from version control.

### Gate 4: staleable object observation

Add one `PaneHandle` projection with targeted refresh and event reconciliation.

Pass only if:

- Removal transitions to `Gone` and ends pane lifecycle delivery.
- Incomplete notifications change `Known` to `Stale`.
- Reconciliation overflow produces `Stale`.
- A caller can refresh a stale projection back to a known snapshot.

### Gate 5: catalog and ergonomic expansion

Migrate additional reply families, events, options, and availability metadata.
Add documentation/code generation only where it replaces a proven duplicated
source of truth. Add optional async adapters after handle ownership and replay
conformance are stable.

## Conformance Matrix

The design is complete only if its claims are tested as behavior:

| Claim | Test evidence |
|---|---|
| One reply producer at a time | Replay trace with queued invocations shows no second write before the first terminator. |
| Rows stream | A receiver observes a row before `%end`. |
| Batch is a projection | `execute_collect` consumes the public streaming path, not an alternate parser. |
| Cancellation cannot cross-contaminate | Cancel request A, replay trailing A body, then B; B receives only B rows. |
| No hidden unbounded queue | Every inbox/handle constructor has a capacity and overflow test. |
| Slow watchers isolate themselves | Overflowing watcher does not stop a reply or another watcher. |
| Output loss is observable | Pane output overflow emits a gap or terminal closure. |
| Object freshness is honest | Partial event, overflow, or ambiguous reconciliation makes the projection stale. |
| Unsupported operations fail early | Capability mismatch prevents invocation write. |
| Session death wakes all users | EOF/%exit resolves active, pending, subscription, and object handles. |

## Consequence

This architecture is intentionally more disciplined than a blocking command
wrapper with a callback side channel. It moves concurrency, queueing,
cancellation, and lifecycle ownership into one runtime that can prove its
behavior under replay. It makes schemas the single source for known protocol
contracts without requiring a distributed content-addressed registry. It makes
request/response pleasant without allowing it to dictate the transport shape.

The remaining complexity is real: a state machine, bounded queues, a replay
harness, and a catalog that understands codecs. Those are not incidental costs.
They are the minimum explicit machinery needed for a Rust tmux library to serve
both conventional commands and long-lived high-volume control streams correctly.
