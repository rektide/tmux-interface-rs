---
type: Alternative architecture design
title: "Stream3 alternative - controller-first delivery with a ready-set bus"
description: An alternative delivery model for the selected stream-native tmux runtime. Per-source typed mailboxes remain authoritative, while a SessionBus provides one blocking readiness wait for a single-threaded controller without a shared payload queue or erased row types.
resource: /.design/command/stream3-alt.md
tags: [architecture, alternative, control-mode, streaming, controller, multiplexing, backpressure, handles, replay]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: stream2-converged
    resource: /.design/command/stream2-syn2.gpt-5-6-terra.md
    title: Stream-native tmux control with catalog-resolved handles
    author: ai:gpt-5-6-terra
  - id: stream3-runtime
    resource: /.design/command/stream3.gpt-5-6-terra.md
    title: Stream3 - executable session runtime: permits, transitions, and evidence
    author: ai:gpt-5-6-terra
  - id: stream3-catalog-audit
    resource: /.design/command/stream3.glm-5-2.md
    title: Stream3 - load-bearing operational contracts, the catalog side terra left thin, and the minimum slice
    author: ai:glm-5-2
  - id: stream3-bus-proposal
    resource: /.design/command/stream3-continued.glm-5-2.md
    title: Stream3 continued - the single-threaded multiplexing story, and the contracts Stream3 left implicit
    author: ai:glm-5-2
  - id: stream3-protocol-contracts
    resource: /.design/command/stream3-continued.gpt-5-6-terra.md
    title: Stream3 - protocol contracts for a bounded, attach-ready control session
    author: ai:gpt-5-6-terra
  - id: current-session
    resource: /src/control_mode/session.rs
    title: Current synchronous control-mode session
    author: project
---

# Stream3 alternative - controller-first delivery with a ready-set bus

## Pitch

The selected architecture gives each query and subscription an independently
typed handle with an independently bounded mailbox. That is the correct runtime
ownership model. It is not, by itself, a complete blocking API for a
single-threaded controller: a thread blocked in `panes.recv()` cannot also wait
for `output.recv()`.

This alternative keeps the selected `SchemaCatalog` and `SessionRuntime`, one
positional reply slot, `Draining`, per-source overflow policies, and honest
projections. It changes only the consumer delivery shape:

> A `SessionBus` multiplexes **readiness**, not payloads. It lets one controller
> block until any registered typed source has data, then drain that source using
> its normal typed nonblocking handle API.

The bus is a serious second horse because it tests the product claim that a
reactive tmux controller can consume reply rows, pane output, lifecycle events,
and object-state changes concurrently without requiring a user-managed thread
per handle or an async runtime.

