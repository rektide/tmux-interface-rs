---
type: Design act (selection within open seams)
title: "control2 design — picking a route through the orientation's open seams"
description: A first design act for the control2 wave. The orientation docs (lay-of-the-land.md, tmux-protocol.md) deliberately refused to select within the nine open seams they surfaced. This act selects: it re-encodes the wave's directive (read the control2 wave, assess, draft an act), applies the command-number-demux correction from the protocol probe, adopts the sans-IO-on-both-sides framing, and picks within each open seam with a justification, a falsifiable claim, and a cost. Produces interface-level type sketches for the two sans-IO cores (framing + mailbox), the Notify seam, the drivers, the catalog facets, and the consumer handles; restates the build order under demux + sans-IO; and names what v1 explicitly defers. Written independently against the orientation and the canonical prior wave (stream2-syn2, stream3) — not polling other control2 acts.
resource: /.design/control2/design.glm52.md
tags: [design, control-mode, sans-io, command-number-demux, catalog, runtime, mailbox, notify, build-order, selection]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-31T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-31
sources:
  - id: orientation-lay
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — where the control-mode design stands, and what is open"
    author: ai:glm-5-2
  - id: orientation-protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol: what we actually work with"
    author: ai:glm-5-2
  - id: converged-syn2
    resource: /.design/command/stream2-syn2.glm-5-2.md
    title: "Stream2 converged synthesis — catalog + runtime split, honest projections"
    author: ai:glm-5-2
  - id: stream3-loadbearing
    resource: /.design/command/stream3.glm-5-2.md
    title: "Stream3 — the load-bearing nine, the catalog side, the minimum slice"
    author: ai:glm-5-2
  - id: src-parser
    resource: /src/control_mode/parser.rs
    title: Current sans-IO line dispatcher; positional slot, throws away command number
    author: project
  - id: src-notification
    resource: /src/control_mode/notification.rs
    title: Current typed notification surface + NotificationSet interest mask
    author: project
  - id: src-session
    resource: /src/control_mode/session.rs
    title: Current sync transport; one in-flight slot, blocking execute, unbounded channel
    author: project
---

# control2 design — picking a route through the orientation's open seams

## 0. What this act was asked to do

**Re-encoded directive:** the human asked me to read the control2 wave
documents, assess them, and come up with a draft act. The two documents in
`.design/control2/` are orientation work:
[`lay-of-the-land.md`](lay-of-the-land.md) and
[`tmux-protocol.md`](tmux-protocol.md). The orientation is deliberately
**non-prescriptive**: §9 of `lay-of-the-land.md` lists nine things it
explicitly refuses to decide. That refusal was the orientation's
discipline — its whole point was to stop the wave's failure mode of
accreting specification around unexamined assumptions.

An **act** is the next move: it takes the orientation's map and picks a
route. So this act's job is to **select within the open seams** the
orientation surfaced, apply the two reshaping findings the orientation
established (command-number demux, sans-IO on both sides), and produce
something concrete enough to falsify — interface-level type sketches, a
build order, and a deferral list. Other models will write their own acts;
a later synthesis will compare and cross-review.

**Provenance / independence note:** per wave discipline I am writing this
without reading other control2 acts (none exist yet at the time of
writing). I work from the orientation docs and the canonical prior-wave
documents they cite as load-bearing
(`stream2-syn2`, `stream3`, `stream3-continued`). Where I disagree with a
prior-wave choice, I name it.

