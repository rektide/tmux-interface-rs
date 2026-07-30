---
type: Architecture design
title: Streaming control sessions with a catalog and a runtime registry
description: Final synthesis for a tmux control-mode library: an immutable schema catalog describes known operations, while each session owns an actor-like runtime registry that serializes protocol requests, streams rows, routes object-scoped subscriptions, and exposes explicitly fallible cache projections.
resource: /.design/command/stream2-syn.gpt-5-6-terra.md
tags: [architecture, control-mode, streaming, request-response, subscriptions, schema, backpressure]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: stream-runtime
    resource: /.design/command/stream2.glm.md
    title: The session is a registry
    author: ai:glm
  - id: catalog-substrate
    resource: /.design/command/stream2.m3.md
    title: The registry is the substrate
    author: ai:m3
  - id: streaming-shift
    resource: /.design/command/stream.md
    title: Streams, not batches
    author: ai:glm
  - id: transport-source
    resource: /src/control_mode/session.rs
    title: Current synchronous control-mode transport
    author: project
---

# Streaming control sessions with a catalog and a runtime registry

## Decision

Build the next control-mode API around two deliberately separate modules:

1. `SchemaCatalog` is immutable, sans-I/O description data for known tmux
   operations, reply layouts, event layouts, and availability. It resolves a
   caller's typed or dynamic intent to an `Invocation` and a `ReplyPlan`.
2. `SessionRuntime` is private, mutable, and owned by one control-session pump.
   It serializes the one protocol request slot, streams decoded reply rows to a
   `QueryHandle`, owns subscription queues, routes events by object affinity,
   maintains explicitly fallible projections, and terminates all handles on
   session death.

The public surface is handle-centric:

```rust
let mut panes = session.execute(query::ListPanes::all())?;
while let Some(pane) = panes.next().await? {
    render(pane);
}

let mut output = session.watch(PaneOutput::for_pane(pane_id))?;
while let Some(chunk) = output.next().await? {
    consume(chunk.bytes);
}

let pane = session.observe_pane(pane_id)?;
match pane.state() {
    ObjectState::Known(snapshot) => render(snapshot),
    ObjectState::Stale(snapshot) => render_stale(snapshot),
    ObjectState::Unknown => pane.refresh()?,
    ObjectState::Gone => return,
}
```

`execute_collect` remains available as bounded convenience over a query stream;
it is not the transport primitive. Known typed queries and dynamic field
selection both resolve through a schema. A raw-lines operation remains an
explicit escape hatch for unmodeled tmux commands.

This document is intentionally unconstrained by the current API. Nothing has
shipped. It optimizes for a small set of durable invariants rather than source
compatibility.

## Synthesis

The two `stream2` drafts identify different, compatible centers of gravity.
They should not be merged by putting both jobs in one `Registry` type.

| Input | Kept | Changed or rejected | Upside | Cost |
|---|---|---|---|---|
| [`stream2.glm`](/.design/command/stream2.glm.md) | Built-in pump, one query slot, typed handles, per-subscription queues, lifecycle ownership | Its runtime registry is named `SessionRuntime` here; it is not a general schema registry | One owner has all routing and cancellation state | An actor/event-loop boundary is more substantial than a replacement trait |
| [`stream2.glm`](/.design/command/stream2.glm.md) | Schema resolves decoder and codec, not the caller | Keep `execute_raw` only for unregistered commands | Known invocations cannot be paired with the wrong decoder | Custom decoding is intentionally not extensible on the safe path |
| [`stream2.glm`](/.design/command/stream2.glm.md) | Object-scoped subscriptions | Projection is a cache with freshness, not a lossless authoritative model | Useful object handles without pretending event payloads are complete | Consumers that need current truth must refresh |
| [`stream2.m3`](/.design/command/stream2.m3.md) | Schema as common source for format layout, decoder, docs, and generated convenience code | The immutable catalog does not own live subscriptions or transport state | Eliminates format/decoder drift and supports code generation incrementally | Schema must model codecs and error policy, not just Rust fields |
| [`stream2.m3`](/.design/command/stream2.m3.md) | Availability metadata and typed unsupported results | Do not make runtime version negotiation or a distributed CID graph a prerequisite | Honest support errors without a full registry protocol | Build-time and runtime capability remain distinct at first |
| [`stream.md`](/.design/command/stream.md) | Rows, events, and watches are first-class streams; query serialization is protocol-forced | A slow stream never creates an unbounded hidden buffer | The surface matches control mode and terminal output | Every stream needs a visible overflow and cancellation policy |

