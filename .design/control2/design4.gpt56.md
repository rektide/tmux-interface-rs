---
type: Design act (round 4 - state ownership)
title: "control2 design4 - small state holders around a narrow protocol core"
description: A fourth control2 design act that preserves FIFO demux, real pipelining, dual admission bounds, the decoupled writer, Bytes-backed transport, and sync/async consumer parity while replacing the accumulating RuntimeCore with state holders sized by invariant and lifetime. Only framing and the request ledger remain transactionally coupled. Mailboxes, completion, cancellation, session gating, output demand, capabilities, subscriptions, and projections become peer systems with explicit effects. Driver-owned buffers, queues, Bytes, locks, condvars, and wakers stay outside the sans-IO cores.
resource: /.design/control2/design4.gpt56.md
tags: [design, design4, control-mode, sans-io, state-ownership, deep-modules, mailboxes, projections, pipelining]
status: draft
generated: { by: ai:gpt-5-6, at: 2026-08-16T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-11-16
sources:
  - id: design3
    resource: /.design/control2/design3.glm52.md
    title: "control2 design3 - Bytes as the unified wire type"
    author: ai:glm-5-2
  - id: design2
    resource: /.design/control2/design2.glm52.md
    title: "control2 design2 - a pipelined interface-control runtime"
    author: ai:glm-5-2
  - id: syn0-ds4f
    resource: /.design/control2/design-syn0.ds4f.md
    title: "control2 synthesis - the demux-capable runtime, proven sync-first"
    author: ai:deepseek-v4-flash
  - id: act-m3
    resource: /.design/control2/design.m3.md
    title: "The sans-IO, command-number-demux foundation"
    author: ai:m3
  - id: orientation
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land - where the control-mode design stands"
    author: ai:glm-5-2
  - id: protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol"
    author: ai:glm-5-2
---

# control2 design4 - small state holders around a narrow protocol core

## 0. Assessment

The control2 work has converged on the important behavior:

- strict `OutsideBlock` / `InBlock` framing;
- FIFO reply ownership, with the tmux command number pairing begin and end;
- separate accepted-request and on-wire bounds;
- cancellation by local retirement plus wire drain-and-discard;
- a decoupled writer at real pipeline depth;
- sync and async consumers over the same delivery semantics;
- bounded queues and byte budgets;
- attach as an ordinary management sequence and capability barrier;
- client-local output demand as an acknowledged state machine;
- honest projections and replay-driven falsification;
- driver-owned `Bytes`, with the parser borrowing `&str` from them.

Drafts 2 and 3 are therefore directionally right. The remaining problem is
not missing behavior. It is **where mutable state lives**.

The illustrative `RuntimeCore` has accumulated framing, request admission,
wire accounting, outbound buffering, attach lifecycle, output demand,
capabilities, subscriptions, and projections. Earlier acts sometimes also
place mailbox lookup and decoding there. These states have different:

- lifetimes;
- mutation authorities;
- consistency boundaries;
- failure policies;
- test traces;
- scaling dimensions.

Keeping them in one struct does not make their cross-system invariants
atomic. It only makes the dependencies implicit. It also weakens the
sans-IO split: transport buffers and writer queues creep into the core,
while synchronization details creep into the mailbox state.

This act makes a narrower selection:

> A state holder should own one coherent invariant over one lifetime. Couple
> two holders only when one input must update them transactionally. Compose
> the rest with typed effects in the driver.

The result is not a flat collection of tiny types. It is a small set of deep
modules, each with a reason to exist.

## 1. What design4 preserves and corrects

### 1.1 Preserved without reopening

Design4 accepts the current behavioral posture:

| decision | selection |
|---|---|
| reply routing | FIFO submission order; command number verifies block pairing |
| defaults | `max_wire = 8`, `max_accepted = 32`, configurable |
| topology | reader, core driver, and decoupled writer |
| consumer surfaces | sync and async are co-equal adapters |
| cancellation | remove before dispatch; discard after dispatch; retain completion |
| attach | management requests through the ordinary ledger; `Live` is a barrier |
| buffers | driver owns `Bytes`; cores borrow validated lines |
| output | lazy octal decode; bounded delivery |
| verification | replay traces plus adversarial wake and backpressure tests |

### 1.2 Corrections to the latest sketches

1. **There is one reply block at a time.** Tmux accepts many commands but
   emits serial blocks per client. The framer needs one active command
   number; the ledger needs one active request owner plus queued dispatched
   requests. A map keyed by predicted numbers is unnecessary.
2. **`RuntimeCore` does not own `Bytes` or an outbound queue.** A pure core
   emits `Dispatch(RequestId)`. The driver resolves that ID to driver-owned
   encoded bytes and places them in the bounded writer queue.
3. **A line may cause several effects.** A terminator can complete a
   request, release budgets, wake a receipt, and make the next queued request
   dispatchable. The core invokes a scoped effect visitor rather than
   pretending every transition returns one `CoreAction` or returning borrows
   that can outlive the driver step.
4. **Typed heterogeneous mailboxes cannot live in a generic runtime core.**
   The driver-side request registry owns route targets and decoders. The
   protocol ledger knows `RequestId`, `BodyMode`, budgets, and lifecycle,
   not `MailboxCore<T>`.
5. **A notifier is not mailbox domain state.** Queue, terminal, and cancel
   transitions are pure. Mutexes, condvars, and wakers belong to the
   consumer adapter that safely exposes those transitions across threads.
6. **Projection state is not protocol-ledger state.** It is keyed by domain
   object, survives individual requests, and combines replies with
   notifications under its own freshness rules. It is a peer system.

## 2. The state map

```mermaid
flowchart LR
    Reader[Reader driver\nBytesMut and Bytes] -->|borrowed line| Protocol[ProtocolCore]
    Api[API inbox] -->|submit/cancel| Protocol
    Protocol -->|Dispatch RequestId| Commands[CommandStore]
    Commands --> WriterQ[Bounded writer queue]
    WriterQ --> Writer[Writer driver]

    Protocol -->|RouteBody/Complete| Registry[RequestRegistry]
    Registry --> Cell[RequestCell T]
    Cell --> Consumer[Sync or async adapter]

    Protocol -->|OutsideLine| Events[Notification router]
    Events --> Subs[SubscriptionIndex]
    Events --> Projections[Projection stores]
    Registry -->|complete snapshot| Projections

    Gate[SessionGate] -->|management submit| Protocol
    Demand[OutputDemand] -->|management submit| Protocol
    Caps[CapabilityCollector] --> Gate
```

The diagram has three kinds of thing:

- **Sans-IO state machines:** `ProtocolCore`, `SessionGate`,
  `OutputDemand`, `CapabilityCollector`, `SubscriptionIndex`, and each
  `ProjectionStore`.
- **Shared request state:** `RequestCell<T>`, wrapped by a synchronization
  adapter but transition-tested without one.
- **Driver resources:** buffers, channels, encoded commands, writer queue,
  decoder registry, locks, condvars, and wakers.

### 2.1 State-holder inventory

| holder | lifetime | sole invariant | mutator |
|---|---|---|---|
| `FramingCore` | connection | lines form strict, non-nested, number-paired blocks | protocol driver |
| `RequestLedger` | connection | accepted and wire credits correspond exactly to request lifecycle | protocol driver |
| `ProtocolCore` | connection | framing owner and ledger owner advance atomically | protocol driver |
| `SessionGate` | attach epoch | application admission opens only after startup and capability barriers | protocol driver via effects |
| `OutputDemand` | connection | local enable/disable demand follows acknowledged transitions | protocol driver via effects |
| `CapabilityCollector` | attach epoch | observations publish one immutable capability snapshot | protocol driver |
| `SubscriptionIndex` | connection | each outside-block event reaches exactly its matching live subscribers | protocol driver/API messages |
| `ProjectionStore<K, V>` | domain lifetime | only complete, untainted evidence publishes `Known` | projection applier |
| `RequestCell<T>` | one request | bounded data, one terminal, monotonic cancel | driver and one consumer through adapter |
| `CommandStore` | accepted request | encoded bytes exist until dispatch or pre-dispatch retirement | driver |
| `RequestRegistry` | accepted/wire request | operation plan, route, request cell, and optional projection refresh exist through cleanup | driver |
| reader/writer queues | transport | byte-bounded ownership transfer | their respective drivers |

`ProtocolCore` is the only deliberate composition of two mutable holders.
Framing and ledger ownership must move together: accepting `%begin` without
binding the FIFO head, or accepting `%end` without retiring that same owner,
would corrupt routing. Its children are not independently mutable through
the public interface.

Everything else communicates by effects. This keeps failures local and
makes dependencies visible.

## 3. The narrow protocol core

```rust
pub struct ProtocolCore {
    framing: FramingCore,
    ledger: RequestLedger,
}

pub struct RequestLedger {
    accepted: PermitAccount,
    wire: PermitAccount,
    waiting: VecDeque<RequestId>,
    dispatched: VecDeque<WireRequest>,
    active: Option<ActiveRequest>,
}

pub struct WireRequest {
    id: RequestId,
    body_mode: BodyMode,
    body_bytes: usize,
    delivery: DeliveryState,
}

pub enum DeliveryState {
    Deliver,
    Discard(DiscardReason),
}
```

The ledger does not contain command bytes, schemas, decoders, mailbox
objects, notifications, projections, lifecycle, or output-demand state.

### 3.1 Interface

```rust
impl ProtocolCore {
    pub fn submit(
        &mut self,
        request: RequestMeta,
        visitor: &mut impl EffectVisitor,
    ) -> Result<(), SubmitError>;

    pub fn cancel(
        &mut self,
        request: RequestId,
        visitor: &mut impl EffectVisitor,
    );

    pub fn retire_delivery(
        &mut self,
        request: RequestId,
        reason: DiscardReason,
        visitor: &mut impl EffectVisitor,
    );

    pub fn push_line<'line>(
        &mut self,
        line: &'line str,
        visitor: &mut impl EffectVisitor,
    ) -> Result<(), ProtocolError>;

    pub fn transport_closed(
        &mut self,
        cause: CloseCause,
        visitor: &mut impl EffectVisitor,
    );
}

pub trait EffectVisitor {
    fn visit<'effect>(&mut self, effect: ProtocolEffect<'effect>);
}

pub enum ProtocolEffect<'a> {
    Dispatch(RequestId),
    RouteBody { request: RequestId, line: &'a str },
    Complete { request: RequestId, terminal: TerminalRecord },
    RetireLocal { request: RequestId },
    CancelAcknowledged { request: RequestId },
    OutsideLine(&'a str),
    Diagnostic(ProtocolDiagnostic),
    Close(CloseCause),
}
```

The visitor is called synchronously before `push_line` returns. Its
higher-ranked method may copy data into an owned test record, but it cannot
store `ProtocolEffect<'effect>` itself. This makes multiplicity honest,
forces borrowed lines to be consumed within the driver step, and does not
force allocation into the core.

### 3.2 Ledger lifecycle

```text
accepted/waiting --dispatch--> dispatched --%begin--> active --terminal--> complete
       |                              |                   |
       +--cancel: remove--------------+--cancel: discard--+--cancel: discard
```

- Admission acquires one accepted credit and inserts `waiting`.
- Dispatch acquires one wire credit, moves the request to `dispatched`, and
  emits `Dispatch(id)`.
- `%begin` binds the head of `dispatched` to `active` and records tmux's
  command number in `FramingCore`.
- Body routes to the active request or is discarded there.
- `%end`/`%error` must pair with the active command number. Completion
  releases wire credit and, if still held, accepted credit.
- Cancel before dispatch removes the waiting entry, releases accepted
  credit, and emits `CancelAcknowledged`, `Complete(Cancelled)`, and
  `RetireLocal` without writing. There is no future wire terminal to complete
  it.
- Cancel after dispatch changes delivery to discard and releases accepted
  credit, then emits `CancelAcknowledged`; the wire entry remains until its
  terminator. Its eventual completion preserves the cancellation reason.
- Delivery retirement caused by `ConsumerTooSlow`, response limits, or a
  fail-on-malformed-row policy uses `retire_delivery(id, reason)`, not
  `cancel`. It releases accepted credit once, preserves that local terminal,
  switches the wire entry to discard, and treats the later wire terminator as
  cleanup rather than a second completion.

This is the dual-permit model without pretending permits are independent
objects scattered across mailbox and runtime state.

## 4. Per-request state is a small aggregate

The prior mailbox combines four concerns because they share a request ID,
not because they share an invariant. Design4 keeps one allocation and one
outer handle while naming the facets inside it.

```rust
pub struct RequestCore<T> {
    delivery: DeliveryQueue<T>,
    completion: CompletionState,
    cancel: CancelState,
}

pub struct DeliveryQueue<T> {
    items: VecDeque<T>,
    used_bytes: usize,
    limits: MailboxLimits,
}

pub enum CompletionState {
    Open,
    Complete(TerminalRecord),
}

pub enum CancelState {
    None,
    Requested,
    Acknowledged,
}
```

`RequestCore<T>` is sans-IO. Its operations return transitions such as
`BecameReadable`, `CancelBecameRequested`, and `Completed`; they do not wake,
park, send, or schedule anything.

### 4.1 The synchronized adapter

```rust
pub struct RequestCell<T> {
    core: Mutex<RequestCore<T>>,
    readiness: Readiness,
    cancel_requested: AtomicBool,
    driver_wake: DriverWake,
}

pub enum Readiness {
    Sync(Condvar),
    Async(AtomicWaker),
}
```

This type is deliberately **not** called a sans-IO core. It is the adapter
that makes the pure transitions usable across threads. The readiness arm is
chosen when the consumer adapter is created. Receiving concurrently through
both sync and async surfaces on one request is unsupported; the 2x2 promise
means either consumer style works with either runtime driver style, not that
one queue has two simultaneous consumers.

The lost-wakeup contract remains:

1. consumer locks `core`, checks delivery/completion, registers or prepares
   its waiter under the same synchronization protocol, rechecks, then waits;
2. producer locks `core`, applies the transition, and makes readiness
   observable before releasing the synchronization edge;
3. the async adapter replaces the registered waker on every pending poll;
4. the atomic cancel flag remains the liveness path when the API inbox is
   saturated; setting it also invokes the non-queueing `DriverWake` (thread
   unpark or runtime-neutral waker). On every wake, before every dispatch,
   and before routing a body line, the driver scans live request flags and
   calls `ProtocolCore::cancel`. Thus a command with no body still makes
   cancellation progress. The structured cancel message is only an
   optimization.

`CancelState::Acknowledged` means the driver has transferred the request to
the ledger's discard/retired state, not that tmux has reached the wire
terminator. `ProtocolEffect::CancelAcknowledged` owns that transition;
`CompletionState` separately records final completion.

### 4.2 Completion retention without immortal mailboxes

"Terminal survives handle drop" needs an ownership statement. Design4 splits
the user-facing value into:

```rust
pub struct RequestStream<T> { /* delivery + cancel-on-drop */ }
pub struct CompletionReceipt { /* cloneable view of completion */ }
```

Dropping `RequestStream<T>` requests cancellation. A retained
`CompletionReceipt` can still observe the eventual terminal. If the caller
retains neither, the runtime may free the request cell after wire completion;
there is no global tombstone leak. `submit` returns both, and `execute`
retains them internally until collect completes.

### 4.3 Projection refresh state is not the delivery queue

A request whose operation can publish a complete projection receives a
driver-owned `ProjectionRefresh` in `RequestRegistry`. Decoded rows feed this
accumulator independently of the consumer's delivery queue. Consumer reads
therefore cannot consume the evidence needed at terminal. Cancellation,
malformed rows, reply overflow, or delivery retirement taints the refresh;
only an untainted complete accumulator is offered to `ProjectionStore`.

## 5. Peer state machines

### 5.1 Session gate

`SessionGate` owns only attach progress:

```text
Spawned -> StartupBlock -> Probing -> EstablishingBaseline -> Live -> Dead
```

It receives request-completion effects for management request IDs and emits
new management submissions or `PublishCapabilities`. Application admission
checks the gate before entering `ProtocolCore`; the ledger does not know why
a request is management or application work.

Before stdout reading begins, bootstrap installs a reserved startup
`RequestId` as an already-dispatched ordinary ledger entry and registers its
route to `SessionGate`. The implicit startup `%begin..%end` therefore follows
the same FIFO and number-pairing rules as every later management request; an
empty-ledger startup block is never special-cased in framing.

### 5.2 Capability state

`CapabilityCollector` is mutable only during attach. It publishes an
immutable `CapabilitySnapshot` at the barrier. The snapshot is a sibling of
the immutable catalog, not a field mutated inside it. Availability is
resolved into an `OperationPlan` before protocol submission.

### 5.3 Output demand

`OutputDemand` owns demand count plus command acknowledgements:

```text
Disabled -> Enabling -> Enabled -> Disabling -> Disabled
                  \-> Cancelling -----------/
```

It emits ordinary management requests and consumes their completion by
`RequestId`. The protocol ledger does not contain output policy. The
notification router may report `%pause`, `%continue`, and output gaps to it,
but output bytes route directly to subscriptions.

### 5.4 Notifications and subscriptions

Reply routing and notification routing remain separate as the protocol
requires. `ProtocolEffect::OutsideLine` goes to a notification decoder, then
to `SubscriptionIndex`. The index owns scope matching and subscriber
lifetimes; each subscriber uses the same bounded request-cell mechanism or a
specialized bounded event cell.

The first scope algebra remains `Object | Collection | Global`. Collection
is implemented only when a concrete consumer requires it; the index's API
does not prevent adding it.

An output subscription owns an `OutputDemandLease`. Registration first
acquires the lease, then commits the subscriber; failure rolls both back.
Removing or dropping the subscriber releases the lease. This driver-level
transaction keeps `SubscriptionIndex` and `OutputDemand` separate while
making "live output subscriber implies acquired local output demand" an
explicit invariant.

### 5.5 Projections

Projection state is partitioned by domain rather than stored as one session
field:

```rust
pub struct ProjectionStore<K, V> {
    objects: HashMap<K, ObjectState<V>>,
    refreshes: HashMap<RefreshId, RefreshFence<K>>,
}
```

A projection applier consumes two typed inputs:

- `SnapshotObserved { operation, completeness, rows, fence }`;
- `EventObserved { event, scope, effect, ordering }`.

Only a `Complete` untainted snapshot publishes `Known`; events during a
refresh taint its fence to `Stale`. Pane, window, and session stores may be
separate instances because they scale and expire independently. A facade can
offer a unified view without creating a unified mutation lock.

## 6. Catalogs are composed knowledge, not mutable state

The one-versus-three catalog argument mixed storage shape with lookup shape.
Design4 separates source domains but compiles a joined operation plan:

```rust
pub struct ProtocolKnowledge {
    schemas: SchemaCatalog,
    capabilities: CapabilityRules,
    projections: ProjectionRules,
}

pub struct OperationPlan {
    wire: InvocationPlan,
    reply: ReplyPlan,
    projection: Option<ProjectionPlan>,
}
```

- Separate catalogs keep protocol schema, availability rules, and
  projection semantics independently testable and generatable.
- Stable `OperationId` and `EventId` values join them at build time or
  attach-plan construction, not on each body line.
- `OperationPlan` is the compact, already-joined value used for a request.
- `CapabilitySnapshot` remains observed state outside all catalogs.
- Plan compilation is total and revision-consistent: every referenced facet
  carries the same declaration revision, and missing or incompatible facets
  fail generation or attach-plan construction rather than degrading at
  runtime.

This satisfies the desire for small pieces without paying a hot-path join or
turning one `SchemaCatalog` into a dumping ground.

## 7. Buffer and driver ownership

Design4 retains design3's valuable rule: the driver owns bytes and the core
borrows text. It tightens the complete ownership chain:

| resource | owner | bound |
|---|---|---|
| mutable read buffer | reader driver | `max_line_bytes` plus configured capacity |
| frozen input chunks | bounded reader inbox / current driver step / request cell | tracked backing-allocation leases plus inbox/mailbox byte budgets |
| encoded command | `CommandStore` | accepted-request byte budget |
| pending write | bounded writer queue | wire item and byte budgets |
| decoded row | request cell | per-request item and byte budgets |

On `RouteBody { request, line }`, the driver slices the current `Bytes`,
looks up that request's `OperationPlan`, and either:

- moves a validated `Line` into a raw request cell;
- decodes directly into `T` and pushes it;
- discards it according to ledger delivery state;
- reports a policy-specific malformed-row terminal.

The core never reconstructs an owned event. The borrowed effect may not
escape the current driver step.

Raw retained slices use `TrackedBytes { bytes, lease: Arc<ChunkLease> }`.
The reader acquires a byte-weighted chunk permit for the actual backing
allocation before freezing it; every slice clones the same lease, and the
last drop releases that permit. Per-request queues charge logical slice
bytes, while the session chunk account charges backing allocations exactly
once. This resolves the Arc-retention gap that a count of visible lines
cannot bound.

The `CommandStore` closes a gap in design3. A queued accepted request needs
its encoded bytes before it receives a wire permit, but those bytes do not
need to live in `RequestLedger`. `Dispatch(id)` transfers the corresponding
`Bytes` from `CommandStore` to the writer queue. `RetireLocal(id)` removes it
without writing.

## 8. End-to-end transitions

### 8.1 Submit and dispatch

1. API resolves command and capability data into `OperationPlan` and encoded
   `Bytes`.
2. Driver creates `RequestId`, `RequestCell<T>`, stream, and receipt.
3. Driver inserts bytes, plan, and route target into bounded
   `CommandStore`/`RequestRegistry`.
4. Driver reserves command-store bytes and future writer-queue byte capacity,
   then `ProtocolCore::submit` acquires accepted credit.
5. If wire credit is available, core emits `Dispatch(id)`.
6. Driver moves encoded bytes and its reservation to the bounded writer
   queue. The move is infallible: writer item capacity is at least
   `max_wire`, and command admission reserved its future writer bytes. A
   failure after the ledger's dispatch commit is transport corruption and
   closes the session.
7. Writer alone touches tmux stdin.

Failure before step 4 leaves no protocol state. Failure after step 4 is
reported back as `transport_closed`; the core terminalizes every accepted
request exactly once.

### 8.2 Reply line

1. Reader creates a complete `Bytes` line within its limits.
2. Driver validates UTF-8 and calls `ProtocolCore::push_line(&str, visitor)`.
3. Core updates framing and ledger atomically and visits borrowed effects.
4. Driver applies mandatory request completion/retirement effects first,
   then fallible peer updates, and finally dispatch readiness. Peer errors
   become diagnostics or local degradation and never abort accounting.
5. A body effect slices or decodes into the request cell; a terminal effect
   completes the cell and feeds any interested peer controller.

### 8.3 Notification line

1. Protocol core emits `OutsideLine` only while outside a reply block.
2. Notification decoder parses it using immutable protocol knowledge.
3. Subscription index routes it by scope.
4. Projection appliers receive the same typed event independently.
5. Output-demand state observes only control events relevant to its local
   contract.

No notification path mutates request-ledger state.

## 9. Resource and failure ownership

| failure | deciding holder | effect |
|---|---|---|
| malformed framing / number mismatch | `ProtocolCore` | close connection; complete all requests |
| accepted limit | `RequestLedger` | `SubmitError::Busy` |
| command-store byte limit | driver admission | reject before protocol submit |
| writer queue failure | writer driver | `transport_closed` |
| reply body exceeds pre-decode limit | `RequestLedger` | mark request discard; terminal `ResponseTooLarge` |
| request delivery queue full | `RequestCore` + `RequestLedger::retire_delivery` | local terminal `ConsumerTooSlow`; ledger continues discard to wire terminal |
| malformed typed row | request's `OperationPlan` | skip or fail according to catalog policy |
| invalid notification | notification decoder | diagnostic or session-close according to structural severity |
| projection ambiguity | `ProjectionStore` | `Stale`, never invented `Known` |

One slow consumer does not close the session by default. It terminalizes its
own delivery and causes that request's remaining body to be discarded. The
session closes only when protocol integrity or transport integrity is lost.

Effect application is ordered and non-short-circuiting. Protocol state is
already committed before the visitor runs; infallible request-cell control
effects are applied before projection/subscription work. A recoverable peer
error cannot suppress completion, cleanup, or the next dispatch. Process
panics remain process failures rather than an invented recovery boundary.

## 10. Build order

The slices follow ownership boundaries, so each lands a coherent state
holder and its replay tests.

| slice | ships | proves |
|---|---|---|
| **S1 - protocol transaction** | `FramingCore`, `RequestLedger`, narrow `ProtocolCore`, scoped effect visitor | strict framing, FIFO ownership, dual credits, cancel/discard, multi-effect terminal step |
| **S2 - driver resources** | reader, `CommandStore`, request registry, tracked chunk leases, reserved writer queue, decoupled writer, `Bytes` bridge | depth 8/32, no stdin/stdout deadlock, enforceable chunk retention, infallible dispatch transfer, writer failure closure |
| **S3 - request cells** | pure `RequestCore<T>`, synchronized sync/async adapters, stream + receipt | no lost wakeups, bounded delivery, local slow-consumer failure, terminal retention without tombstone leaks |
| **S4 - attach peers** | `SessionGate`, `CapabilityCollector`, immutable snapshot, operation-plan resolution | no application admission before capabilities; management uses ordinary ledger |
| **S5 - event peers** | notification decoder, subscription index, `OutputDemand` | watch-pane path, output gaps, scope routing, five-state demand transitions |
| **S6 - projection peers** | domain projection stores and refresh fences | only-complete-publishes-known; event-tainted refresh is stale |
| **S7 - generation** `[defer]` | declarations generating the composed catalogs and plans | existing commands, variables, formats, events round-trip through declarations |

Sync and async delivery land together in S3, after the protocol and driver
boundaries they wrap are real. Neither is architecturally canonical.

## 11. Falsification additions

Design4 carries forward F1-F35 from designs 2 and 3 where their behavioral
claim still applies. It adds state-boundary tests:

| # | trace | assertion |
|---|---|---|
| F36 | terminal with queued work | one input emits completion, credit release, and next dispatch; no effect is lost |
| F37 | request registry heterogeneity | typed pane row, raw capture output, and terminal-only request coexist without type erasure inside `ProtocolCore` |
| F38 | local slow consumer | one request exceeds its mailbox budget and becomes discard; unrelated requests and session remain live |
| F39 | receipt lifetime | stream drops, request cancels, receipt observes terminal; dropping both permits cleanup after wire terminal |
| F40 | no global mailbox tombstones | one million dropped requests complete; retained per-request state returns to baseline |
| F41 | peer isolation | projection or subscription failure cannot alter framing/ledger state or misroute the next reply |
| F42 | command-store rollback | admission failure at every submit step leaves credits, encoded bytes, routes, and request cells balanced |
| F43 | borrowed-effect discipline | `EffectVisitor::visit<'effect>` prevents a visitor from retaining borrowed effects; buffer remains valid through every callback |
| F44 | catalog composition | schemas, capability rules, and projection rules compile into one operation plan; body routing performs no catalog join |
| F45 | simultaneous wait rejection | a request cannot be consumed concurrently through sync and async adapters; all four runtime/consumer driver combinations still pass |

The headline architectural falsifier is F41: if a projection, subscription,
or output-demand bug can corrupt reply ownership, the state split has not
actually been enforced.

## 12. Decisions and deferred seams

### Selected

- `ProtocolCore = FramingCore + RequestLedger`, and nothing more.
- Driver owns transport bytes, command bytes, route targets, decoders, and
  synchronization resources.
- Per-request delivery, completion, and cancel form one small aggregate with
  named facets and separate stream/receipt ownership.
- Lifecycle, output demand, subscriptions, capabilities, and projections are
  peer state machines driven by effects.
- Catalog source domains are separate and compile into joined operation
  plans.
- One consumer mode per request cell; sync/async parity does not imply
  simultaneous multi-consumer access.
- Consumer overload is request-local unless transport/protocol integrity is
  compromised.

### Deferred with triggers

- **Lock-free request cells.** Trigger: measured mailbox-lock contention,
  not assumed hot-path anxiety.
- **Collection subscription scope.** Trigger: a concrete cross-pane or
  cross-window consumer that object/global plus filtering cannot serve.
- **Reattach.** Trigger: protocol evidence and an explicit best-effort
  semantic; no current state holder pretends old requests can correlate.
- **Prediction-based begin verification.** Trigger: multi-client evidence;
  it never becomes the routing key.
- **Output chunk coalescing.** Trigger: wakeup overhead measurements; remains
  a delivery policy, not protocol state.
- **One shared projection actor versus domain-local locks.** Trigger:
  measured cross-domain query needs. The stores remain logically separate.
- **Schema generation.** Trigger: the composed catalog and operation-plan
  interfaces survive implementation.

## 13. Cross-references

- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) supplies the
  strict two-state grammar, serial reply-block guarantee, pipelining, and
  separation of replies from notifications. Those facts justify the narrow
  framing-plus-ledger transaction.
- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) identifies the
  bilateral catalog/runtime split, two-sided sans-IO opportunity, honest
  projection rules, and open state seams. Design4 turns that map into explicit
  ownership boundaries.
- [`design.m3.md`](/.design/control2/design.m3.md) gives the strongest prior
  mailbox ownership vocabulary. Design4 preserves its queue/terminal/cancel
  semantics while moving readiness machinery into an adapter and replacing
  ambiguous post-drop retention with `CompletionReceipt`.
- [`design-syn0.ds4f.md`](/.design/control2/design-syn0.ds4f.md) establishes
  FIFO demux, dual credits, strict framing, and the decoupled writer. Design4
  retains those decisions but narrows their state owner.
- [`design2.glm52.md`](/.design/control2/design2.glm52.md) establishes the
  real-depth throughput posture and co-equal async surface. Design4 keeps the
  posture while removing outbound, output-demand, lifecycle, and projection
  state from `RuntimeCore`.
- [`design3.glm52.md`](/.design/control2/design3.glm52.md) establishes
  driver-owned `Bytes` and borrowed core actions. Design4 completes that
  boundary with `CommandStore`, a scoped effect visitor, and an
  explicit rule that borrowed effects cannot escape the driver step.

## 14. Compact implementation rule

When implementation needs a new field, place it by asking in order:

1. Does strict reply framing or request-credit correctness require it in the
   same transaction? Put it in `FramingCore` or `RequestLedger`.
2. Is it state for one consumer request? Put it in `RequestCore<T>` or its
   synchronization adapter.
3. Is it policy reacting to protocol effects? Give it a peer state machine.
4. Is it immutable knowledge? Put it in a catalog and compile an operation
   plan.
5. Is it bytes, a queue, a lock, a wake mechanism, or a decoder object? It is
   driver/adapter state, not protocol-core state.

If none apply, the design has found a new invariant and should name its state
holder rather than adding another field to `ProtocolCore`.