It is not a replacement transport, a new reply-routing mechanism, or a shared
event log. It is an optional delivery facade over the runtime selected in
[`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md).

**Provenance:** `[src]` is verified against the current crate. `[inf]` is a
design decision. `[probe-needed]` needs a prototype before adoption.

---

## 1. The problem it solves

The existing synchronous surface already demonstrates the shape of the issue:
`ControlSession::execute` sends one job and parks the calling thread on a reply
receiver, while a background pump invokes the event callback
([`session.rs`](/src/control_mode/session.rs#L1-L9),
[`session.rs`](/src/control_mode/session.rs#L351-L383)). `[src]`

Stream2 correctly replaces that callback with independent subscriptions and
query row streams. A blocking handle API alone, however, preserves one
limitation:

```rust
let mut panes = session.execute(ListPanes::all())?;
let mut output = session.watch_output(pane_id)?;

// Waiting here prevents this same thread from servicing `output`.
while let Some(pane) = panes.recv()? {
    render(pane);
}
```

There are four possible responses:

| Response | Result | Decision |
|---|---|---|
| Thread per handle | Preserves typed handles but makes application concurrency ambient | reject as the default |
| Require an async runtime | Gives `select!` but changes the crate's current integration model | reject as the default |
| One shared payload queue | Gives one `recv`, but loses typed rows or needs type erasure; a slow consumer flattens per-source backpressure | reject |
| Readiness-multiplexing `SessionBus` | One blocking wait while preserving typed source mailboxes and their policies | prototype as the alternative |

The fourth option is deliberately narrower than a general actor framework. It
does not make user code asynchronous. It gives a single-threaded event loop one
place to wait.

---

## 2. The controller-facing surface

The bus is a single-consumer object. Sources opened through it remain typed, but
are registered as readiness sources.

```rust
let mut bus = session.bus()?;
let mut panes = bus.execute(ListPanes::all())?;
let mut output = bus.watch_output(pane_id)?;
let mut pane = bus.observe_pane(pane_id)?;

loop {
    let lease = bus.recv()?;
    match lease.ready() {
        Ready::Query(key) if key == panes.registration() => {
            while let Poll::Item(pane) = panes.try_recv(&lease)? {
                render(pane);
            }
        }
        Ready::Subscription(key) if key == output.registration() => {
            while let Poll::Item(item) = output.try_recv(&lease)? {
                consume(item);
            }
        }
        Ready::Object(key) if key == pane.registration() => {
            while let Poll::Item(state) = pane.try_recv(&lease)? {
                render_pane_state(state);
            }
        }
        Ready::SessionClosed(close) => break report_close(close),
        Ready::Idle => break,
        Ready::Query(_) | Ready::Subscription(_) | Ready::Object(_) => unreachable!("registered source dispatch"),
    }
    drop(lease); // Requeues this source after every source that became ready.
}
```

```rust
pub struct SessionBus {
    // Single-consumer, non-cloneable readiness multiplexer.
}

impl SessionBus {
    pub fn recv(&mut self) -> Result<ReadyLease<'_>, BusError>;
}

pub enum BusError {
    Closed(SessionCloseReason),
}

pub enum BusSubmitError {
    Full,
    Submit(SubmitError),
}

pub enum Ready {
    Query(RegistrationKey),
    Subscription(RegistrationKey),
    Object(RegistrationKey),
    SessionClosed(SessionCloseReason),
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RegistrationKey { /* opaque slot + generation */ }

pub struct ReadyLease<'bus> { /* borrows the bus until its leased source is returned */ }

impl ReadyLease<'_> {
    pub fn ready(&self) -> Ready;
}

pub enum Poll<T> {
    Item(T),
    Pending,
    End,
}

impl<Row> BusQuery<Row> {
    pub fn registration(&self) -> RegistrationKey;
    pub fn try_recv(&mut self, lease: &ReadyLease<'_>) -> Result<Poll<Row>, BusQueryError>;
    pub fn terminal_outcome(&mut self) -> Option<QueryTerminal>;
}

impl<Event> BusSubscription<Event> {
    pub fn registration(&self) -> RegistrationKey;
    pub fn try_recv(&mut self, lease: &ReadyLease<'_>) -> Result<Poll<Event>, BusSubscriptionError>;
    pub fn terminal_outcome(&mut self) -> Option<SubscriptionTerminal>;
}

impl<T> BusObject<T> {
    pub fn registration(&self) -> RegistrationKey;
    pub fn try_recv(&mut self, lease: &ReadyLease<'_>) -> Result<Poll<ObjectState<T>>, BusObjectError>;
    pub fn terminal_outcome(&mut self) -> Option<ObjectTerminal>;
}
```

`ReadyLease` is a no-op lease for `Ready::Idle` and `Ready::SessionClosed`; for
a source readiness token it owns the temporary `Leased` state described in §3.
Its lifetime borrows `SessionBus` mutably, so a second `recv` cannot hide a
still-readable first leased source. `BusQueryError`, `BusSubscriptionError`, and
`BusObjectError` preserve the source's ordinary typed error plus
`BusLeaseError::Revoked` for a removed, finished, or session-closed lease.

`BusQuery`, `BusSubscription`, `BusObject`, and `ReadyLease` are `!Send + !Sync`
in the first design. `try_recv` validates that its passed lease names the same
slot and generation as the handle before it touches the mailbox. This makes a
bus controller deliberately single-threaded and prevents a direct poll, an old
lease, or a second thread from stealing data from the source.

The bus has no `Delivery::Query { row: Box<dyn Any> }` variant. Heterogeneous
typed query results cannot be carried in one Rust enum without erasure, a
consumer-defined sum type, or dynamic downcasts. A readiness token preserves the
type relationship: `BusQuery<Pane>::try_recv` still returns `Pane`.

`try_recv` returns `Pending` only when its mailbox is empty. `End` is normal
completion. Query and subscription errors remain typed `Result` failures. A
valid readiness token carries a generational `RegistrationKey` and guarantees
the source is readable when the bus issues it. The first typed drain under a
valid lease therefore cannot return `Pending`; later drains using that same lease
normally return `Pending` after they consume the final buffered item. A revoked
or generation-mismatched lease returns `BusLeaseError::Revoked`, never
`Pending`. Object watches have the same typed drain contract: they yield
`ObjectState<T>`, including `Gone`, followed by `End` when their lifecycle stream
finishes. The controller dispatches every registered source or explicitly
cancels it. Ignoring a leased source does not lose it: its lease drop requeues
it, which intentionally exposes a controller that is not servicing its work.

The direct skin may expose `PendingOutputWatch::wait_ready()` because a caller
has no other source to wait on. In bus mode, `watch_output` returns a registered
`BusSubscription<OutputItem>` immediately: it yields no output until its
management transition succeeds, but does not make the controller block outside
`bus.recv`. Failure to enable appears as that subscription's typed terminal
error. This avoids filling a concurrently started query mailbox while a
single-threaded controller waits solely for output setup. `[inf]`

`execute_collect` stays outside the bus. It is the request/response path for a
caller that does not need to concurrently drive other sources. A bus controller
consumes query rows as `Ready::Query` deliveries instead of blocking the event
loop in collection. `[inf]`

---

## 3. Runtime shape

The alternative changes the final delivery hop only.

```mermaid
flowchart LR
    Tmux[tmux -C] --> Reader[bounded stdout reader]
    Reader --> Runtime[SessionRuntime]
    Runtime --> Writer[one positional writer]
    Writer --> Tmux

    Runtime --> Q[per-query typed mailbox]
    Runtime --> S[per-subscription typed mailbox]
    Runtime --> O[object-state mailbox]
    Q & S & O --> ReadySet[SessionBus ready set]
    ReadySet --> Controller[single-threaded controller]
```

`SessionRuntime` continues to:

- resolve intent through `SchemaCatalog`;
- enforce request permits, one reply block, and `Draining`;
- own event fan-out, output demand, projection evidence, and lifecycle;
- apply `Close`, `ReportGap`, or `Latest` to the source mailbox; and
- terminalize every source on session death.

Readiness is **level-triggered**, not an edge notification. A bus-mode source is
either `Idle`, `Ready` (linked into the ready list), or `Leased` (returned by
`bus.recv`, awaiting the lease drop). A source is `Ready` or `Leased` exactly
while its mailbox has a data item or terminal record. Every bus registration,
mailbox mutation, and `try_recv` operation uses one lock order: `BusState`
first, then that source's mailbox. The operation updates the mailbox and source
state before releasing either lock. This is the required lost-wakeup rule.

```text
empty -> nonempty while Idle: link the source once at the ready-list tail; wake the bus
empty -> nonempty while Leased: retain Leased; its later drop requeues it
nonempty -> nonempty: retain its Ready node or Leased state
terminal while Idle: link the source once at the ready-list tail; wake the bus
nonempty -> empty while Ready: unlink the source node before releasing the mailbox lock
nonempty -> empty while Leased: retain Leased; its drop changes it to Idle
terminal consumed: mark Finished, release source slot, and invalidate its lease
removed: unlink Ready or invalidate Leased, increment generation, release its slot
session close: clear payload, write typed session terminal, unlink Ready or revoke Leased
```

The bus stores a fixed-capacity intrusive `ReadySet`, not a payload queue:

```rust
struct BusState {
    ready: IntrusiveReadyList,
    registrations: Slab<Registration>,
    terminal: BusTerminal,
    active_sources: usize,
    wait: Condvar,
}

struct Registration {
    source: SourceId,
    generation: u64,
    state: RegistrationState,
}

enum RegistrationState { Idle, Ready(ReadyLink), Leased, Revoked, Finished }
enum BusTerminal {
    Open,
    ClosePending(SessionCloseReason),
    CloseReported(SessionCloseReason),
}
```

Every registration owns at most one ready-list node. The list can unlink that
node in constant time when its mailbox becomes empty, so repeated
empty/nonempty cycles cannot accumulate stale IDs. A `Ready` token carries that
registration's opaque slot and generation; a handle validates both before it
drains. Bus registration consumes one fixed metadata slot from
`SessionBudget::bus_sources`, whose configured maximum must not exceed the sum
of request, subscription, and object-watch admission limits. If no slot is
available, `bus.execute`, `bus.watch_*`, and `bus.observe_*` return
`BusSubmitError::Full` before submitting underlying runtime work. Dropping a
source releases the slot, so later registration is permitted with a new
generation. Bus methods reserve this slot before they submit the underlying
operation. Under the same `BusState -> SourceMailbox` lock order, they create
the source mailbox and its `Idle` registration before publishing the runtime
submit message; the first reply row or terminal therefore always has a
registered readiness target. Any later `SubmitError` rolls back the source
mailbox, ready membership, and slot reservation in the same call. The ready set
therefore has an explicit finite allocation bound independent of payload-byte
accounting. `[inf]`

### 3.1 Fairness rule

`bus.recv()` takes one valid registration from the head of the ready set and
marks it `Leased`; it does not drain payload. `ReadyLease::drop` checks the
mailbox under the same lock protocol. If the same slot and generation are still
`Leased`, drop re-links a readable source at the tail, after every source that
became ready during the lease, or changes an empty source to `Idle`. If the
source was removed, finished, or reused, drop does nothing. An ignored source is
therefore not lost, and a newly ready output source runs before an older query
source is selected again. If the bus is `Open` with no active registrations,
`bus.recv()` returns `Ready::Idle` immediately rather than blocking. If it is
closed, it returns `SessionClosed` once and then `BusError::Closed` on every
later call.

Consuming normal `End` or a typed terminal error marks the registration
`Finished`, decrements `active_sources`, frees its bus slot, and records the
outcome in the typed handle. A retained completed handle returns the same local
`End` or terminal outcome without requiring another lease. Thus a controller
with no live registrations receives `Ready::Idle` rather than waiting forever.

This is round-robin fairness among ready sources. A high-volume output source
cannot monopolize the controller merely because it has more queued chunks than
a query has rows. The controller may intentionally drain more than one item
after receiving a readiness token, but that is an explicit application choice,
not a hidden bus policy. `[inf]`

### 3.2 Ownership and cancellation

A source belongs to exactly one delivery mode at a time:

| Source mode | Consumer method | Rule |
|---|---|---|
| Direct | `handle.recv()` | Existing single-consumer handle semantics |
| Bus | `bus.recv()` plus `handle.try_recv()` | Bus owns readiness; the handle remains typed but must not call blocking `recv()` |

Dropping a `BusQuery` or `BusSubscription` uses the selected runtime's existing
RAII cancellation path. The runtime removes the source mailbox, releases its
permit, unlinks its ready node, and invalidates its registration. Dropping the
bus cancels all still bus-owned sources through that same path. It is therefore
impossible to leave a live source with no delivery owner. A future explicit
`Bus::into_handles()` may transfer sources to direct mode, but it is not part of
the first alternative because it requires an atomic ownership handoff and a new
direct-consumer wake protocol. `[inf]`

On session death, the runtime sets `BusTerminal::ClosePending(reason)` while
holding the bus lock. For every source it clears queued payload, writes a typed
session terminal, unlinks a `Ready` node, and changes a `Leased` registration to
`Revoked`; an outstanding lease can then yield only `BusLeaseError::Revoked` and
its drop cannot requeue anything. The runtime wakes all waiters. The first
`bus.recv()` changes that state to `CloseReported(reason)` and returns
`Ready::SessionClosed(reason)`. Subsequent calls return `BusError::Closed(reason)`
immediately and never block. This deliberately abandons queued pre-close payload
through the bus: a dead control session cannot promise that buffered rows/output
form a useful continued stream. It does **not** abandon terminal facts. After a
bus close, each retained bus handle may call `terminal_outcome()` without a lease
to obtain its typed `SessionClosed` result exactly once. The bus itself has one
unambiguous terminal outcome, while direct and bus modes retain terminal parity.
[inf]

---

## 4. Backpressure is the decision gate

The bus must not become a convenient name for a global untyped buffer. It is
adoptable only if it preserves these source-local semantics:

| Source | Existing selected policy | Bus requirement |
|---|---|---|
| Query row stream | terminal `ConsumerTooSlow`, then `Draining` | query overflow terminates only that query; other ready sources remain usable |
| Lifecycle/layout event | `Close` | the subscription terminalizes; it does not close the bus or unrelated sources |
| Pane output | `ReportGap` | gap remains attached to the output source and arrives between that source's chunks |
| Replaceable telemetry | `Latest` | replacement happens in that source mailbox before readiness routing |
| Session death | broadcast terminal | `SessionClosed` wakes the bus exactly once; individual handles expose their terminal state |

The ready set contains only IDs and generations. It never accounts for payload
bytes, holds decoded rows, or changes the session's aggregate delivery budget.
All byte accounting remains at the source mailbox, where the stream family and
its overflow policy are known. `[inf]`

This is the main correction to the initial `SessionBus` sketch in
[`stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md):
a single bus **payload** queue would make per-source `Close` and `ReportGap`
awkward or impossible to enforce. A ready set does not.

---

## 5. Complexity and cost

### 5.1 Relative to the current crate

The current crate has a single unbounded reader/pump channel, a blocking
`execute`, and one callback `Handler`
([`session.rs`](/src/control_mode/session.rs#L31-L43),
[`session.rs`](/src/control_mode/session.rs#L146-L157),
[`session.rs`](/src/control_mode/session.rs#L351-L383)). `[src]`

Moving from that implementation to either selected Stream3 or this alternative
is **high complexity**: it requires streaming reply producers, explicit framing
ownership, bounded byte-aware queues, terminal records, subscription routing,
and replay. The bus does not materially change that base cost; it cannot be
meaningfully introduced before a source already has a typed mailbox.

### 5.2 Incremental cost after the selected runtime exists

| Addition | Difficulty | Why it is difficult |
|---|---|---|
| Source IDs and registration generations | low | Pure runtime bookkeeping, but must avoid stale wake tokens after cancellation |
| Bounded ready set and blocking wake | medium | Requires lost-wake-safe mutex/condition or async-waker coordination, plus exact session-close behavior |
| `try_recv` for every handle | medium | Every mailbox needs a nonblocking typed terminal/data state, not only a blocking receiver |
| Round-robin dispatch | medium | Must not let one hot source starve a terminal or a sparse query |
| Bus/direct exclusive ownership | medium | Must prevent two consumers from taking rows from one source |
| Bus drop behavior | medium | Cancellation is simple; ownership handoff is substantially harder |
| Payload-carrying `Delivery` enum | high and undesirable | Requires type erasure or pushes dynamic typing onto callers |
| Shared bus payload queue | high and undesirable | Recreates global backpressure and weakens source-specific overflow policies |

The crucial conclusion is that the readiness bus is a **moderate additive
complexity after Stream3**, but a poor starting point for the current code. It
should share the same runtime and replay harness rather than fork the design.

### 5.3 Complexity that stays out of scope

- It does not introduce a public async runtime.
- It does not make a bus a general multi-consumer pub/sub system.
- It does not promise payload ordering across unrelated tmux sources; only the
  per-source order and fair readiness selection are specified.
- It does not give a request/event causal relation.
- It does not solve reattach. A dead session wakes the bus and remains terminal
  under the initial lifecycle model.

---

## 6. Falsifiable prototype

Build the alternative beside the first selected streaming slice, using the same
`ReplayTransport` and source mailboxes. The prototype has one query source and
one output subscription source.

```text
1. Attach and reach a capability-ready session.
2. Open ListPanes and one pane-output watch through SessionBus.
3. Replay: begin query, pane row, output chunk, pane row, query end.
4. Drive only bus.recv plus typed try_recv; create no application thread.
5. Replay an output overflow, query cancellation, output close, bus drop, and
   session EOF.
```

The alternative passes only if:

- the controller receives both pane rows and output on one thread;
- each source's values retain order;
- an output overflow produces an `OutputGap` without terminating the query;
- a query overflow or cancellation enters normal `Draining` without closing the
  output subscription;
- a cancelled source leaves no usable stale registration;
- session closure wakes a blocked `bus.recv` exactly once; and
- replay gives the same per-source terminal outcomes in direct and bus modes.

The replay suite also includes these ready-set-specific traces:

| Trace | Required assertion |
|---|---|
| Receive a query readiness token, deliberately do not drain it, then deliver output | output is observed before the query is selected again; the query is not lost |
| Consume the last query row while the runtime concurrently enqueues another | the mailbox remains linked when nonempty; the next `bus.recv` cannot block indefinitely |
| Repeatedly lease, drain, and re-fill one source | registration metadata remains within `bus_sources`; no stale-token accumulation |
| Lease a source, cancel it, reuse its slab slot, then drop the old lease | old generation is rejected; the new source is not drained, cancelled, or requeued by it |
| Fill `bus_sources`, attempt another registration, then drop one source | extra registration returns `BusSubmitError::Full`; releasing a source permits exactly one replacement |
| Register a source whose first row or terminal arrives immediately; then fail a later submission | first delivery has a ready registration; failed submission rolls back its mailbox, ready state, and slot |
| Drop a bus with live query and output registrations | both sources enter their normal cancellation/terminal paths; no mailbox remains bus-owned |
| Call `bus.recv` twice after session death | first returns `SessionClosed`; second returns `BusError::Closed` without blocking |
| Session EOF with buffered source payload | bus abandons payload, returns `SessionClosed`, and each retained source exposes typed `SessionClosed` through `terminal_outcome()` |
| Lease a buffered source, then receive session EOF before lease drop | old lease returns `BusLeaseError::Revoked`, cannot yield payload, and cannot requeue on drop |
| Consume normal/failed terminal outcomes from every source, then call `bus.recv` | finished registrations release capacity and `bus.recv` returns `Idle` without blocking |
| Overflow or cancel a query, consume its bus terminal, then submit before and after its trailing `%end` | the bus slot may release at terminal consumption, but the request permit releases only after `Draining` reaches the wire terminator |
| Producer enqueues between a consumer's empty check and its wait | the shared bus/mailbox lock protocol retains or wakes the source; no ready source is missed |
| Close lifecycle subscription, overflow `Latest` telemetry, and finish an object watch | each source reaches its declared typed terminal/data result without closing unrelated bus sources |

Reject the bus if either of these occurs:

- preserving source-local overflow policies requires a hidden bus payload queue;
- the readiness-plus-typed-drain API is less comprehensible in a controller than
  a small async adapter; or
- ownership/cancellation races require a second routing model rather than a
  thin delivery facade.

---

## 7. Decision rule

The selected handle-first architecture remains the baseline. `SessionBus` is
accepted only as an additive controller facade after the replayed runtime proves
one reply stream, one output stream, bounded source mailboxes, and terminal
delivery.

If the prototype passes, retain both delivery skins:

- direct typed handles for batch callers, dedicated consumer threads, and async
  adapters;
- a ready-set bus for blocking single-threaded controllers.

If it fails, keep the selected runtime unchanged. The failure would be useful:
it would establish that the runtime-neutral blocking surface needs a standard
async adapter, not a bespoke controller multiplexer. Either outcome tests the
central product requirement more directly than debating handle ergonomics in a
document.

---

## 8. References

- [`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md)
  - selected `SchemaCatalog` and `SessionRuntime` architecture.
- [`stream3.gpt-5-6-terra.md`](/.design/command/stream3.gpt-5-6-terra.md) -
  bounded runtime state machine and source mailbox contracts.
- [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) - catalog-side
  completion and pruned minimum slice.
- [`stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md)
  - original single-threaded multiplexing challenge.
- [`stream3-continued.gpt-5-6-terra.md`](/.design/command/stream3-continued.gpt-5-6-terra.md)
  - attach-ready, strict-framing, and replay contracts this alternative retains.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) - current
  synchronous reader/pump/handler topology.