The key synthesis is a division by lifetime and mutability:

```text
              build-time / shared / immutable
                         |
                         v
                    SchemaCatalog
                 Invocation + ReplyPlan
                         |
                         v
session lifetime / single owner / mutable
                         |
                         v
                   SessionRuntime
          query slot + subscriptions + projections
```

The catalog can be tested and generated without tmux. The runtime can be tested
with a small catalog and a scripted line source. Neither has to know the
implementation details of the other.

## Constraints From The Wire

The architecture starts from protocol facts, not an aspiration to make tmux look
like multiplexed RPC.

| Constraint | Consequence |
|---|---|
| Control mode has positional `%begin ... %end` replies, without a request id | At most one request owns a reply block. `SessionRuntime` has one active request and a FIFO of accepted requests. |
| Body lines already arrive incrementally | A reply plan can decode and deliver a row before `%end`; materializing a `Vec` is optional. |
| Notifications and `%output` may arrive independently of requests | Routing subscriptions cannot live in the request decoder or in one user callback. |
| Tmux can produce output faster than a consumer reads it | No public stream may rely on an unbounded queue. Overflow must be observable and local. |
| Many notification payloads only identify an object or report a broad change | Event folding cannot prove that every cached object field is current. |
| A dropped query cannot stop tmux from sending its current block | Cancellation means stop delivery, then drain the block through its terminator before reusing the slot. |

The current code already has the raw ingredients: `Parser` holds exactly one
`BodySink`, receives body lines incrementally, and dispatches unsolicited data
separately. The batching boundary is in `ControlSession::execute`, which waits
for a completed erased reply. See [`parser.rs`](/src/control_mode/parser.rs) and
[`session.rs`](/src/control_mode/session.rs).

## Target Architecture

```mermaid
flowchart TB
    User[Caller] --> Intent[Typed query, dynamic schema, or subscription]
    Intent --> Catalog[SchemaCatalog]
    Catalog --> Plan[Invocation and ReplyPlan]
    Plan --> Inbox[Session command inbox]
    Reader[tmux stdout reader] --> Wire[Bounded wire inbox]
    Inbox --> Runtime[SessionRuntime event loop]
    Wire --> Runtime
    Runtime --> Writer[tmux stdin]
    Writer --> Tmux[tmux -C]
    Runtime --> Query[QueryHandle Row stream]
    Runtime --> Sub[SubscriptionHandle Event stream]
    Runtime --> Projection[ProjectionStore]
    Projection --> Object[Pane/Window/Session handle]
```

### 1. Schema catalog

`SchemaCatalog` is the source of truth for library-known protocol knowledge. It
is immutable after construction, `Send + Sync`, cheap to share, and contains no
process, thread, channel, or current-session state.

Its minimum useful declarations are:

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

`RowLayout` is more than a list of fields. It declares the generated `-F`
format order, separator and quoting strategy, conversion rules, optionality, and
the response type or dynamic-row accessors. `CodecSpec` names the actual wire
shape: q/shlex fields, tab-delimited fields, a single buffer, default output, or
a bespoke decoder. `MalformedRowPolicy` prevents a generator from accidentally
changing a command that currently skips malformed lines into one that fails the
whole stream.

The catalog resolves the following without exposing a decoder-selection API:

```rust
pub trait QueryIntent {
    type Row: Send + 'static;

    fn resolve(&self, catalog: &SchemaCatalog, capabilities: &Capabilities)
        -> Result<ResolvedQuery<Self::Row>, Unsupported>;
}

pub struct ResolvedQuery<Row> {
    invocation: Invocation,
    reply_plan: ReplyPlan<Row>,
}
```

`ReplyPlan<Row>` is an internal producer factory. A fresh producer is created
for every execution and owned by the runtime's active request. It is not a
caller-supplied `dyn Decoder`, which makes the invalid invocation/decoder pairing
unrepresentable for registered operations.

#### Availability

Availability starts conservatively:

1. Each catalog entry declares the tmux versions and feature conditions it
   needs.
2. The crate build determines the maximum catalog it contains. A runtime cannot
   safely expose typed support for an entry that was compiled out.
3. Session attach obtains a version/capability snapshot through a small,
   separately tested probe. Resolution returns `Unsupported`, not a parser
   failure, when the snapshot does not satisfy an entry.