**Legend** (extends the orientation's):

- `[src]` — verified against the current crate this session.
- `[probe]` — verified against tmux 3.6; see
  [`tmux-protocol.md`](tmux-protocol.md).
- `[wave]` — established by the `.design/command/` wave.
- `[sketch]` — a proposed interface shape, not a finalized signature.
  Sketched types are targets for the next act / synthesis to refine.
- `[pick]` — a selection within an open seam, made by this act.
- `[defer]` — explicitly out of v1 scope; named so it can be promoted
  with a trigger rather than rediscovered.

---

## 1. Bottom line up front

1. **The orientation is right, and I adopt its two reshaping findings whole.**
   Command-number demux (`tmux-protocol.md §2,7`) dissolves the positional
   slot. Sans-IO on both runtime and consumer sides
   (`lay-of-the-land.md §4`) dissolves `SessionBus` and the
   "blocking-recv-canonical" lock-in. I do not relitigate either.

2. **Each open seam gets a `[pick]`.** The summary table is §2; the
   per-seam justification is §3. The short version: serialize
   **submission** in v1 (permits = 1) but make the core demux-capable so
   promoting to N is a config change; one reader driver + one writer
   driver; `enum NotifyHandle { Condvar, Waker }` (closed, alloc-free,
   keeps async types out of sync builds); one `SchemaCatalog` with named
   **facets**, not separate catalogs; async `Stream` and sync `recv` are
   equally-thin wrappers over a shared sans-IO mailbox core (neither
   canonical).

3. **Two sans-IO cores, not one.** A `FramingCore` (pure line grammar →
   emits `FramingOutcome` carrying the command number) and a
   `MailboxCore<T>` (per-handle queue + terminal + cancel slot, shared
   `Arc<Mutex<…>>` between runtime and consumer). The runtime composes
   them. This split is the seam that makes the 2×2 driver matrix work.

4. **The build order is six slices, restated under demux + sans-IO.**
   Slice **F** (foundation: the two cores + Notify + drivers) precedes
   the orientation's A/B/C/D; slice **E** (schema generation) stays last.
   F is the new work the §4 reframing creates; A–D are the prior wave's
   contracts re-hosted on the new foundation.

5. **v1 defers five things with named triggers**, not silent omissions:
   pipelining depth > 1; `Collection` subscription scope; reattach;
   schema generation; write-side/bidirectional replay. Each has a
   promotion condition in §6.

6. **The contract most likely to falsify in v1 is output-demand under a
   second tmux client** (`lay-of-the-land.md §7.4`, `[probe-needed]`).
   v1 implements the local state machine and is **honest about its
   local-only view**; it does not pretend to defend against multi-client
   races the protocol gives no tool for.

---

## 2. The selections, in one table

| seam (`lay-of-the-land.md §`) | options on the table | this act's `[pick]` | one-line why |
|---|---|---|---|
| §7.1 worker topology | 1 driver / 2 drivers / 3 drivers | **2 drivers: reader + writer** (threads for sync, tasks for async), one sans-IO runtime core | read/write are independent under pipelining; one thread would serialize independent pipe waits |
| §7.2 pipelining depth | permits = 1 / permits = N / unbounded | **permits = 1 in v1; core is demux-capable** | demux is about correctness, not throughput; N=1 avoids the memory/backpressure question in v1 while harvesting the §3 correction |
| §7.3 subscription scope algebra | Object / Collection / Global; enumerative vs predicate | **Object + Global in v1; `Collection` as a predicate, deferred** | the namesake "watch pane %5" is Object; "any %layout-change" is Global; cross-pane-in-window is real but not the forcing function |
| §7.4 output demand | local-only state machine / defend multi-client | **local `OutputDemand` SM, documented as local-view** | protocol gives no tool to defend multi-client; honesty over false protection |
| §7.5 lifecycle / reattach | terminal Dead / `Dead{recoverable}` + reattach | **type permits reattach; v1 does not implement it** | reattach is `[probe-needed]` and the protocol offers no correlation; the type shouldn't foreclose it, the impl shouldn't fake it |
| §7.6 schema generation (slice E) | generate from catalog / hand-write | **defer (slice E, unchanged)** | follows the minimum slice, not a prerequisite |
| §7.7 migration | preserve `execute_collect` / break / shim | **`execute_collect` ergonomic default + thin compat shim over the new core** | most call sites are collect; preserve the easy path, accept breaks for power features (crate <1.0) |
| §7.8 Notify shape | trait object / enum / Waker-everywhere | **`enum NotifyHandle { Condvar(Arc<(Mutex<()>, Condvar)>), Waker(Waker) }`** | closed over 2 modes, alloc-free, devirtualizable, keeps async types out of sync builds |
| §7.9 command abstraction | catalog substrate + feed / generate builders | **catalog is substrate; existing builders emit `Invocation` and look up reply decoder in v1; generation is slice E** | preserves ergonomic surface; lets generation replace it incrementally |
| §5 catalog philosophy | one catalog / several composing | **one `SchemaCatalog` with named facets per entry** | all facets key off operation/event identity; splitting forces a join at every lookup |
| §6 consumer surface | sync canonical / async canonical / neither | **neither canonical; both thin wrappers over the sans-IO mailbox core** | the core is primary; sync single-threaded multiplexing is "use the async wrapper", not a bespoke bus |

---

## 3. The picks, justified

### 3.1 Worker topology: two drivers `[pick]`  `[wave §7.1]`

The protocol **decouples submission from processing**
([`tmux-protocol.md §3`](tmux-protocol.md)): a client may write the next
command while a reply is still streaming. That decoupling maps directly
onto two independent drivers around one sans-IO runtime core:

- a **reader driver** that pumps tmux stdout into `FramingCore` and
  dispatches outcomes to the runtime;
- a **writer driver** that drains the runtime's outbound byte queue into
  tmux stdin.

Under sync these are two threads; under async, two tasks. One driver
would force read and write to share a wait, serializing independent pipe
operations; three (the terra stream3 split into reader/writer/scheduler)
folds the scheduler into the runtime core, which is already where it
belongs under sans-IO.

**Falsifiable claim:** under v1 (permits = 1), reader and writer never
contend on the same lock for a body line — the reader pushes to a
mailbox, the writer drains a separate outbound queue. If profiling shows
the writer sleeping while the reader has output to deliver (or vice
versa) because of a shared lock, the topology is wrong.

**Cost:** two threads/tasks per session, and the lock discipline to keep
the reader path and writer path on separate locks (see §4.3).

### 3.2 Pipelining depth: permits = 1 in v1, demux-capable core `[pick]`

The §3 correction is that demux is **possible**; this pick is that it is
**not yet exercised**. Conflating "the core can demux" with "v1
pipelines N deep" imports a memory liability (unbounded in-flight
buffers), a backpressure policy (block the writer? reject the submit?),
and a fairness question — none of which the forcing use cases demand.

