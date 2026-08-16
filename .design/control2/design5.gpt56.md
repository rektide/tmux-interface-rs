---
type: Design synthesis (round 5 - implementation shape)
title: "control2 design5 - decomposed state behind a transactional session driver"
description: A fifth control2 design act synthesizing the three design4 proposals into an implementation-oriented architecture. It retains a narrow transactional ProtocolCore for framing, FIFO request ownership, and dual credits; places command storage, heterogeneous request routes, outbound transfer, and peer state behind a deep SessionDriverState interface; keeps each state holder independently bounded and testable; and gives cancellation a small dedicated priority lane with atomic-and-wake dirty-scan fallback. It specifies two-stage borrowed effect handling, stateful type-erased request routes compatible with the existing Command trait, one-lock request cells, transferable byte permits, startup bootstrap ownership, exact cleanup, driver scheduling, module layout, and falsification gates.
resource: /.design/control2/design5.gpt56.md
tags: [design, design5, synthesis, control-mode, sans-io, state-ownership, session-driver, cancellation, priority, request-registry, deep-modules]
status: draft
generated: { by: ai:gpt-5-6, at: 2026-08-16T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-11-16
sources:
  - id: design4-gpt56
    resource: /.design/control2/design4.gpt56.md
    title: "control2 design4 - small state holders around a narrow protocol core"
    author: ai:gpt-5-6
  - id: design4-gpt56s
    resource: /.design/control2/design4.gpt56s.md
    title: "control2 design4 - right-sized state cells under one sans-IO coordinator"
    author: ai:gpt-5.6-sol
  - id: design4-glm52
    resource: /.design/control2/design4.glm52.md
    title: "control2 design4 - the runtime as a composition of small state machines"
    author: ai:glm-5-2
  - id: design3
    resource: /.design/control2/design3.glm52.md
    title: "control2 design3 - Bytes as the unified wire type"
    author: ai:glm-5-2
  - id: design2
    resource: /.design/control2/design2.glm52.md
    title: "control2 design2 - a pipelined interface-control runtime"
    author: ai:glm-5-2
  - id: protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol"
    author: ai:glm-5-2
  - id: current-command
    resource: /src/control_mode/command.rs
    title: "Current stateful Command and BodySink interfaces"
    author: project
  - id: current-session
    resource: /src/control_mode/session.rs
    title: "Current sync control-mode session"
    author: project
---

# control2 design5 - decomposed state behind a transactional session driver

## 0. Decision

The design4 wave agrees on the desired direction and disagrees on the cut.
All three acts want mutable state to be named, bounded, independently
testable, and separated from I/O. Their central tension is whether every
concern should become an independent machine or whether transactionally
coupled concerns should remain behind one interface.

This synthesis selects the latter:

> Keep local state in right-sized modules. Put cross-module transactions
> behind one deep `SessionDriverState` interface. Do not optimize for a
> stateless coordinator; optimize for explicit ownership of every invariant.

Coordination is not a design defect. Hidden, duplicated, or unowned
coordination is. Admission, dispatch, cancellation, delivery retirement, and
session closure each span multiple state holders. They need one module that
owns their ordering and rollback.

`SessionDriverState` is that module. It is not a new god struct:

- it contains modules rather than loose fields;
- each child module retains its own local invariant and harness;
- its interface exposes complete transactions rather than every child
  transition;
- its implementation is the only place allowed to sequence cross-module
  state changes;
- it performs no transport I/O itself.

## 1. What the design4 review keeps and rejects

### 1.1 Base selection

[`design4.gpt56.md`](/.design/control2/design4.gpt56.md) is the base because
it places the deepest seam around the genuinely coupled protocol state:

```text
ProtocolCore = FramingCore + RequestLedger + accepted/wire accounting
```

Framing and FIFO ownership must advance together. A `%begin` accepted by the
framer without binding the FIFO head, or a terminator accepted without
retiring that owner and its wire credit, corrupts the session. Splitting
these transitions into independent machines moves the invariant into a
coordinator without giving that coordinator an interface that protects it.

### 1.2 Adopted from design4.glm52

- A generational, type-erased request registry so one session can host
  heterogeneous request result types.
- Named request-cell facets kept under one synchronization domain.
- Typed accepted and wire tokens where they improve conservation checks.
- Per-module harnesses and an explicit lock-domain census.
- The rule that types may split while an invariant knot keeps one lock.

### 1.3 Adopted from design4.gpt56s

- A total state register with owner, mutator, lifetime, and bound.
- Domain-grouped resource limits.
- Single-writer discipline for runtime-side state.
- Whole-module build slices and independence tests for genuinely independent
  state machines.

### 1.4 Rejected

- "Every concern is independently constructible." Some invariants are
  transactional by nature.
- "The coordinator owns no policy." Cross-module commit and rollback policy
  belongs in the coordinating module.
- One file or machine per small enum as a goal in itself.
- `Vec<Action>` or `Vec<Directive>` allocation on each receive-path line.
- A stateless line decoder as the only request-route shape. Existing
  `Command` implementations accumulate state across an entire reply block.
- Session-lifetime registry tombstones to retain terminal outcomes.
- A condvar whose wait mutex differs from the mutex protecting the queue
  predicate.

## 2. Module topology

```mermaid
flowchart LR
    Reader[Reader driver] -->|TrackedLine| Driver[SessionDriverState]
    Api[Regular API lane] --> Driver
    Cancel[Priority cancel lane] --> Driver
    Wake[DriverWake] --> Driver
    WriterFeedback[Writer feedback] --> Driver

    subgraph DriverState[SessionDriverState]
        Requests[RequestRuntime]
        Gate[SessionGate]
        Demand[OutputDemand]
        Subs[SubscriptionIndex]
        Projections[ProjectionStores]
        Resources[DriverResources]
    end

    subgraph RequestState[RequestRuntime]
        Protocol[ProtocolCore]
        Commands[CommandStore]
        Registry[RequestRegistry]
        Outbound[OutboundProducer]
    end

    Driver --> WriterQueue[Bounded writer queue]
    Registry --> Cells[Request cells]
    Cells --> Consumers[Sync or async consumers]
```

The public composition is:

```rust
pub struct SessionDriverState {
    requests: RequestRuntime,
    gate: SessionGate,
    output_demand: OutputDemand,
    subscriptions: SubscriptionIndex,
    projections: ProjectionStores,
    resources: DriverResources,
}

pub struct RequestRuntime {
    protocol: ProtocolCore,
    commands: CommandStore,
    routes: RequestRegistry,
    outbound: OutboundProducer,
}
```

This hierarchy is not flat. `SessionDriverState` owns session-wide
transactions. `RequestRuntime` owns the transactionally dense request path.
The peers own their own policies and can be tested without either aggregate.

### 2.1 What "owns" means

Ownership here means authority to preserve an invariant, not that every byte
is embedded directly in one struct:

- `SessionDriverState` is the only module that can commit or roll back an
  admission across request storage, protocol accounting, and routing.
- `RequestRuntime` is the only module that can move a request from accepted
  command storage to the wire and later retire its route.
- `ProtocolCore` is the only module that mutates framing, FIFO ownership, and
  accepted/wire credits.
- `RequestCell<T>` is the only module that mutates one consumer's queue,
  completion, cancellation acknowledgement, and waiter registration.
- Peer modules do not mutate request accounting.

## 3. The SessionDriverState interface

The driver loop should learn a small interface:

```rust
impl SessionDriverState {
    pub fn bootstrap_startup(
        &mut self,
        route: Box<dyn RequestRoute>,
    ) -> Result<RequestId, BootstrapError>;

    pub fn admit(
        &mut self,
        request: PreparedRequest,
    ) -> Result<SubmittedRequest, SubmitError>;

    pub fn on_line(
        &mut self,
        line: TrackedLine,
    ) -> Result<(), DriverError>;

    pub fn on_writer_result(
        &mut self,
        result: WriterResult,
    );

    pub fn on_wake(&mut self);

    pub fn close(&mut self, cause: CloseCause);
}
```

`cancel` and `retire_delivery` are internal transactions. Consumers request
cancellation through the priority lane. Route failures discovered during
`on_line` become owned feedback applied after the borrowed protocol step.

### 3.1 Admission transaction

`admit` owns this sequence:

1. validate `SessionGate::Live` and capability availability;
2. allocate a fresh generational `RequestId`;
3. reserve command-memory bytes;
4. install the stateful request route;
5. create stream and completion receipt ownership;
6. insert the encoded command envelope;
7. ask `ProtocolCore` to acquire accepted credit and enqueue the request;
8. mark dispatch work pending for the turn's single dispatch point;
9. roll back every preceding step if any fallible step fails.

No caller can partially register a route or acquire a credit. The transaction
returns either a complete `SubmittedRequest` or no live state.

### 3.2 Line transaction

`on_line` is deliberately two-stage:

```text
stage 1: borrowed protocol step
  ProtocolCore consumes &str
  request routes consume borrowed body effects immediately
  driver records only owned feedback

stage 2: owned reconciliation
  apply RetireDelivery / Cancel / Diagnostic feedback
  publish terminal and projection outcomes
  retire completed routes
  mark newly eligible dispatch work
```

The effect visitor cannot re-enter `ProtocolCore` while `push_line` holds its
mutable borrow. It may route borrowed data and append small owned feedback to
a reusable driver scratch buffer. After `push_line` returns, the driver
applies that feedback through a second protocol transition.

```rust
pub trait ProtocolVisitor {
    fn visit<'line>(&mut self, effect: ProtocolEffect<'line>);
}

pub enum DriverFeedback {
    RetireDelivery { request: RequestId, reason: DiscardReason },
    CancelObserved { request: RequestId },
    PeerDiagnostic(PeerDiagnostic),
}
```

The scratch buffer is retained by `SessionDriverState` and reused, so the
receive hot path does not allocate in steady state.

### 3.3 Close transaction

Every fatal path calls the same `close` method:

1. transition protocol state to closed;
2. complete every waiting, dispatched, and active request exactly once;
3. release accepted and wire credits;
4. clear undispatched command envelopes;
5. invalidate registry generations;
6. notify every live stream and completion receipt;
7. mark projection refreshes incomplete or stale;
8. transition lifecycle and output-demand peers to dead.

EOF, `%exit`, writer failure, framing failure, and driver teardown do not
carry separate cleanup implementations.

## 4. ProtocolCore

`ProtocolCore` remains the narrow transactional protocol module:

```rust
pub struct ProtocolCore {
    framing: FramingCore,
    ledger: RequestLedger,
    accepted: PermitPool<Accepted>,
    wire: PermitPool<Wire>,
}

pub struct RequestLedger {
    waiting: VecDeque<WaitingRequest>,
    dispatched: VecDeque<WireRequest>,
    active: Option<ActiveRequest>,
}
```

The three request locations are distinct:

- `waiting`: accepted but not yet committed to tmux stdin;
- `dispatched`: committed to the writer/wire, awaiting its serial reply
  block;
- `active`: owner of the currently open `%begin..%end` block.

Pipelining requires `dispatched`. A request may be cancelled after its bytes
were committed but before its `%begin`; it cannot be removed from FIFO because
its future reply block still occupies that position.

### 4.1 Credit ownership

```rust
pub struct WaitingRequest {
    id: RequestId,
    accepted: Option<Permit<Accepted>>,
    body: BodyPolicy,
}

pub struct WireRequest {
    id: RequestId,
    accepted: Option<Permit<Accepted>>,
    wire: WireCredit,
    delivery: DeliveryState,
    body: BodyPolicy,
    body_bytes: usize,
}

pub enum WireCredit {
    Budgeted(Permit<Wire>),
    Bootstrap,
}
```

An accepted permit is optional because the implicit startup request is not a
consumer admission. Every ordinary dispatched request has a budgeted wire
permit. The startup block has the explicit `Bootstrap` credit and cannot be
confused with ordinary capacity.

### 4.2 Startup

`bootstrap_startup` installs one reserved startup route and one already-
dispatched ledger entry before stdout reading begins. It has:

- no accepted permit;
- `WireCredit::Bootstrap`;
- no command envelope, because spawning `tmux -C attach-session` already
  committed the command;
- an ordinary FIFO owner and terminal route;
- a completion consumed by `SessionGate`.

After its terminator, capability probes enter through ordinary management
admission. Framing never has an empty-ledger startup exception.

## 5. Stateful request routes

The current `Command` interface is stateful: each body line mutates `C`, and
`finish(self)` creates `C::Reply`. The registry seam must preserve that
shape.

```rust
pub trait RequestRoute: Send {
    fn on_body(&mut self, line: TrackedLine) -> RouteFeedback;
    fn on_terminal(&mut self, terminal: TerminalRecord) -> RouteFeedback;
    fn cancel_requested(&self) -> bool;
    fn acknowledge_cancel(&mut self);
}

pub enum RouteFeedback {
    Accepted,
    Retire(DiscardReason),
    Completed,
}
```

Concrete routes include:

- `CollectRoute<C: Command>`: borrows each line into
  `C::push_body_line`; on `%end`, takes `C` and calls `C::finish`; on
  `%error`, drops `C` and publishes the tmux error without calling `finish`,
  preserving the current `BodySink` contract;
- `StreamRoute<T>`: decodes each line and pushes a bounded typed item;
- `RawRoute`: publishes `TrackedLine` or raw output chunks;
- `TerminalRoute`: ignores body and publishes terminal only;
- `ManagementRoute`: feeds attach, capability, or output-demand state;
- `ProjectionRoute`: accumulates complete snapshot evidence independently
  from consumer delivery.

The registry is bounded and generational:

```rust
pub struct RequestRegistry {
    slots: GenerationalSlab<Box<dyn RequestRoute>>,
}
```

A slot is removed after wire terminal and route finalization. Streams and
completion receipts retain their own `Arc` cells, not the registry slot.
There are no session-lifetime tombstones.

## 6. Request cells and wake correctness

One request cell keeps named facets under one mutex:

```rust
pub struct RequestCell<T> {
    state: Mutex<RequestState<T>>,
    ready: Condvar,
    cancel: AtomicCancelState,
    cancel_ingress: CancelIngress,
}

pub struct RequestState<T> {
    queue: DeliveryQueue<T>,
    completion: CompletionState,
    async_waker: Option<Waker>,
    consumer_mode: ConsumerMode,
}
```

The facets are independently understandable, but queue predicate, completion,
and waiter registration form one synchronization knot.

### 6.1 Sync wait

The sync adapter:

1. locks `state`;
2. checks queue and completion;
3. calls `ready.wait(guard)`, atomically releasing the same mutex that
   protects the predicate;
4. rechecks after every wake.

There is no separate condvar mutex.

### 6.2 Async wait

The async adapter:

1. locks `state`;
2. checks queue and completion;
3. replaces `async_waker` with `cx.waker().clone()`;
4. rechecks while still holding the lock;
5. returns `Pending` only if still empty and open.

Producer push and completion update state and wake the selected adapter under
the same synchronization protocol. They clone or take the selected waker
while locked, release the mutex, and only then call `wake`; synchronous
re-poll therefore cannot deadlock on the request mutex. Condvar notification
also occurs after the predicate mutation and unlock. One request has one consumer mode; sync
and async are co-equal session capabilities, not simultaneous consumers of
one queue.

### 6.3 Stream and receipt ownership

`submit` returns:

```rust
pub struct SubmittedRequest<T> {
    pub stream: RequestStream<T>,
    pub completion: CompletionReceipt,
}
```

Dropping the stream requests cancellation. A retained receipt still observes
the terminal. If neither survives, registry and route state are freed after
wire terminal; no global history remains.

## 7. Priority cancellation lane

Cancellation is control-plane work that releases resources and stops
unwanted delivery. It has higher priority than ordinary submissions and
subscription changes. It must not depend on space in the regular API lane.

### 7.1 Dedicated capacity

Each session creates:

```rust
pub struct CancelIngress {
    tx: BoundedSender<RequestId>,       // capacity = min(max_accepted, 8)
    scan_needed: Arc<AtomicBool>,
    wake: DriverWake,
}
```

Each request has
`AtomicCancelState::{Open, Requested, Acknowledged, Terminal}`. Only
the thread that wins `Open -> Requested` may enqueue that `RequestId`.
Repeated `cancel()` calls and repeated drops do not enqueue duplicates.

The priority lane is an optimization for the common case, not the correctness
mechanism. A `RequestId` is normally one `u64` (generation plus slot), so the
default eight-entry lane carries 64 bytes of payload and typically only a few
hundred bytes including bounded-queue bookkeeping. Even a 32-entry lane would
normally remain below 1 KiB, but expected cancellation volume does not justify
reserving that much dedicated capacity.

The useful bound is:

```text
at most one attempted enqueue per request generation
priority queue capacity = min(max_accepted, 8)
overflow sets scan_needed and loses no cancellation
```

Terminalization atomically moves the request to `Terminal` before publishing
completion. A later stream drop cannot enqueue. If cancellation wins the CAS
just before terminalization, terminalization observes `Requested`, resolves
the request as cancelled, and releases credits normally; a queued stale ID is
later rejected by generation/state and is harmless. Since stale IDs can
temporarily occupy the small lane, the dirty scan is normative, not merely a
debug fallback.

### 7.2 Producer behavior

Cancellation never blocks a dropping consumer:

```text
if CAS Open -> Requested succeeds:
    try_send(request_id) to priority cancel lane
    if lane is unexpectedly full or disconnected:
        scan_needed = true
    wake driver
```

It does not fall through to the regular API lane. Regular-lane saturation is
the failure this design avoids. On `Full` or disconnection, setting
`scan_needed` plus waking the driver is the ordinary correctness path.

### 7.3 Driver priority

At every driver turn, before ordinary API work:

1. observe fatal transport/writer state;
2. drain the entire cancellation lane;
3. if `scan_needed.swap(false)` is true, scan the bounded live registry for
   requested cancellations;
4. repeat steps 2-3 if cancellation became dirty during reconciliation;
5. process reader lines and writer feedback with deadlock-safe fairness;
6. process regular API work;
7. reconcile cancellation once more, then dispatch eligible commands.

Draining cancellation messages is bounded by the small lane capacity and
therefore cannot starve the reader indefinitely. A fallback scan is bounded
by the live registry. The driver still limits regular API
work per turn so stdout continues draining under output flood.

The reconciliation loop exits only after the lane is empty and
`scan_needed` is observed false. A cancellation racing just after that final
observation wakes the next bounded turn; cancellation is never required to be
visible before it exists.

### 7.4 Active-request fast path

A body line may arrive after the consumer requests cancellation but before
the driver drains the priority lane. Routing already knows the active
`RequestId`, so it directly checks that route's atomic cancellation state.
If requested, it discards the body and returns owned `CancelObserved`
feedback.

The two paths have different jobs:

- active inspection prevents one more body item from being delivered;
- the priority lane releases accepted credit, removes waiting commands,
  marks dispatched requests discard-only, and acknowledges cancellation;
- the eventual wire terminator releases wire credit.

Commands with no body still progress because cancellation wakes the driver;
they do not depend on route-time inspection.

### 7.5 Cancellation transaction by request location

| location | action | accepted credit | wire credit | consumer completion |
|---|---|---|---|---|
| waiting | remove command and ledger entry | release now | none | `Cancelled` now |
| dispatched | retain FIFO entry, mark discard | release now | hold to terminator | terminal retained as cancelled |
| active | retain active owner, discard body | release now | hold to terminator | terminal retained as cancelled |
| already complete | no-op | already released | already released | first terminal wins |

Acknowledgement means the driver applied this transaction. It does not mean
tmux reached the terminator.

Terminal processing atomically exchanges the cancel state to `Terminal`:

- prior `Open` means normal terminal;
- prior `Requested` means cancellation won before terminal processing, so
  terminalization performs any still-pending accepted-credit release and
  publishes `Cancelled`;
- prior `Acknowledged` means cancellation was already reconciled and the wire
  terminal performs only remaining wire cleanup;
- prior `Terminal` is a duplicate and changes nothing.

## 8. Command and outbound resource transfer

One encoded command allocation moves through two owners:

```text
CommandStore -> OutboundQueue -> writer -> drop
```

It carries one byte-weighted permit from a session command-memory budget:

```rust
pub struct CommandEnvelope {
    wire: Bytes,
    memory: Permit<CommandBytes>,
}
```

The permit moves with the envelope. Command storage and outbound do not
double-charge the same bytes. It is released after write or pre-dispatch
retirement.

The outbound item queue has capacity at least `max_wire`. Every enqueued item
corresponds to one held wire permit. Dispatch reserves a queue slot before
committing protocol state, so writer visibility cannot precede FIFO
ownership. The dispatch transaction is:

1. inspect the next waiting request and reserve one outbound item slot;
2. temporarily remove its envelope from `CommandStore`;
3. call `ProtocolCore::commit_dispatch(id)`, which acquires and stores the
   wire permit and moves the request to `dispatched` in FIFO order;
4. publish the envelope into the already-reserved queue slot, an infallible
   move;
5. if commit fails, restore the envelope and release the reservation.

Queue disconnection invalidates the reservation and is transport failure;
`close` owns cleanup of the now-dispatched ledger entry and its wire permit.
It is not ordinary backpressure.

### 8.1 Receive allocation retention

Input uses `TrackedLine` backed by `TrackedBytes`:

```rust
pub struct TrackedBytes {
    bytes: Bytes,
    lease: Arc<ChunkLease>,
}
```

One byte-weighted lease charges each frozen backing allocation exactly once.
Slices clone the lease. The last descendant releases it. Request queues also
charge logical item bytes, while the chunk budget accounts for Arc-retained
backing capacity. These are different bounds and both are required.

## 9. Peer state

Peer modules remain outside `ProtocolCore` and `RequestRuntime`:

### 9.1 SessionGate and capabilities

`SessionGate` consumes startup and management completion by `RequestId`.
`CapabilityCollector` is mutable only during attach and publishes one
immutable snapshot. Application admission remains closed until the snapshot
and baseline exist.

### 9.2 Output demand and subscriptions

An output subscription owns an `OutputDemandLease`. Registration acquires
demand before committing the subscriber and rolls both back on failure.
Dropping the subscription releases the lease and may issue the ordinary
management toggle request.

Output demand is policy state; subscription matching is routing state. Their
cross-module acquisition transaction belongs to `SessionDriverState`.

### 9.3 Projections

Each projection-producing request has an independent `ProjectionRefresh`
accumulator in its route. Consumer delivery cannot drain projection evidence.
Cancellation, malformed rows, body overflow, or event races taint the
refresh. Only a complete, untainted accumulator may publish `Known`.

Pane, window, and session stores remain separate instances behind a facade.
They do not share a global mutation lock merely to offer a unified read view.

## 10. State register

| state | module | lifetime | mutator | bound / cleanup |
|---|---|---|---|---|
| framing state | `ProtocolCore` | connection | driver only | one enum |
| waiting/dispatched/active ledger | `ProtocolCore` | connection | driver only | `max_accepted + max_wire`, plus non-overlapping bootstrap |
| accepted/wire pools | `ProtocolCore` | connection | driver only | 32 / 8 defaults |
| encoded commands | `CommandStore` | accepted to dispatch | driver only | command byte permits |
| request routes | `RequestRegistry` | admission to wire terminal | driver only | generational, `max_accepted + max_wire`; stale IDs rejected |
| route projection accumulator | concrete route | one request | driver only | request body limit |
| request queue/completion/waker | `RequestCell<T>` | consumer/request | driver + consumer under one mutex | mailbox limits; Arc ownership |
| cancellation state | request cell | one request | consumer CAS, driver acknowledge | one atomic enum |
| priority cancel lane | driver resources | connection | consumers / driver | `min(max_accepted, 8)` IDs |
| cancel scan flag | driver resources | connection | consumers / driver | one atomic bool |
| command memory | shared budget | connection | driver/writer transfer | configured bytes |
| outbound items | writer queue | dispatch to write | driver/writer | at least `max_wire` |
| input backing allocations | chunk budget | read to last slice drop | reader / holders | configured bytes |
| session gate | peer | attach epoch | driver only | one enum |
| capability collector/snapshot | peer | attach/session | driver then immutable | declared probe set |
| output demand | peer | connection | driver only | one state machine + lease count |
| subscriptions | peer | subscription | driver only | subscription limits |
| projection stores | peer | domain object lifetime | driver only | per-domain tracking limits |

The top-level aggregate contains modules, not unowned raw state. Adding a new
field requires naming which invariant, lifetime, and bound it belongs to.

## 11. Limits

```rust
pub struct SessionLimits {
    pub protocol: ProtocolLimits,       // max_accepted, max_wire, reply body
    pub reader: ReaderLimits,           // line, inbox, chunk bytes
    pub commands: CommandLimits,         // encoded bytes
    pub mailbox: MailboxLimits,          // per-request items and logical bytes
    pub subscriptions: SubscriptionLimits,
    pub projections: ProjectionLimits,
}
```

The cancellation lane derives its capacity as `min(max_accepted, 8)` and is
not an independently tunable knob. Correctness does not depend on queue
capacity: overflow requests a bounded registry scan.

## 12. Falsification

Design5 carries the protocol and buffer traces F1-F35 forward. It adds or
sharpens these implementation-shape tests:

| # | trace | assertion |
|---|---|---|
| F36 | admission rollback matrix | failure at each admission step leaves no route, command, credit, cell, or byte permit |
| F37 | dispatched-before-begin cancellation | middle pipelined request remains FIFO, discards its future block, releases accepted now and wire at terminal |
| F38 | heterogeneous stateful routes | `CollectRoute<C>`, typed stream, raw stream, and management route coexist in one non-generic registry |
| F39 | borrowed step feedback | route rejection records owned feedback and retires delivery only after `push_line` returns; no reentrant core borrow |
| F40 | priority cancellation saturation | `max_accepted` distinct live requests cancel while regular API lane is full; the small lane overflows into dirty scan and every cancel is observed |
| F41 | duplicate cancellation | repeated cancel/drop for one request enqueues exactly one ID and releases credits once |
| F42 | cancellation fallback | priority-lane `Full`, stale ID, and disconnection set `scan_needed`; driver scan finds and acknowledges every live requested cancellation |
| F43 | no-body cancellation | no body arrives; driver wake still retires or marks request without waiting for a line |
| F44 | cancellation race | cancellation versus terminal and cancellation during priority drain converge through `Terminal`/repeat-scan; no lost request or duplicate credit release |
| F45 | cancellation priority | cancellations visible at a turn boundary precede that turn's regular submissions; later cancellations complete by the next bounded turn |
| F46 | active fast path | body arriving before queue drain is discarded by direct atomic inspection |
| F47 | startup bootstrap | startup owns first block with bootstrap wire credit and no accepted credit; probes follow ordinary ledger |
| F48 | registry cleanup | one million requests complete; registry and command memory return to baseline, retained receipts still resolve |
| F49 | command-byte transfer | one permit follows each envelope from store to writer; never double-charged or leaked |
| F50 | one-lock wake protocol | sync and async adversarial schedules lose no queue or terminal transition; condvar uses predicate mutex |
| F51 | peer failure isolation | recoverable subscription/projection failure cannot suppress protocol cleanup or next dispatch |
| F52 | close convergence | EOF, exit, writer failure, and protocol error produce identical once-only resource cleanup |
| F53 | zero-allocation receive | scoped visitor, reusable feedback scratch, tracked slices, and registry dispatch allocate zero after warmup |

F40 is the headline cancellation falsifier. It directly demonstrates why the
priority lane exists: regular control traffic may be saturated while every
live request remains promptly cancellable.

## 13. Driver scheduling contract

Priority does not mean unbounded starvation. One driver turn follows:

```text
fatal transport state
cancel lane drain (bounded by the small lane capacity)
cancel fallback scan if dirty
reader line / writer feedback fairness budget
regular API budget
cancel recheck
dispatch eligible commands at the turn's single dispatch point
```

Required properties:

- fatal transport state always wins;
- cancellation visible at turn start precedes that turn's new admission;
- cancellation arriving later is observed at the pre-dispatch recheck or by
  the next bounded turn;
- the cancellation burst is statically bounded;
- reader progress cannot be indefinitely displaced by regular API work;
- writer failure cannot be hidden behind a full regular queue;
- dispatch runs only at the single end-of-turn point after cancellation, so
  newly released accepted resources are visible and cancellation already
  reconciled by the driver prevents a waiting command from being written.

A cancellation racing after the final recheck linearizes after dispatch: the
request follows the dispatched cancellation path, retains FIFO ownership, and
drains to discard. Priority guarantees prompt observation, not retroactive
withdrawal of bytes already committed to the writer.

The exact select primitive belongs to the sync or async driver adapter. The
ordering contract belongs to `SessionDriverState` and is shared by both.

## 14. Module layout

```text
src/control_mode/
  protocol/
    framing.rs              # strict borrowed grammar
    ledger.rs               # waiting/dispatched/active and credits
    core.rs                 # ProtocolCore transactional interface
  request/
    runtime.rs              # RequestRuntime transaction module
    command_store.rs        # encoded envelopes and byte permits
    registry.rs             # generational erased RequestRoute storage
    route/
      collect.rs            # current Command compatibility
      stream.rs             # typed row delivery
      raw.rs                # raw line/output delivery
      management.rs         # attach/demand/capability completions
      projection.rs         # snapshot accumulation
    cell.rs                 # one-lock request state
    completion.rs           # stream/receipt ownership
    cancellation.rs         # priority ingress, atomic state, wake
  session/
    driver_state.rs         # SessionDriverState deep interface
    gate.rs                 # attach/live/dead
    demand.rs               # output demand and leases
    subscriptions.rs        # event routing
    projections.rs          # domain stores
    limits.rs               # grouped limits
  transport/
    input.rs                # TrackedLine, ChunkLease, reader bounds
    outbound.rs             # producer, queue, command-byte transfer
    sync.rs                 # threads and blocking adapters
    replay.rs               # deterministic transport adapter
  session.rs                # public facade and execute = submit + collect
```

This is domain-grouped, not a flat machine-per-file layout. Small helper
types stay with the module whose invariant they serve.

## 15. Build order

| slice | ships | gate |
|---|---|---|
| S1 - protocol transaction | framing, ledger locations, credits, bootstrap transition | F1-F16, F37, F47 |
| S2 - request transaction | command store, stateful registry routes, admission rollback, byte transfer | F36, F38-F39, F48-F49 |
| S3 - request cells | queue/completion/waiters, stream/receipt, sync and async adapters | F17-F18, F29, F50 |
| S4 - priority cancellation | dedicated lane, atomic dedupe, dirty fallback, driver wake and scheduling | F40-F46 |
| S5 - transport integration | tracked input, outbound producer/writer, decoupled topology, close convergence | F30-F35, F52-F53 |
| S6 - attach and capabilities | gate, startup route, probes, operation plans | F19, F27, F47 |
| S7 - subscriptions and demand | demand leases, output routing and gaps | F20, F23, F28, F45 |
| S8 - projections | per-route refresh and domain stores | F21-F22, F51 |

Each slice lands a complete invariant or transaction. The order does not
pretend every small state type is independently useful.

## 16. Costs and guardrails

### Costs

- `SessionDriverState` is a real coordination module and requires
  transaction-level tests.
- One virtual request-route call per body line.
- One request atomic plus one session cancel-scan atomic.
- A dedicated queue of up to `max_accepted` request IDs.
- More explicit ownership types and cleanup paths than the current singleton
  sink.

### Guardrails

- No transport syscall, blocking wait, or thread spawn inside a sans-IO
  module.
- No peer module may mutate `ProtocolCore` directly.
- No caller may perform a partial admission or partial close.
- `SessionDriverState` fields must be modules with named invariants, not loose
  queues and counters.
- A branch implementing only one child module's policy moves into that child;
  a branch coordinating commit/rollback across children remains in
  `SessionDriverState`.
- Borrowed protocol effects are consumed in stage 1; only owned feedback
  survives into stage 2.
- Cancellation never blocks and never depends on regular API capacity.
- Registry retention ends at wire cleanup; receipts retain completion without
  retaining driver routes.

## 17. Cross-references

- [`design4.gpt56.md`](/.design/control2/design4.gpt56.md) supplies the
  narrow protocol transaction, request-local completion ownership, chunk
  leases, and peer-state split used as this synthesis's base.
- [`design4.glm52.md`](/.design/control2/design4.glm52.md) supplies the
  heterogeneous registry seam, named mailbox facets, typed credit tokens,
  and split-types-not-locks discipline. This synthesis repairs its
  dispatched lifecycle, stateful route compatibility, and retention bound.
- [`design4.gpt56s.md`](/.design/control2/design4.gpt56s.md) supplies the
  state register, grouped limits, single-writer discipline, and emphasis on
  independently testable local state. This synthesis rejects independence
  where a transaction spans modules.
- [`design3.glm52.md`](/.design/control2/design3.glm52.md) supplies the
  driver-owned `Bytes` and borrowed core seam. `TrackedBytes` makes its
  backing-allocation retention bound enforceable.
- [`design2.glm52.md`](/.design/control2/design2.glm52.md) supplies depth
  8/32, dual credits, decoupled writer, co-equal sync/async delivery, and the
  cancellation liveness requirement.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) supplies serial
  FIFO blocks, strict begin/end number pairing, notification separation, and
  the implicit startup block.
- [`/src/control_mode/command.rs`](/src/control_mode/command.rs) supplies the
  stateful `Command`/`BodySink` compatibility requirement implemented by
  `CollectRoute<C>`.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) supplies the
  existing startup drain, erased command route, sync facade, and migration
  baseline.

## 18. Compact placement rule

When new state appears:

1. If strict framing, FIFO ownership, or credit conservation requires the
   same commit, it belongs in `ProtocolCore`.
2. If it exists for one request from admission through cleanup, it belongs in
   `RequestRuntime`, its route, or its request cell.
3. If it coordinates commit or rollback across request, transport, and peer
   modules, the transaction belongs in `SessionDriverState`.
4. If it is session policy reacting to completed protocol facts, it belongs
   in a peer module.
5. If it is immutable protocol knowledge, it belongs in the catalog and
   compiles into an operation plan.
6. If it reads, writes, waits, wakes, or owns an OS/runtime primitive, it
   belongs in a transport or consumer adapter.

The top-level module may compose many state holders. It becomes a god module
only when their local policy and raw state leak into its interface or collect
without named owners.