This retains the useful typed error proposed in `stream2.m3` without committing
the project to a universal runtime registry or replacing the existing feature
lattice before a probe proves its value. A future catalog digest can identify a
schema snapshot for diagnostics and reproducible generation. Content-addressed
distribution, registry synchronization, and catalog subscriptions are not
needed to make streams correct, so they are deliberately deferred.

### 2. Session runtime

`SessionRuntime` is a private actor-like state machine. One pump event loop owns
all mutation. Public `ControlSession` clones submit commands to it; handles own
only their receiver and a cancellation token.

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
```

`Draining` is essential. Dropping a query handle does not turn the state into
`Idle`: tmux still owns the positional block until `%end` or `%error`. The
runtime retires delivery, discards remaining rows, and starts the next queued
request only after framing closes the block. This corrects the tempting but
incorrect interpretation that dropping a stream immediately frees the protocol
slot.

The event loop receives two kinds of work:

1. Parsed wire lines from the control-mode reader.
2. API messages: resolved query requests, subscription changes, handle
   cancellations, and shutdown.

It performs a bounded, fair receive across both. API requests must not be
starved by sustained output, and incoming lines must not be ignored while a
caller creates subscriptions. The implementation may use a runtime-neutral
channel/select primitive; this is an internal choice, not a Tokio commitment.

### 3. Framing and routing

Keep a small sans-I/O framing parser. Its job is deliberately narrow:

```rust
enum WireItem<'a> {
    Begin,
    Body(&'a str),
    End,
    Error(&'a str),
    Event(RawEvent<'a>),
    Exit(Option<&'a str>),
    Unknown(&'a str),
}
```

Framing decides whether a line belongs to the active reply block or is an
unsolicited event. `SessionRuntime` owns the active `ReplyProducer`, invokes it
for `Body`, and routes its outcomes. This keeps the existing parser's valuable
single-pass property while moving reply ownership out of the public `Command`
trait.

Known event parsers produce typed events plus affinity keys such as `PaneId`,
`WindowId`, or `SessionId`. Events without reliable identity remain global; the
design does not invent affinity by guessing from payload text.

### 4. Query streams

The request API accepts intent and returns as soon as the runtime accepts the
request into its bounded pending queue. The returned `QueryHandle<Row>` yields
rows while its request is active.

```rust
pub struct QueryHandle<Row> {
    receiver: Receiver<Result<Row, QueryError>>,
    cancel: CancelRequest,
}

impl ControlSession {
    pub fn execute<Q: QueryIntent>(&self, query: Q)
        -> Result<QueryHandle<Q::Row>, SubmitError>;

    pub fn execute_collect<Q: QueryIntent>(&self, query: Q, limit: CollectLimit)
        -> Result<Vec<Q::Row>, QueryError>;
}
```

The precise async trait is intentionally postponed. A handle can offer blocking
iteration first and integrate `futures_core::Stream` behind an optional feature
later, without changing routing or ownership. What is architectural is that
rows are available before `%end` and terminal conditions are values, not that a
specific executor is required.

`QueryHandle` is single-consumer and non-cloneable. It has exactly one of these
terminal outcomes:

| Condition | Terminal result |
|---|---|
| `%end` after valid rows | normal end |
| `%error` | `QueryError::Tmux` |
| decoder rejects a row | `QueryError::Decode` and drain to block end |
| consumer drops handle | no further delivery; runtime drains to block end |
| handle queue reaches capacity | `QueryError::ConsumerTooSlow` and drain to block end |
| EOF or `%exit` | `QueryError::SessionClosed` |
| block framing ends unexpectedly | `QueryError::Incomplete` |

The bounded query queue is intentional. The only alternatives are blocking the
pump globally or retaining an unbounded hidden reply buffer. Both are worse.
The default is fail-loud: a consumer that cannot read a finite reply promptly
gets a terminal error, and the next request proceeds after drain. `collect`
also takes a row/byte bound so batch convenience cannot make allocation
unbounded by accident.

### 5. Subscription streams

Subscriptions are independent of the single request slot. A subscription
contains an event-kind predicate, an optional typed object affinity, and an
overflow policy appropriate for its data.

```rust
pub struct SubscriptionSpec<E> {
    kinds: EventKinds,
    affinity: Option<ObjectId>,
    overflow: OverflowPolicy,
    decode: EventPlan<E>,
}

pub enum OverflowPolicy {
    Close,
    Latest,
    ReportGap,
}
```

The safe defaults differ by event family:

| Stream family | Default | Reason |
|---|---|---|
| Lifecycle, layout, and state-invalidating events | `Close` | Losing one can make a derived view wrong; force the consumer to resubscribe or refresh. |
| Pane output | `ReportGap` | Bytes may be high-volume. Dropping is possible only when the consumer receives a typed `OutputGap`, never silently. |
| Idempotent current-value telemetry | `Latest` | Recency is useful and intermediate values are explicitly disposable. |

There is no `Block` default. Blocking an individual delivery would block the
single pump and therefore delay reply framing and every other subscription. A
future explicit lossless output sink may use a dedicated worker and bounded disk
spool with quota, but it must state its storage and failure semantics. It is not
an in-memory queue hidden behind `watch_output`.

Dropping `SubscriptionHandle` removes its entry from `SubscriptionTable` on the
runtime event loop. A queued event is permitted to be discarded after removal;
no event is delivered after the cancellation has been processed. The handle's
drop is local cancellation, not a promise that tmux has an unsubscribe command
for every notification source.

Output production deserves a separate controller. `OutputDemand` reference
counts active output subscriptions and changes tmux's `no-output` setting only
at a serialized control boundary. A watch becomes live only after that control
operation completes. This gives its starting point a defined meaning and avoids
the current session-wide, construction-time `Interest::output` switch.

### 6. Projections and object handles

`PaneHandle`, `WindowHandle`, and `SessionHandle` are useful, but their state
must tell the truth about what the transport can establish. They are projection
handles, not distributed-consistency handles.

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

`ProjectionStore` applies only event effects that are semantically justified:

| Event information | Projection effect |
|---|---|
| Event supplies a complete replacement field | Apply that field. |
| Event says an object was removed | Mark it `Gone`. |
| Event identifies an object but lacks fields | Mark cached snapshot `Stale`. |
| Global invalidation such as sessions changed | Mark the affected collection stale. |
| Unknown event | Preserve known data, mark relevant scope stale when safe to identify. |

`observe_pane` creates a filtered event subscription before it submits a refresh
query. While the refresh is in flight, it buffers matching deltas in the
subscription's bounded queue. After the snapshot returns, it applies only the
deltas observed after the subscription activation boundary. Even this is not a
linearizable snapshot: tmux events do not carry a revision that can be compared
with a query result. Therefore a buffer overflow, unknown event, session restart,
or ambiguous ordering yields `Stale`, not a false claim of freshness.

This is a purposeful correction to the proposed "lossless authoritative object
map." The current event vocabulary includes minimal payloads such as an object
id or broad change notification. A cache that labels uncertainty is more useful
than a model that silently invents certainty.

## Public API Shape

The exact crate paths are flexible. The dependency direction is not.

```text
control_mode/
  protocol/       Invocation, encoder, framing, raw event parsing
  schema/         SchemaCatalog, layouts, availability, generated specs
  runtime/        SessionRuntime, queues, lifecycle, routing
  query/          typed query intents and dynamic schema selection
  subscription/   event specs, filters, handles, overflow events
  object/         ids, snapshots, projections, object handles
```

`protocol` knows no query type. `schema` knows no process or channels.
`runtime` depends on both and owns the mutable state. `query`, `subscription`,
and `object` are consumer-facing facades over catalog resolution and runtime
submission.

The central methods should read as intent, not as parser assembly:

```rust
session.execute(ListPanes::in_window(window_id))?;
session.execute(DynamicQuery::panes(fields))?;
session.execute_raw(Invocation::new("display-message", words))?;
session.subscribe(WindowLayout::for_window(window_id))?;
session.watch_output(pane_id)?;
session.observe_pane(pane_id)?;
```

`execute_raw` yields a `QueryHandle<RawLine>`. It does not accept a custom row
decoder. An application wanting a proprietary line interpretation consumes raw
lines itself. When the library later gains a schema, the application can move to
the typed query rather than maintaining a parallel unsafe decoder extension
point.

## Invariants

The runtime must have tests that demonstrate these properties rather than merely
types that suggest them.

| Invariant | Enforcement |
|---|---|
| No more than one reply block has a producer | `ActiveRequest` has one active variant; the writer starts a pending request only after framing closes the prior block. |
| Registered operation and decoder agree | Catalog creates both invocation layout and reply plan from one `ReplySpec`. |
| A cancelled or overfull query does not leak rows into another query | Its active state becomes `Draining`; a new request cannot become active until `%end`/`%error`. |
| A dead session leaves no waiting handle | Lifecycle transition sends one terminal session error to active, pending, and subscribed receivers. |
| A slow subscriber does not stall reply routing | Per-subscription bounded queues never synchronously wait for a reader. |
| Delivery loss is observable | Every drop policy produces closure, gap, or replacement semantics declared by the stream type. |
| Cached object state never claims unsupported certainty | Incomplete or ambiguous event information changes `Known` to `Stale` or `Unknown`. |
| Unknown wire input does not corrupt routing | Framing remains synchronized; unrecognized non-block lines are recorded/ignored by declared diagnostics policy. |

Do not claim one more invariant: the library cannot reliably label an arbitrary
notification as caused by a particular request. Control mode gives neither a
request id nor a causality token. The runtime may attach a local monotonic
sequence to observations for logging, but it must not present that sequence as
server-proven causation.

## Backpressure And Ingress

The existing unbounded reader-to-pump channel is a memory-risk. Replacing it
with a bounded channel changes the failure mode and must be explicit.

1. The reader-to-runtime wire inbox is bounded. When full, the reader stops
   reading stdout, applying OS-pipe backpressure rather than allocating without
   bound.
2. The API inbox is independently bounded so callers receive `SubmitError::Busy`
   instead of accumulating an unlimited request queue.
3. The runtime gives wire progress priority sufficient to preserve framing, but
   services API cancellation and subscription changes fairly between wire
   batches.
4. Per-handle queues are bounded and use the policies above. They are the final
   fan-out boundary.

This does not make terminal output magically lossless. It chooses bounded
memory and documented local degradation over a process that eventually fails
from an unbounded allocation. A test fixture should produce sustained `%output`
while a query, a fast watcher, and a deliberately slow watcher coexist.

## Delivery Plan

The work should proceed in vertical slices. No generated catalog or object model
is required to prove the transport core.

### Slice 1: protocol and streaming reply slot

Introduce `Invocation` and a tested control-line encoder, separate framing from
the public command trait, and replace the completed-reply channel with a bounded
row channel. Implement one simple query with a hand-written `ReplyPlan`.

Acceptance:

- A test observes its first decoded row before `%end`.
- Two submitted queries execute in FIFO order, never concurrently on the wire.
- Dropping the first handle drains its block and the second receives only its own
  rows.
- EOF and `%error` end the handle with typed errors.

### Slice 2: subscription table and output demand

Replace `Interest` plus one `Handler` with subscription registration and
per-handle bounded queues. Implement pane-output affinity and lifecycle events.

Acceptance:

- Two pane watchers and one query coexist.
- Dropping one watcher does not affect the other.
- A slow watcher receives a typed gap or closure according to its policy.
- Output enable/disable transitions are serialized and tested against a mock.

### Slice 3: catalog-backed schemas

Add `SchemaCatalog` and model one row type, preferably panes. Generate the `-F`
layout and decoder from one `ReplySpec`; preserve codec-specific behavior in the
spec. Make typed `ListPanes` and dynamic selected pane fields resolve through it.

Acceptance:

- Adding, reordering, or removing a field cannot produce a format string whose
  decoder reads a different order.
- A runtime capability mismatch produces `Unsupported` before a command is
  written.
- Existing malformed-row behavior is explicitly preserved or deliberately
  changed with tests.

### Slice 4: projection handles

Add `PaneHandle` with `Unknown`, `Known`, `Stale`, and `Gone`, then a targeted
refresh plus event buffering. Start with invalidation before partial field
patching.

Acceptance:

- A close event ends the object event stream and marks its state `Gone`.
- A broad or incomplete event marks affected cached state `Stale`.
- An overflow during snapshot reconciliation produces `Stale`, not `Known`.

### Slice 5: generation and availability expansion

Only after one complete schema path is stable, expand catalog declarations,
generate convenience types/docs where this removes duplicated maintenance, and
add the version probe. A reproducible catalog digest is useful at this point.

Acceptance:

- Generation is checked in CI or the generated output is not committed.
- The authored spec is visibly the single source for format, decoding, and docs.
- Capability probing is covered by real-version and mock fixtures.

## Alternatives As ADRs

### ADR-1: One mutable registry for catalog and session state

**Status:** rejected.

**Context:** `stream2.m3` uses `Registry` for a shareable schema graph;
`stream2.glm` uses it for the session's in-flight request, subscriptions, object
map, and lifecycle.

**Decision:** Use `SchemaCatalog` for immutable description data and
`SessionRuntime` for session-local mutable routing state.

**Why:** They have opposite lifetimes, synchronization needs, failure modes, and
test harnesses. A catalog should not need a running tmux. A session runtime
should not expose graph identities or code-generation concerns.

**Upsides:** Clear ownership, a sans-I/O catalog, smaller runtime API, and no
confusion over whether `subscribe` means schema updates or pane output.

**Downsides:** Two concepts must be learned, and catalog resolution crosses a
module boundary when submitting a request.

### ADR-2: Caller-selectable decoder composition

**Status:** rejected for registered operations; retained only as raw-line
consumption.

**Context:** A factored `execute(invocation, decoder)` API is flexible and
appears streaming-friendly.

**Decision:** Registered query intent resolves to an internal `ReplyPlan`; raw
operations expose lines rather than accepting a custom decoder.

**Why:** The format/codec/decoder triple is a protocol contract. Exposing two
independent caller choices recreates the invalid pairing that schemas eliminate.

**Upsides:** Typed queries cannot silently decode the wrong row layout. The
catalog becomes a meaningful source of protocol knowledge.

**Downsides:** Downstream crates cannot plug a custom typed decoder into a known
operation. They must use raw lines or propose a catalog entry.

### ADR-3: Content-addressed, subscribable global schema registry

**Status:** deferred.

**Context:** `stream2.m3` proposes canonical CBOR, CIDs, live registry updates,
and cross-language synchronization as the substrate.

**Decision:** Give catalog snapshots a reproducible digest when generation needs
it, but do not make CIDs, remote distribution, or catalog subscriptions part of
the runtime architecture.

**Why:** The primary problem is a correct streaming tmux session. Tmux version
does not mutate meaningfully within a live child process; it ends and a new
session starts. A mutable global schema protocol adds dependencies and security
questions without solving reply routing or backpressure.

**Upsides:** A much smaller first implementation and fewer irreversible format
choices. Future code generation still has a stable input digest.

**Downsides:** Cross-language catalog distribution and external tooling need a
later format decision.

### ADR-4: Authoritative, lossless live object map

**Status:** rejected.

**Context:** A map folded from snapshots and events promises object handles with
immediate current state.

**Decision:** Maintain a projection cache with explicit `Unknown`, `Known`,
`Stale`, and `Gone` states; refresh when truth matters.

**Why:** Several control-mode notifications are partial invalidations, and no
shared server revision lets the client prove a snapshot and event sequence form
a linearizable state. Keeping an unbounded internal event history to simulate
losslessness only moves the memory risk.

**Upsides:** The API is honest, bounded, and still ergonomic for controllers and
UIs that tolerate a refresh.

**Downsides:** Consumers cannot assume an object handle is a perfect replica.
Some operations need an explicit refresh before acting.

### ADR-5: Require an async runtime

**Status:** rejected.

**Context:** Rows and output are naturally asynchronous; a Tokio-only API would
be straightforward.

**Decision:** Make the internal pump concurrent and handles stream-shaped, but
do not require a particular async runtime. Provide a blocking consumer path;
add an optional `Stream` adapter once the core ownership rules are proven.

**Why:** Runtime selection is an integration concern, whereas bounded routing,
terminal errors, and cancellation safety are architectural concerns.

**Upsides:** The crate works in existing synchronous applications and remains
adaptable to Tokio, async-std, or other executors.

**Downsides:** The initial handle API is less idiomatic for any one async
ecosystem and may need adapters.

### ADR-6: Claim request-to-event causal correlation

**Status:** rejected.

**Context:** It is attractive to attach a local request epoch to later events
and call the result causal correlation.

**Decision:** Use local request IDs and observation sequences for diagnostics
only. Do not surface a correctness claim that an event was caused by a request.

**Why:** Tmux does not attach a request id, revision, or causal token to its
notifications. Local ordering cannot distinguish an event caused by this client,
another client, or a prior server transition.

**Upsides:** No false transactional guarantee leaks into controller code.

**Downsides:** Clients that need causal certainty need a tmux capability that
does not currently exist, or must validate through a subsequent query.

## Consequences

This design makes the core library a stream-capable control system rather than a
blocking command wrapper. It preserves the protocol's required serialization
while allowing a query's rows, unrelated notifications, and multiple object
watches to make progress together. It gives dynamic callers a safe schema path
without sacrificing raw access. It creates a credible route to code generation
and better version diagnostics without turning a first transport rewrite into a
distributed catalog project.

The costs are explicit: the runtime is an actor-like module, every delivery path
has an overflow contract, object state is honestly fallible, and no API can
promise causality that tmux does not send. Those costs are the architecture's
value: they are the previously hidden conditions under which an advanced,
stream-capable tmux Rust library remains correct under load and cancellation.