So: the runtime accepts **one submission at a time** (permits = 1), but
the framing/routing core routes by command number, not by position. This
harvests every consequence of the §3 finding without importing
throughput's problems:

- no positional slot — free at submit, route the reply by number;
- cancel is "stop caring" — the body still flows, drain and discard;
- the `Draining` state's *intent* (no misrouting) survives by a
  different mechanism (route by number), as the orientation's footnote

  already noted.

Promoting to N is then a **config change** (raise the permit count) +
**one policy decision** (backpressure on exhaustion), not a redesign.

**Falsifiable claim:** under permits = 1, a consumer observes no
behavioral difference from today's positional runtime **except** (a)
cancellation no longer blocks the slot until terminator, and (b) a
dropped handle's reply is drained-and-discarded, not misrouted.

### 3.3 Subscription scope: Object + Global in v1, `Collection` deferred `[pick]`

The namesake use case
([`stream.md §3`](/.design/command/stream.md), "watch pane %5") is
**Object** scope. "Tell me about any `%layout-change`" is **Global**.
Both are forcing and both are cheap. `Collection` — "any `%output` for a
pane in window @3" — is real but **not the forcing function**, and its
algebra (predicate vs enumerative, compose vs flatten) deserves its own
act. v1 implements:

```rust
[sketch]
pub enum FreshnessScope {
    Object { id: ObjectId },        // pane %5, window @3, session $1
    Global,                          // any event of this kind
    // Collection { predicate: ScopePredicate },  // [defer] v2
}
```

**Trigger to promote `Collection`:** a concrete interface-control
consumer that needs cross-pane-in-window or cross-session scoping and
for which `Global` + client-side filter is measurably too lossy/late.

### 3.4 Output demand: local state machine, honest about its view `[pick]`  `[probe-needed]`

`refresh-client -f no-output` is **client-local**
([`tmux-protocol.md §5`](tmux-protocol.md)). v1 implements the
`OutputDemand` state machine
(`Disabled / Enabling / Enabled / Disabling`) and **documents on the
type** that it reflects this client's demand, not the server's. It does
not pretend to defend against a second client toggling its own flag; the
protocol provides no observation of that.

The probe that remains open
([`lay-of-the-land.md §7.4`](lay-of-the-land.md)): does a second
client's toggle corrupt *this* client's `%output` stream? If yes, the
local SM is correct for the local view but the local view does not
predict server behavior — and the consumer surface must surface that as
an `OutputGap`-class terminal, not hide it.

**Falsifiable claim:** with one client, `OutputDemand` transitions are
deterministic and reversible; `%output` arrives iff the local view is
`Enabled`. With two clients, all bets are off and the type says so.

### 3.5 Lifecycle: type permits reattach, v1 doesn't implement it `[pick]`

The protocol gives **no re-attach correlation**
([`tmux-protocol.md §6`](tmux-protocol.md)): a new control client starts
the command counter over with nothing on the wire tying it to the old.
So v1 treats session close as terminal **in impl**, but the **type**
carries `Dead { recoverable: Recoverability }` so a future wave can add
reattach without a breaking type change.

**Trigger to promote reattach:** either (a) a probe shows tmux preserves
enough server state across a control-client crash to make reattach
meaningful, **and** (b) we accept "reattach is best-effort, no
correlation to the dead client's in-flight request" as a contract.

### 3.6 Migration: `execute_collect` stays ergonomic; thin compat shim `[pick]`

Most existing call sites are `ControlSession::execute -> Reply` — a
collect. The new surface's `execute_collect` maps to "drive the mailbox
core until terminal, materialize the rows." That is the **same** code
path the streaming consumer uses, just driven synchronously to
completion. So:

- `execute_collect` is the **ergonomic default** — most call sites
  change only their import path;
- a **thin compatibility shim** runs the old sync `execute` over the new
  streaming core for the long tail;
- **power features** (streaming, subscriptions, sans-IO mailbox access)
  are the new surface; breaks there are accepted (crate <1.0).

### 3.7 Notify shape: an enum, not a trait object `[pick]`

The Notify seam
([`lay-of-the-land.md §4.2, §7.8`](lay-of-the-land.md)) connects the
runtime's push to the consumer's wait. Three options were on the table:

| option | alloc per mailbox | indirection | pulls async types into sync? | extensible |
|---|---|---|---|---|
| `Box<dyn Notify>` | yes (boxed) | vtable | no | yes |
| `enum NotifyHandle` | no | match (devirtualizable) | **only if Waker arm is constructed** | no (closed) |
| `Waker` everywhere | no | vtable (Waker's own) | **yes** | yes |

The `[pick]` is the **enum**. The two notify modes are closed (sync
condvar vs async waker); there is no plausible third party implementing
`Notify`. An enum is alloc-free, the compiler can devirtualize the
match, and — critically — a sync-only consumer never constructs the
`Waker` arm, so `std::task` stays out of its build. The cost is
closedness: if a third mode ever arises, promote to a trait then. That
promotion is mechanical.

```rust
[sketch]
pub enum NotifyHandle {
    /// Sync consumer: recv() parks on the condvar; push signals it.
    Condvar(Arc<(Mutex<()>, Condvar)>),
    /// Async consumer: poll_next registers a Waker; push calls wake().
    Waker(std::task::Waker),
}

impl NotifyHandle {
    pub fn notify(&self) {
        match self {
            NotifyHandle::Condvar(c) => { let m = c.0.lock().unwrap(); c.1.notify_all(); drop(m); }
            NotifyHandle::Waker(w) => w.wake_by_ref(),
        }
    }
}
```

**Lost-wakeup invariant (load-bearing):** every push that transitions
the mailbox empty→nonempty (or appends to its terminal record) MUST call
`notify()` **while holding the mailbox lock**. Every `recv`/`poll_next`
that finds empty+nonterminal MUST install/register its NotifyHandle
**then re-check the condition under the same lock** before parking. The
"install then recheck" closes the race. This is the single subtle
invariant of the consumer seam; it gets a dedicated replay test (§7).

### 3.8 Command abstraction: catalog is substrate, builders feed it `[pick]`

The crate today has rich command builders (`NewSession`, `SplitWindow`,
…). The wave's catalog treats operations as
`{ invocation, reply_spec, availability }`. The relationship in v1:

- existing builders gain an `into_invocation()` that emits an
  `Invocation { format, args }`;
- the catalog's `Operation` declares how to **decode** that operation's
  reply;
- submit = `(invocation, reply_decoder)` → runtime.

v1 does **not** generate builders from catalog declarations (that is
slice E, `[defer]`). It wires the existing hand-written builders to emit
`Invocation` and to look up their reply decoder in the catalog. This
preserves the ergonomic surface today and lets generation replace it
incrementally tomorrow, one operation at a time.

---

## 4. The resulting architecture, sketched

### 4.1 The two sans-IO cores

**`FramingCore`** — pure line grammar. Holds the `OutsideBlock` /
`InBlock` switch (mandatory;
[`tmux-protocol.md §4, §7`](tmux-protocol.md)) but the `InBlock` state
now **carries the command number**, not a singleton sink. It emits a
small borrowed outcome per line; it does no runtime work.

```rust
[sketch]
/// Borrowed, alloc-free per line. The runtime matches on this.
pub enum FramingOutcome<'a> {
    Continue,
    Begin  { command_number: u64, flags: u64 },
    Body   { command_number: u64, line: &'a str },
    End    { command_number: u64 },
    Error  { command_number: u64, message: &'a str },
    Notification(Notification),   // owned; low-volume path
    Output(OutputRef<'a>),        // borrowed; high-volume path — see note
    Exit(Option<&'a str>),
}

pub struct FramingCore {
    state: FramingState,
}
enum FramingState {
    OutsideBlock,
    InBlock { command_number: u64 },
}

impl FramingCore {
    pub fn handle_line<'a>(&mut self, line: &'a str) -> FramingOutcome<'a> { … }
}
```

**Deliberate change from the current parser:** [`parser.rs`](/src/control_mode/parser.rs)
routes each line **inline** to a `&mut dyn Handler` / the singleton
`BodySink`, with "no intermediate `Frame` enum" as a stated goal
(`parser.rs:1-6`). Under the sans-IO split that inline routing is no
longer right: the framing core must not do runtime work (push to a
mailbox), and the routing decision is now **data-dependent on the
command number**, which must be parsed before the route is known. A
small borrowed `FramingOutcome` is the idiomatic sans-IO answer; it is
one `match` per line and carries no heap allocation (the `&'a str` borrows
into the caller's line buffer).

**Zero-copy `%output`:** the high-volume path is `%output %5 \015…`, and
the namesake use case ("watch pane %5") is exactly that path. The
current parser allocates a `PaneOutput { pane_id: String, data: Vec<u8> }`
per output (`parser.rs:144-154`). `OutputRef<'a>` borrows the escaped
form and defers octal decoding into a caller-supplied reuse buffer, so
the steady-state output loop is allocation-free. Decoding to owned
`PaneOutput` remains available for consumers that want ownership.

**`MailboxCore<T>`** — the per-handle shared queue, terminal record, and
cancel slot. Shared `Arc<Mutex<MailboxCore<T>>>` between runtime (pushes)
and consumer (recvs). Knows nothing about sync vs async; that's what
`NotifyHandle` is for.

```rust
[sketch]
pub struct MailboxCore<T> {
    queue: VecDeque<T>,            // bounded: items + bytes
    bytes: usize,
    terminal: Option<Terminal<T>>, // Once set, recv returns it forever
    cancel_requested: bool,        // shared cancellation fact
    notify: Option<NotifyHandle>,  // installed by the consumer
    limits: MailboxLimits,
}

pub enum Terminal<T> {
    Completed,
    Failed(SessionError),
    Cancelled,
    ConsumerTooSlow,
    SessionClosed { recoverable: Recoverability },
    OutputGap,                     // %output stream broke the local contract
}

impl<T> MailboxCore<T> {
    /// Runtime side. Holds the lock; notifies on empty->nonempty.
    pub fn push(&mut self, item: T) -> PushResult { … }
    pub fn terminate(&mut self, t: Terminal<T>) { … }
    /// Consumer side. The wrapper (sync recv / async poll_next) drives this.
    pub fn try_recv(&mut self) -> RecvResult<T> { … }
    pub fn install_notify(&mut self, n: NotifyHandle) { … }
}
```

### 4.2 The runtime composes the cores

`RuntimeCore` owns the `FramingCore`, the pending-reply map (keyed by
command number), the permit account, the projection store, and the
`OutputDemand` state. It is driven by the two drivers. It is **also**
sans-IO: the drivers feed it bytes/lines and take outbound bytes; it
does not perform I/O.

```rust
[sketch]
pub struct RuntimeCore {
    framing: FramingCore,
    pending: HashMap<u64, JobSlot>,     // keyed by command number
    next_command_number: Option<u64>,   // learned from the first %begin
    permits_available: usize,           // v1: 1
    outbound: VecDeque<Outbound>,       // drained by the writer driver
    projections: ProjectionStore,
    output_demand: OutputDemand,
    // subscriptions: HashMap<SubscriptionId, (EventSpec, Handle)>,
    state: RuntimeState,                // Spawned -> ... -> Live -> Dead
}
```

The `next_command_number` is **learned from the first `%begin`** (the
startup block) rather than assumed: it lets the runtime correlate
submitted commands to their replies without trusting a counter that
might start at any value ([`tmux-protocol.md §2`](tmux-protocol.md): the
counter is monotonic but its start is server-defined).

### 4.3 Lock discipline (the two-driver invariant)

Reader and writer must not contend on a single lock for a body line, or
the two-driver topology loses to a single thread. The discipline:

- the **reader** takes `MailboxCore` locks (one per handle) to push
  rows — these are per-handle, fine-grained;
- the **writer** takes the `outbound` queue lock (one per runtime) to
  drain — this is separate from any mailbox;
- the **runtime core** is driven single-threaded **logically**: the
  reader driver is the only thread that mutates `RuntimeCore` (the
  writer driver only reads `outbound` under its own lock and submits
  write requests via a lock-free/command queue back to the reader's
  drive loop).

In effect: **the reader driver is the runtime's single mutator.** The
writer is a drain-and-write side-car. This keeps the runtime core free
of internal locking while keeping read and write I/O on separate
threads. (Under async, the same shape: one task drives the core, another
task drains+writes.)

### 4.4 The catalog: one type, named facets `[pick]`  `[wave §5]`

One `SchemaCatalog`, with each entry carrying its data as **named
facets** (sub-structs), not as a flat bag. Splitting into multiple
catalogs forces a join at every lookup because every facet keys off the
same operation/event identity. The "is this catalog data?" test: **if
it keys off operation/event identity, it's a facet of that entry; if
not, it's a sibling field on the catalog** (e.g. the global capability
snapshot).

```rust
[sketch]
pub struct SchemaCatalog {
    operations: Vec<OperationEntry>,
    events: Vec<EventEntry>,
    capability: CapabilitySnapshot,   // sibling, not keyed per-op
}

pub struct OperationEntry {
    pub id: OperationId,              // e.g. "list-panes"
    pub invocation: InvocationSpec,   // format + arg shape
    pub reply: ReplySpec,             // row shape, end policy
    pub availability: VersionRange,   // compiled ∩ observed at attach
    pub projection: ProjectionFacet,  // completeness + effect
}

pub struct EventEntry {
    pub id: EventId,                  // e.g. "%window-renamed"
    pub payload: PayloadSpec,
    pub scope: ScopeSpec,
    pub projection: ProjectionFacet,
    pub ordering: OrderingEvidence,   // Unproven | ProvenPostSnapshot
}

pub struct ProjectionFacet {
    pub completeness: ProjectionCompleteness,  // NotASnapshot | Partial | Complete
    pub effect: ProjectionEffect,              // ReplaceFields | Remove | Invalidate | ...
}
```

The four philosophies the orientation tabulated
([`lay-of-the-land.md §5`](lay-of-the-land.md)) stack rather than
contradict — runtime annotation, bilateral co-equality, live
availability gate, rule enforcer. A single catalog with facets serves
all four; the facets are where each philosophy lives.

### 4.5 The consumer surface: neither canonical `[pick]`  `[wave §6]

The **mailbox core is primary**. Both consumer wrappers are equally
thin:

- **`ReplyHandle` / `SubscriptionHandle`** own the consumer side of an
  `Arc<Mutex<MailboxCore<T>>>` plus a `NotifyHandle`. They expose:
  - `recv()` — sync; parks on the condvar arm;
  - `poll_next()` (impl `Stream`) — async; registers the waker arm;
  - `try_recv()` — non-blocking; shared by both.
- **`execute_collect()`** is a sync convenience that drives `recv()` to
  terminal and materializes `Vec<T>`. It is consumer-side; the runtime
  does not know about it.
- **Drop = cancel:** sets `cancel_requested`, notifies the runtime
  through a parallel slot. Terminal observation survives handle drop
  (the mailbox retains its terminal record).

**The single-threaded multiplexing question** (orientation §6.1): a
reactive controller that must meet a row-stream and an event-stream
concurrently. The `[pick]` answer: **use the async wrapper** — one task
with `select!` over multiple `Stream` handles. This dissolves
`SessionBus` (`lay-of-the-land.md §4.3`). A daemon that wants to avoid
a tokio dependency can drive several sync handles with a manual poll
loop over `try_recv()`; we **document** that pattern rather than build
machinery for it. If measurement later shows real consumers can't afford
even a minimal async runtime, that is the trigger to revisit a bespoke
sync multiplexer — but the orientation's lesson is to make that a
measured promotion, not a v1 default.

---

## 5. Build order, restated under demux + sans-IO

The orientation inherits stream3's A/B/C/D/E. Under the §3 and §4
reframings the slices need a new **foundation slice (F)** that didn't
exist before, because the sans-IO cores + Notify seam are new substrate.
A–D are the prior wave's contracts **re-hosted** on F; E is unchanged.

| slice | proves | ships |
|---|---|---|
| **F — foundation** | the two sans-IO cores, `NotifyHandle`, the two drivers, lost-wakeup discipline | `FramingCore`, `MailboxCore<T>`, `NotifyHandle`, sync reader/writer threads, one hard-coded op (`display-message`) |
| **A — framing + demux + admission + drain** | route by command number; cancel-as-discard; free-at-submit; bounded ingress (items + bytes) | `RuntimeCore` pending map, permit account (=1), `MailboxLimits`, the strict-framing `ProtocolError` path |
| **B — capability probe at attach** | `Spawned → DrainingStartupBlock → ProbingCapabilities → EstablishingBaseline → Live`; catalog refuses work it declares Unsupported | `CapabilitySnapshot`, the attach command sequence, `Live` gate |
| **C — output demand + output gap** | `OutputDemand` SM; `%output`/`%extended-output`/`%pause`/`%continue` routing; `OutputGap` terminal; coalescing default | `OutputDemand`, zero-copy `OutputRef`, the local-view honesty docs |
| **D — projection evidence** | `ObjectState<T>` with `Complete`/`Partial`; refresh-fence tainting to `Stale`; the projection store; `OrderingEvidence` enforced | `ProjectionStore`, `ProjectionFacet`, the "only Complete publishes Known" rule |
| **E — schema generation**  `[defer]` | one declaration → typed struct + format + decoder + projection + availability | the generator; converges `commands/` `variables/` `formats/` |

**Slice F is the gate.** Nothing in A–D can be falsified until F exists,
because A–D are contracts *on top of* the cores. F's own falsification
is the lost-wakeup replay test (§7) and the demux routing test
(free-at-submit, reply-by-number).

**The migration shim (§3.6) lands with A**, so the existing sync
`execute` keeps working against the new core as soon as A ships.

---

## 6. What v1 explicitly defers (`[defer]`, with triggers)

Named so each can be **promoted by a condition**, not rediscovered:

1. **Pipelining depth > 1** (permits = N). *Trigger:* a measured
   consumer whose round-trip latency dominates and for which local
   batching is insufficient. *Cost to promote:* raise the permit count,
   pick a backpressure policy on exhaustion.
2. **`Collection` subscription scope.** *Trigger:* a concrete consumer
   needing cross-pane-in-window or cross-session scope where `Global` +
   client filter is measurably too lossy/late.
3. **Reattach.** *Trigger:* probe shows tmux preserves useful server
   state across control-client crash **and** we accept best-effort
   reattach with no correlation to the dead client's in-flight request.
4. **Schema generation (slice E).** *Trigger:* the catalog surface (§4.4)
   is settled enough to generate against; the hand-written builders'
   maintenance cost starts dominating.
5. **Write-side / bidirectional replay.** *Trigger:* a write-path bug
   that read-side replay can't reproduce. v1 ships read-side replay only
   (the falsification discipline, §7).

---

## 7. Falsification criteria (replay traces)

The wave's discipline: a contract is real when a recorded wire trace
fed through a replay transport produces the expected per-source terminal
outcomes. v1's load-bearing contracts and their traces:

1. **Demux, not position.** Trace: submit cmd #10, drop its handle
   before `%begin`, submit cmd #11. Expect: #10's body drained to
   discard on arrival; #11's reply delivered to #11's handle; no
   misroute. (Falsifies the old "don't free a written query before
   `%begin`" rule; affirms §3.2.)
2. **Cancel-as-discard.** Trace: submit a long `list-keys` (#20), cancel
   mid-stream. Expect: body continues to flow, is discarded; the slot
   frees at the `%end` for #20; cmd #21 submitted while #20 was draining
   routes correctly. (Affirms §3.2; the `Draining` *intent* survives by
   a new mechanism.)
3. **Lost-wakeup.** Trace: consumer calls `recv()`, runtime pushes
   *between* the empty-check and the notify-install. Expect: the
   "install-then-recheck" wakes anyway; no push is ever permanently
   missed. (Affirms §3.7 invariant.) Run this under a stress harness
   that adversarially schedules the race.
4. **Strict framing.** Trace: a malformed `%begin` (wrong arg count) or
   a body line containing a stray `%end`-shaped token inside a block.
   Expect: `ProtocolError` terminal; never reinterpreted as a row or a
   notification. (Affirms load-bearing contract 6; the `in_block` switch
   is what makes the stray-`%end`-in-body case unambiguous.)
5. **Only Complete publishes Known.** Trace: a 35-field pane snapshot
   publishes `Known`; a later 3-field dynamic-field row for the same id
   does **not** overwrite `Known` (it may `ReplaceFields` on a `Stale`).
   (Affirms §4.4 / load-bearing contract 9.)
6. **Refresh-fence tainting.** Trace: a `list-panes` snapshot is
   in-flight when a relevant `%pane-mode-changed` arrives. Expect: the
   snapshot publishes `Stale { last_known: Some(snapshot) }`, not
   `Known`. (Affirms the conservative freshness rule.)
7. **Output demand local-view.** Trace (single client): toggle
   `OutputDemand` Disabled→Enabled; expect `%output` to start; toggle
   back; expect it to stop. **Trace (two clients, `[probe-needed]`):**
   second client toggles its flag while this client is Enabled; record
   what this client observes. The contract is *honest about whatever
   that is*; it does not pretend determinism the protocol doesn't give.

Traces 1–3 are the **slice-F/A gate**; 4 is A; 5–6 are D; 7 is C (and
the probe is a precondition for the two-client part).

---

## 8. What this act deliberately does not do

To preserve the orientation's discipline (and avoid the wave's old
failure mode of accreting spec around unexamined assumptions), this act:

- does **not** fully specify `SessionError`'s composition rule
  (`[wave]` named it; this act assumes it exists and uses it in
  `Terminal`);
- does **not** design the schema **generator** (slice E, `[defer]`);
- does **not** pick a backpressure policy for permits > 1 (deferred with
  permits = 1);
- does **not** specify the `Collection` scope algebra (`[defer]`);
- does **not** settle the `[probe-needed]` two-client output-demand
  question — it names it as a precondition and makes the v1 contract
  honest about its local view;
- does **not** commit to a specific async runtime — the mailbox core is
  runtime-neutral; the `Stream` impl is a thin adapter over it, so the
  choice of tokio/async-std/mini-runtime is the consumer's.

Each `[sketch]` type above is a **target for the next act or synthesis
to refine**, not a finalized signature.

---

## 9. Pointers

- Orientation (this wave):
  [`lay-of-the-land.md`](lay-of-the-land.md),
  [`tmux-protocol.md`](tmux-protocol.md).
- Canonical prior wave (load-bearing):
  [`stream.md`](/.design/command/stream.md) (watch scenario, schema
  substrate; note §9's pipelining claim is corrected),
  [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md)
  (catalog/runtime split, honest projections),
  [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) (the
  load-bearing nine, catalog side, minimum slice).
- Current crate grounding:
  [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) (positional
  slot; throws away command number at `:80`),
  [`/src/control_mode/notification.rs`](/src/control_mode/notification.rs)
  (typed notifications + interest mask),
  [`/src/control_mode/session.rs`](/src/control_mode/session.rs) (sync
  transport, one in-flight slot, blocking `execute`).
