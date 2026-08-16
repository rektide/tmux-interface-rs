---
type: Design act (round 4 — segmented sans-IO state)
title: "control2 design4 — the runtime as a composition of small state machines"
description: The fourth design act for the control2 wave. The substrate (FIFO demux), the posture (depth 8/32, decoupled writer, async co-equal), and the buffer strategy (Bytes wire type, borrowed core) are settled. What remains is the state-holding shape itself: RuntimeCore is sketched as a god struct owning eight concerns (framing, pending queue, two permit accounts, outbound, output demand, projections, lifecycle, limits) and MailboxCore<T> mixes four mutating concerns (queue, terminal, cancel, notify) — the sans-IO discipline's testability dividend is half-spent, and the mailbox's type parameter leaks into the runtime. This act segments each state-holding system into small, right-sized sans-IO machines: machines own state and invariants, the coordinator owns only sequencing, directives (not cross-calls) carry effects between them, and a type-erased MailboxSink registry makes the runtime compile without knowing any consumer T. The mailbox splits its four concerns into named sub-structures but keeps one lock, preserving the lost-wakeup invariant. Produces the machine inventory with per-machine event/directive interfaces, a state-ownership and lock-domain table, the coordinator fold, per-machine falsification harnesses (F36–F41) on top of the carried F1–F35 suite, and the deferral-ledger deltas this split causes.
resource: /.design/control2/design4.glm52.md
tags: [design, design4, control-mode, sans-io, state-machines, decomposition, segmentation, mailbox, registry, permits, zero-copy, falsification]
status: draft
generated: { by: ai:glm-5-2, at: 2026-08-16T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-12-01
sources:
  - id: design3
    resource: /.design/control2/design3.glm52.md
    title: "control2 design3 — bytes::Bytes as the unified wire type, the sans-IO core stays borrowed"
    author: ai:glm-5-2
  - id: design2
    resource: /.design/control2/design2.glm52.md
    title: "control2 design2 — a pipelined interface-control runtime"
    author: ai:glm-5-2
  - id: syn0-glm52
    resource: /.design/control2/design-syn0.glm52.md
    title: "control2 synthesis (glm-5-2) — the route through the five acts"
    author: ai:glm-5-2
  - id: syn0-ds4f
    resource: /.design/control2/design-syn0.ds4f.md
    title: "control2 synthesis (deepseek-v4-flash) — the demux-capable runtime, proven sync-first"
    author: ai:deepseek-v4-flash
  - id: act-m3
    resource: /.design/control2/design.m3.md
    title: "control2 act (m3) — the sans-IO, command-number-demux foundation"
    author: ai:m3
  - id: act-gpt56t
    resource: /.design/control2/design.gpt56t.md
    title: "control2 act (gpt-5-6-terra) — demux-first transport"
    author: ai:gpt56t
  - id: orientation-lay
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — the orientation for this wave"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
---

# control2 design4 — the runtime as a composition of small state machines

## 0. Assessment: where the wave stands

Three rounds have landed. The verdict, round by round:

| round | what it established | what it left open |
|---|---|---|
| **R0** (orientation: `lay-of-the-land.md`, `tmux-protocol.md`) | the wave's prior claim "don't pursue pipelining" is false; sans-IO on **both** sides (runtime core + mailbox core) with a Notify seam; the 2×2 driver matrix; open seams named `[open]` | every seam: demux key, depth, worker topology, Notify shape |
| **R1** (five acts) + **syn0** (two syntheses) | the converged substrate: FIFO demux with command number as verification only, dual permit pools, three-state cancel with terminal retention, attach-as-barrier, strict framing, `execute = submit + collect` | the **posture** — both syntheses defaulted to depth 1, throwing away the reason demux exists |
| **design2** | the posture correction: `max_wire = 8, max_accepted = 32` shipped defaults; the decoupled writer is **required** (stdin/stdout deadlock at depth > 1); async consumer surface co-equal with sync in S1; the Waker reconciliation (bare `Waker`, replaceability via mailbox lock); the eleven recovered picks re-adjudicated; F1–F30 | the **types** — its sketches use `String`/`Vec<u8>` at every thread boundary (3 copies + allocs per body line) |
| **design3** | the buffer strategy: `bytes::Bytes` as unified wire type; the core stays borrowed (`&str` in, `CoreAction<'a>` out); copy audit 3→0 on receive; `%output` lazy decode into a reuse buffer; Arc-retention memory bounds; `write_vectored` outbound; F31–F35 | the **state shape** — the god structs are still there |

The substrate, the posture, and the buffer strategy are settled. This draft accepts all three wholesale and does not re-adjudicate them. What remains — and what this draft attacks — is the shape of the state-holding systems themselves.

### 0.1 The two god structs

Every round's sketch has the same silhouette:

```rust
pub struct RuntimeCore {                     // design3 §3, ds4f-syn §3.2 — EIGHT concerns
    framing: FramingCore,                    //  1 line grammar
    pending: VecDeque<PendingRequest>,       //  2 FIFO demux / block ownership
    accepted_budget: PermitAccount,          //  3 admission accounting
    wire_budget: PermitAccount,              //  4 wire-window accounting
    outbound: VecDeque<Outbound>,            //  5 write backlog (shared with writer thread!)
    output_demand: OutputDemand,             //  6 five-state toggle machine
    projections: ProjectionStore,            //  7 S4 projection state
    state: RuntimeState,                     //  8 attach/lifecycle
    limits: SessionLimits,                   //    plus the limits struct
}

pub struct MailboxCore<T> {                  // four mutating concerns in one struct
    queue: VecDeque<MailboxItem<T>>,         //  bounded queue + budgets
    terminal: Option<TerminalRecord>,        //  set-once retention
    cancel: CancelState,                     //  three-state lifecycle
    notify: Option<NotifyHandle>,            //  the wait seam
    limits: MailboxLimits,
}
```

Two problems follow directly from this shape:

1. **The sans-IO discipline's second dividend is half-spent.** lay-of-the-land §4.1's
   promise was testability: a core driven by a harness, no I/O. FramingCore enjoys
   that (design3's F31 suite drives it with `&str`). But RuntimeCore can only be
   tested through full integration traces — to exercise *permit accounting* you
   must drive framing, demux, terminal delivery, and the writer path. The
   state machines inside it have no independent harnesses because they have no
   independent types.
2. **`T` leaks into the runtime.** `MailboxCore<T>` is generic over the
   consumer's item type, and the runtime routes into it. Every round's
   `RuntimeCore::push_line` implicitly knows `T`. One runtime per consumer
   type — or the runtime becomes generic and recompiles per `T`. The runtime
   should compile once and know only `Bytes` and `MailboxId`.

### 0.2 The underlying desires this draft serves

- **"Split sans-IO"** — the sans-IO split has two faces that both must be
  respected: (a) the core↔driver face (no machine reads, writes, waits, or
  spawns; the driver feeds and folds), and (b) the runtime↔consumer face
  (the two-sided seam of lay-of-the-land §4: runtime machines never know
  about `NotifyHandle`; the mailbox is the only meeting point).
- **"Segment state-holding into right-sized pieces"** — each invariant
  cluster gets its own type, its own harness, its own falsifiers; pieces
  that share an invariant stay together (under one lock).
- **The testability dividend** — a machine's harness must need *nothing*
  but the machine itself. No socket, no tmux, no sibling machine. That is
  the falsifiable claim of this draft (F36).

---

## 1. The decomposition thesis

**Machines own state and invariants. The coordinator owns sequencing. Effects
between machines travel as directives, returned — never as cross-calls.**

```mermaid
flowchart LR
    subgraph driver_thread["driver thread — sole mutator of the runtime"]
        RD[reader inbox] --> CO
        CO[RuntimeCore<br/>coordinator: sequencing only]
        CO <--> FR[FramingCore]
        CO <--> LE[Ledger]
        CO <--> AT[AttachMachine]
        CO <--> DE[OutputDemand]
        CO <--> PO[PermitPools<br/>accepted / wire]
        CO <--> RG[Registry<br/>type-erased sinks]
    end
    CO --> OB[OutboundQueue<br/>Arc Mutex]
    OB --> WT[writer thread]
    RG --> MB[Arc Mutex MailboxCore&lt;T&gt;<br/>queue / terminal / cancel / notify]
    MB <--> CS[consumer handle]
```

Five principles. Each is load-bearing; each has a falsifier (§9).

**P1 — Machines return directives; they never call each other.** A machine's
`handle_*` method returns a `Vec<Directive>` (or one). The coordinator matches
on directives and performs the cross-machine effects: push to a mailbox via the
registry, push to outbound, acquire/release a permit, log a diagnostic. No
machine holds a `&mut` to another machine. Compile-checkable (F40): machines
have no fields whose type is another machine or a registry.

**P2 — Machines stay sans-IO.** No reads, no writes, no waits, no `Waker` calls
of their own, no timers, no `Instant`. The one notify effect lives in the
mailbox's `NotifySlot`, invoked under the mailbox lock by the *sink* (the
registry's push adapter), never by a runtime machine. Machines take `&str` /
`Bytes` in and return directives out. The 2×2 driver matrix (lay-of-the-land
§4.4) is untouched: the mailbox knows neither sync nor async.

**P3 — The right-sizing rubric.** A concern earns its own type when it has all
three of:

- (a) an invariant set statable without referencing any other machine,
- (b) a falsifier harness that needs nothing but the type itself,
- (c) a distinct mutation timing / lock domain (who locks it, who mutates it).

A concern that fails (a) or (b) is not a machine — it is a field.

**P4 — Split types, not locks.** Where invariants interlock, the pieces stay
under one lock. The mailbox keeps one `Mutex` no matter how many named
sub-structures it contains, because empty→nonempty-push-must-notify, cancel-
discard, and terminal-retention are one invariant knot (design2 §3.1, F17).

**P5 — No machine boundary adds a copy.** Directives borrow `&'a str` from the
line `Bytes`; items move `Bytes` (refcount bumps only). design3's copy audit
holds verbatim: 0 receive copies in steady state, 1 syscall per direction
(F31, F41).

**P6 — Type erasure at the seam.** The runtime compiles once, generic-free.
The registry erases `T` behind a small `MailboxSink` trait (§5). Decode
(`Bytes` → `T`) happens in the sink, conditionally, exactly as design3 §3.2
specified.

---

## 2. The runtime-side machines

All are owned by the driver thread; none is behind its own mutex (the driver
is their sole mutator — the "reader thread is the core's single mutator"
invariant of design2 §2, kept). One machine, `OutboundQueue`, is shared with
the writer thread via its own mutex.

### 2.1 FramingCore — unchanged

Pure line grammar, two states (`OutsideBlock` / `InBlock { number }`),
borrowed outcomes. design3 §3.1 verbatim; not re-sketched here. It earns
its machinehood by rubric (a)+(b)+(c): its invariant set is the header
grammar; its harness is the replay traces F9–F12, F16; its mutation timing
is "per line, before everything else."

### 2.2 Ledger — FIFO demux, block ownership, body charging

The heart of the demux model. Owns: the pending FIFO, the active-block
ownership, per-entry body accounting, the encoded-but-undispatched command
bytes, and the permit *tokens* for entries (the pools themselves live at the
coordinator; the ledger holds the tokens — see §2.3).

```rust
pub struct Ledger {
    pending: VecDeque<Entry>,          // len <= accepted pool limit
    active: Option<ActiveBlock>,       // the entry owning the open %begin..%end
    last_number: Option<u64>,          // tracing only (settled: never a routing key)
}

struct Entry {
    id: MailboxId,
    wire: Bytes,                       // encoded command; held until dispatched
    kind: RequestKind,                 // Application | Management
    body_kind: BodyKind,               // Rows | Raw | Empty (m3; consulted at the route site)
    body_bytes: usize,                 // design2 §3.2.2 — charged pre-decode
    accepted: Permit<Accepted>,        // §2.3 — typed token, structural not a bool
    dispatched: bool,                  // wire permit acquired + write enqueued
}

struct ActiveBlock {
    number: u64,                       // recorded at %begin, verified at %end
    entry: Entry,                      // the active block is the popped pending head
}
```

The active block *is* the popped pending head. Two containers express the
whole lifecycle: cancel-before-dispatch retires an entry from `pending`
that has never begun; cancel-after-dispatch leaves the entry in `active`
until its terminator (the wire permit is held to `%end`).

```rust
pub struct Ledger {
    pending: VecDeque<Entry>,          // admitted, not yet begun; holds accepted permits
    active: Option<ActiveBlock>,       // the open block; its Entry holds both permits
    last_number: Option<u64>,
}

struct ActiveBlock { number: u64, entry: Entry }
```

- `admit(entry)` — push to `pending` (the accepted permit arrived with the entry).
- `on_begin(number)` — pop `pending` head into `active` (ProtocolError if
  empty, outside the attach block); record `number`; trace discontinuities.
- `on_body(line) -> Directive` — route to `active.entry.id` or discard-if-
  cancelled (the sink owns the discard decision, §4.3); charge `body_bytes`
  pre-decode (gpt56t §3.2.2).
- `on_end(number, kind) -> Vec<Directive>` — number must pair (ProtocolError
  otherwise); deliver terminal; release both permits; `active = None`.
- `cancel(id) -> Vec<Directive>` — pending: retire entry, release accepted
  permit (design2: cancelled-before-dispatch releases immediately); active:
  mark the entry so body lines discard; the wire permit is held to terminator.

Ledger directives:

```rust
pub enum LedgerDirective<'a> {
    RouteBody   { id: MailboxId, line: &'a str },      // → registry sink
    RouteOutput { id: MailboxId, chunk: &'a str },     // → registry sink (demand-gated by coordinator)
    Terminate   { id: MailboxId, outcome: TerminalOutcome,
                  accepted: Permit<Accepted>, wire: Permit<Wire> },
    Retire      { id: MailboxId, accepted: Permit<Accepted> },   // cancelled before dispatch
    DispatchNext,                                       // ask the coordinator for the dispatch loop
    Diagnostic  { line: &'a str },                      // design2 §3.2.4 — never silently dropped
}
```

`Terminate` carries the permit tokens out of the entry so the coordinator
releases them into the pools (§2.3) — the ledger never mutates a pool; it
owns tokens, the pools own counts. Type-level guarantee that a terminal
releases both permits and a retire releases only the accepted one.

### 2.3 PermitPool — one tiny type, five instances

The dual-permit model (gpt56t, design2 §1.2) becomes a reusable type. The
rubric says so: permit accounting has invariant set (never negative, never
over limit), a harness (exhaustion traces), and mutation timing (acquire at
admit/dispatch, release at terminal/retire) — all statable without any
other machine.

```rust
pub struct PermitPool<Tag> {
    remaining: usize,
    limit: usize,
    _tag: PhantomData<Tag>,
}

pub struct Permit<Tag> { _tag: PhantomData<Tag> }   // ZST token; no Drop — release is explicit

impl<Tag> PermitPool<Tag> {
    pub fn new(limit: NonZeroUsize) -> Self;
    pub fn try_acquire(&mut self) -> Option<Permit<Tag>>;
    pub fn release(&mut self, permit: Permit<Tag>);  // debug_assert! remaining < limit
    pub fn remaining(&self) -> usize;
}
```

Four `PermitPool` instances (plus the outbound queue's own byte counter), one
type:

| instance | tag | lives in | acquired at | released at |
|---|---|---|---|---|
| `accepted` | `Accepted` | coordinator | successful `submit` | terminal delivery, or local retire on cancel-before-dispatch |
| `wire` | `Wire` | coordinator | dispatch (write enqueued) | matching `%end`/`%error`, or session death |
| `mailbox items` | `Item` | `ItemQueue<T>` | `push_counted` | consumer `pop` |
| `mailbox bytes` | `Byte` | `ItemQueue<T>` | `push_counted` (charged bytes) | consumer `pop` |
| — | — | `OutboundQueue` | uses its own byte counter (§2.4) | — |

Two payoffs. First, the `accepted: bool` flag on design2's `PendingRequest`
becomes the typed `Permit<Accepted>` token — "holds an accepted permit" is
structural, not a comment, and a `Permit<Accepted>` can never be released
into the wire pool. Second, the mailbox's item/byte budgets (ds4f-syn §3.3)
become the same type: **every bounded resource in the runtime is the same
shape.** The five budget exhaustion failures each have a named, distinct
error (F39).

### 2.4 OutboundQueue — the one shared runtime state

design3 §7.3's type, promoted to a machine of its own. It is the only
runtime-side state the writer thread touches; hence its own mutex.

```rust
pub struct OutboundQueue {              // inside Arc<Mutex<OutboundQueue>>
    items: VecDeque<Bytes>,
    byte_budget: usize,                 // remaining bytes
    limit: usize,
}

impl OutboundQueue {
    pub fn push(&mut self, wire: Bytes) -> Result<(), OutboundFull>;
    pub fn drain_all(&mut self) -> Vec<Bytes>;    // writer: write_vectored, one syscall batch
    pub fn is_full(&self) -> bool;
}
```

The writer's `WriterResult::Ok` callback (design2 §3.2.6) lands at the
coordinator, which re-runs the dispatch loop (§2.7). Write-side
backpressure is now a named chain of four pieces, each owning exactly one
bound: `accepted` pool (admission) → `pending` (ledger) → `wire` pool
(in-flight) → `outbound` bytes (writer backlog). One piece, one bound.

### 2.5 OutputDemand — five-state machine, unchanged

design2 §3.2.1's five states with `Cancelling`, a peer machine now instead
of a field. Owns the local view (`Disabled/Enabling/Enabled/Disabling/
Cancelling`) and emits toggle `Write(Bytes)` directives. The coordinator
consults `demand.allows_output()` before routing a `%output` chunk — the
one-line fold that keeps the demand policy inside the machine and the
routing decision in the ledger. S3 slice; F20/F23 falsifiers unchanged.

### 2.6 AttachMachine — the lifecycle, extracted

`Spawned → AwaitingStartupBegin → DrainingStartup → ProbingCapabilities →
Live` (gpt56t's chain, syn0 §4.6). Extracted because the rubric says so:
its invariants (no app op before probe reply; capability snapshot precedes
`Live`) reference nothing else; its harness is F19; its mutation timing is
"only during attach."

```rust
pub enum AttachDirective {
    Write(Bytes),                        // startup command, probe
    Live(CapabilitySnapshot),            // gate opens; coordinator admits submits
    Fail(AttachFailure),                 // → coordinator emits SessionClosed
}

impl AttachMachine {
    pub fn on_framed(&mut self, outcome: &FramingOutcome) -> Vec<AttachDirective>;
    pub fn is_live(&self) -> bool;
}
```

The coordinator routes *every* framing outcome through `attach` until
`is_live()` — including management-request blocks once admitted. `Live` is
not a `RuntimeState` field on a god struct anymore; it is the attach
machine's own state, and admission checks consult the machine.

### 2.7 RuntimeCore — the coordinator fold

What remains in `RuntimeCore` after the split is sequencing: matching
directives to effects. The invariant, stated as a review rule: **every
`RuntimeCore` method is a fold — no method body contains policy** (policy
lives in a machine's `on_*`); a method that grows a branch not present in
a machine is a defect.

```rust
pub struct RuntimeCore {
    framing: FramingCore,
    ledger: Ledger,
    attach: AttachMachine,
    demand: OutputDemand,
    accepted: PermitPool<Accepted>,
    wire: PermitPool<Wire>,
    outbound: Arc<Mutex<OutboundQueue>>,
    registry: MailboxRegistry,           // §5 — type-erased
    dead: Option<CloseCause>,
    limits: SessionLimits,
}
```

The line path (the hot path — kept allocation-free per design3):

```rust
fn on_line(&mut self, bytes: Bytes) -> Result<(), ProtocolError> {
    let line = std::str::from_utf8(&bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
    let outcome = self.framing.handle_line(line)?;
    match outcome {
        FramingOutcome::Continue => {}
        FramingOutcome::Begin { command_number, .. } => {
            if !self.attach.is_live() {
                for d in self.attach.on_framed(&outcome) { self.fold_attach(d)?; }
            } else {
                self.fold_ledger(self.ledger.on_begin(command_number)?, &bytes)?;
            }
        }
        FramingOutcome::Body { line } =>
            self.fold_ledger(self.ledger.on_body(line)?, &bytes)?,
        FramingOutcome::Output { chunk } => {
            if self.demand.allows_output() {
                self.fold_ledger(self.ledger.on_output(chunk)?, &bytes)?;
            }
            // else: drop the chunk — refcount decreases, zero copy, F20's local view
        }
        FramingOutcome::End { command_number } =>
            self.fold_ledger(self.ledger.on_end(command_number, TerminalKind::End)?, &bytes)?,
        FramingOutcome::Error { command_number, .. } =>
            self.fold_ledger(self.ledger.on_end(command_number, TerminalKind::Error)?, &bytes)?,
        FramingOutcome::Notification(n) => self.notification_sink.push(n),   // bounded; session-level
        FramingOutcome::Exit(..) => self.fail_all(CloseCause::Exit),
    }
    Ok(())
}

fn fold_ledger(&mut self, directives: Vec<LedgerDirective>, line_bytes: &Bytes) -> Result<(), ProtocolError> {
    for d in directives {
        match d {
            LedgerDirective::RouteBody { id, line } => {
                let chunk = line_bytes.slice_ref(line);   // design3's one refcount bump
                self.registry.route_body(id, chunk)?;      // sink decodes per its T, charges bytes
            }
            LedgerDirective::RouteOutput { id, chunk } => {
                let chunk = line_bytes.slice_ref(chunk);
                self.registry.route_output(id, chunk)?;
            }
            LedgerDirective::Terminate { id, outcome, accepted, wire } => {
                self.registry.terminate(id, outcome);
                self.accepted.release(accepted);
                self.wire.release(wire);
                self.dispatch_ready();                     // FIFO next-entry dispatch
            }
            LedgerDirective::Retire { id, accepted } => {
                self.registry.terminate(id, TerminalOutcome::Discarded { reason: DiscardReason::Cancelled });
                self.accepted.release(accepted);
            }
            LedgerDirective::DispatchNext => self.dispatch_ready(),
            LedgerDirective::Diagnostic { line } => tracing::warn!(line = %line, "unrecognized protocol line"),
        }
    }
    Ok(())
}
```

The submit path and the dispatch loop (the coordinator-pull half of the
pattern — the coordinator asks, machines decide):

```rust
fn submit(&mut self, spec: SubmitSpec) -> Result<MailboxId, SubmitError> {
    if !self.attach.is_live() { return Err(SubmitError::NotLive); }
    let accepted = self.accepted.try_acquire().ok_or(SubmitError::Busy)?;
    let mut buf = BytesMut::with_capacity(spec.estimated_size());
    spec.encode(&mut buf).map_err(|e| { self.accepted.release(accepted); SubmitError::Encode(e) })?;
    let wire = buf.freeze();                             // design3 §7 — O(1), no copy
    let id = self.registry.insert(SinkFor::new(
        spec.mailbox_limits, spec.decoder, MailboxItem::<T>::empty)); // §5
    self.ledger.admit(Entry { id, wire, kind: spec.kind, body_kind: spec.body_kind,
                              body_bytes: 0, accepted, dispatched: false });
    self.dispatch_ready();
    Ok(id)
}

fn dispatch_ready(&mut self) {
    while let Some((id, bytes)) = self.ledger.next_undispatched() {   // ledger picks FIFO order
        let Some(permit) = self.wire.try_acquire() else { break };    // pool decides availability
        let Ok(()) = self.outbound.lock().push(bytes) else {          // queue decides capacity
            self.wire.release(permit);
            break;                                                    // retry on writer_result(Ok)
        };
        self.ledger.mark_dispatched(id, permit);                      // token stays with the entry
    }
}
```

Cancel lands from the API inbox; the coordinator calls `ledger.cancel(id)`
and folds the directives. The belt-and-suspenders `AtomicBool` (design2
§3.2.9) is not needed here anymore — it moved into the mailbox's
`CancelState` (§4.3), where the consumer writes it directly and the sink
reads it under its own lock, with no API-inbox hop at all.

---

## 3. The consumer-side pieces: one lock, four concerns

`MailboxCore<T>` stays behind its single `Arc<Mutex<…>>` (P4), but its four
mutating concerns become named, independently tested types. The
justification is the invariant knot: an empty→nonempty push must notify
under the lock; a cancelled mailbox discards rows on the same inspection
that reads the queue; the terminal record is set exactly once alongside the
last queue state. Splitting locks would recreate the lost-wakeup race the
§3.1 contract (design2) closed. Splitting *types* keeps the contract and
gains four harnesses.

```rust
pub struct MailboxCore<T> {
    queue: ItemQueue<T>,        // bounded; item + byte budgets
    terminal: TerminalSlot,     // set-once, retained
    cancel: CancelState,        // atomic-backed; consumer-written
    notify: NotifySlot,         // Option<NotifyHandle>; install under lock
}
```

### 3.1 ItemQueue<T> — lands `push_counted`

m3's deferred `push_counted(item, byte_size)` (design2 §3.2.3) finds its
home here. The deferral trigger was "no place that knows the true byte
size"; the queue *is* that place — it owns the byte accounting, so the API
is its natural surface rather than a retrofit on `MailboxCore`.

```rust
pub struct ItemQueue<T> {
    items: VecDeque<MailboxItem<T>>,
    item_budget: PermitPool<Item>,
    byte_budget: PermitPool<Byte>,
    charges: VecDeque<usize>,        // per-item byte charge; released on pop
}

impl<T> ItemQueue<T> {
    pub fn push_counted(&mut self, item: MailboxItem<T>, byte_size: usize) -> Result<(), QueueFull>;
    pub fn pop(&mut self) -> Option<MailboxItem<T>>;   // releases both budgets
    pub fn is_empty(&self) -> bool;
}
```

Byte charging is exact (the runtime knows the wire bytes; design2's
`size_of::<T>()` proxy disappears). Overflow is `QueueFull`; the sink turns
it into `ConsumerTooSlow` terminalization (design2 contract 4, F32).

### 3.2 TerminalSlot — retention as a type

```rust
pub struct TerminalSlot { record: Option<TerminalRecord> }
impl TerminalSlot {
    pub fn set(&mut self, record: TerminalRecord) -> bool;   // first-wins; false if already set
    pub fn get(&self) -> Option<&TerminalRecord>;
}
```

F18's property — `terminal_outcome()` resolves after handle drop — is now
structural: the registry holds the sink's `Arc` until session close, so the
slot outlives the handle. No special retention code; the ownership graph
carries it.

### 3.3 CancelState — atomic liveness

```rust
pub struct CancelState(AtomicU8);    // 0 None, 1 Requested, 2 Acknowledged
impl CancelState {
    pub fn request(&self);                       // consumer: idempotent store(1), Relaxed
    pub fn observe(&self) -> CancelState;        // sink: load; CAS 1→2 marks Acknowledged
    pub fn is_cancelled(&self) -> bool;          // >= Requested
}
```

This is design2 §3.2.9's belt-and-suspenders, relocated and strengthened:
the consumer's `cancel()` is a direct atomic store into the shared mailbox —
**no API-inbox message is required for liveness at all.** Even with the API
inbox saturated, the sink's next body-line inspection (it locks the mailbox
for every routing decision, design2 §3.2.8) observes `Requested` and
discards. The API-inbox cancel message remains for promptness (the driver
can retire a pending entry without waiting for a body line); the atomic is
the liveness floor. F26's falsifier holds with a stronger claim.

### 3.4 NotifySlot — the seam, verbatim

```rust
pub struct NotifySlot { handle: Option<NotifyHandle> }
impl NotifySlot {
    pub fn install(&mut self, handle: NotifyHandle);   // replaces the prior; under mailbox lock
    pub fn clear(&mut self);
    pub fn notify(&self);                              // called by the sink under the lock
}
```

The design2 §3.1 lost-wakeup contract carries over word for word: every
consumer-side re-poll that finds empty+nonterminal locks the mailbox,
installs `cx.waker().clone()` (replacing the prior), re-checks under the
same lock, and only then returns `Pending`; every push that transitions
empty→nonempty (or appends the terminal record) calls `notify()` while
holding the lock. F17/F29 falsifiers unchanged. `NotifyHandle` stays the
two-arm enum `{ Condvar, Waker }` — the mailbox knows neither sync nor
async (P2, the 2×2 matrix).

### 3.5 The sink policy (decode, discard, budget) lives in the registry adapter

The push policy — which decode, which discard, which terminalization — is
the sink's job, not the coordinator's and not the queue's. It is one small
adapter, `SinkFor<T>` (§5), whose methods are the *only* place that locks a
mailbox on the runtime side. Its body is the design2/ds4f/m3 mailbox
contract, restated in one place:

1. lock the mailbox;
2. `cancel.observe()` — if `Requested`/`Acknowledged`: discard the row,
   return (the ledger's `RouteBody` directive is satisfied by a discard);
3. decode `Bytes` → `T` if the handle is typed (conditional — design3 §1.4);
4. `queue.push_counted(item, bytes)` — on `QueueFull`: set terminal
   `Discarded { ConsumerTooSlow }`, notify, return;
5. `notify.notify()` if the push transitioned empty→nonempty.

---

## 4. The registry seam

The type erasure that makes P6 true. `MailboxCore<T>` is generic; the
runtime is not.

```rust
pub trait MailboxSink: Send {
    fn route_body(&mut self, line: Bytes) -> Result<(), RouteRejected>;
    fn route_output(&mut self, chunk: Bytes) -> Result<(), RouteRejected>;
    fn terminate(&mut self, terminal: TerminalRecord);
    fn cancel_requested(&self) -> bool;          // atomic load; the liveness floor
}

pub struct SinkFor<T> {
    core: Arc<Mutex<MailboxCore<T>>>,
    decode: fn(&Bytes) -> Option<T>,             // Bytes → identity for MailboxHandle<Bytes>
                                                 // Bytes → Line for MailboxHandle<Line>
                                                 // Bytes → PaneEntry for typed handles
    handle_slot: Arc<Mutex<Option<MailboxHandle<T>>>>,  // attach-later; F18's retention anchor
}

pub struct MailboxRegistry { slots: Slab<Box<dyn MailboxSink>> }   // MailboxId = index + generation
```

Three consequences worth naming:

1. **`RuntimeCore` compiles once.** No generic parameter. The F37 falsifier
   asserts it structurally: the coordinator's source contains no type
   parameter, and one session drives `MailboxHandle<Bytes>` and a typed
   handle side by side.
2. **One virtual call per routed row.** The dyn dispatch on `route_body`
   replaces nothing — design2's path already crossed a mailbox lock per row.
   F41 measures it against F31's zero-allocation claim.
3. **The registry owns retention.** Sinks live in the slab until session
   close, so terminal records survive handle drop (F18) and
   `terminal_outcome()` resolves late — by construction, not by special case.

The `NotificationSink` (F12's outside-block routing) stays a coordinator
field: a bounded `VecDeque<NotificationLine>` the session drains, or a
registered callback. Not a machine — it has no invariants of its own
(rubric (a) fails).

---

## 5. State ownership and lock domains

The split's second payoff: the concurrency story becomes a table instead of
a prose argument.

| state | owner | mutators | lock domain |
|---|---|---|---|
| `FramingCore`, `Ledger`, `AttachMachine`, `OutputDemand`, `PermitPool`s, `MailboxRegistry` | driver thread | driver (sole) | none — thread-confined |
| `OutboundQueue` | `Arc<Mutex<…>>`, shared | driver (push), writer thread (drain) | one mutex, held briefly; `push`/`drain_all` only |
| `MailboxCore<T>` (queue, terminal, cancel, notify) | registry sink + consumer handle | driver (via sink), consumer | one mutex per mailbox; the §3.1 contract |
| reader→driver inbox | bounded channel | reader thread (send), driver (recv) | the channel's own |

Every machine appears in exactly one row. The design2 invariant — the reader
is the core's single mutator, the writer never touches core state — is now
enforced by ownership: the writer thread has no reference to any runtime
machine, only to `Arc<Mutex<OutboundQueue>>`. F38 makes this a loom test.

---

## 6. Data flow, end to end (Bytes, unchanged)

The copy audit is design3's, restated once to show the machine boundaries
add nothing:

```
receive:  read() → BytesMut (reused)
          split+freeze → Bytes            reader thread
          channel → driver                 move, no copy
          from_utf8 → &str                 1 UTF-8 scan
          framing.handle_line(&str)        borrows
          ledger.on_body(&str)             borrows
          RouteBody { line: &'a str }      directive, borrowed
          slice_ref(line) → Bytes          1 refcount bump (~10ns)
          sink.route_body(Bytes)           move
          [typed only] decode → T          1 parse, conditional
          queue.push_counted(item, bytes)  move
          consumer recv                    ownership transfer
```

Zero copies, zero allocations in steady state (F31/F41). Submit and cancel
walks were shown in §2.7; both are moves and refcount bumps only. The
Arc-retention bound of design3 §5 is unchanged — the pieces that hold
`Bytes` (reader inbox, ledger pending entries, outbound, mailbox queues)
are the same four bounded buffers, now each owned by a named machine.

---

## 7. Module layout

Domain-grouped, one machine per file, per the rubric:

```
src/control_mode/
  protocol/
    framing.rs          # FramingCore (unchanged from design3)
  runtime/
    machine/
      ledger.rs         # Ledger, Entry, LedgerDirective
      permits.rs        # PermitPool<Tag>, Permit<Tag>, tags Accepted/Wire/Item/Byte
      outbound.rs       # OutboundQueue
      demand.rs         # OutputDemand (S3)
      attach.rs         # AttachMachine (S2)
      mod.rs
    core.rs             # RuntimeCore — the coordinator fold, sequencing only
    registry.rs         # MailboxSink, SinkFor<T>, MailboxRegistry, MailboxId
    directive.rs        # the directive enums (shared vocabulary, small)
  mailbox/
    core.rs             # MailboxCore<T> — the one lock, four pieces
    queue.rs            # ItemQueue<T>
    terminal.rs         # TerminalSlot, TerminalRecord
    cancel.rs           # CancelState
    notify.rs           # NotifySlot, NotifyHandle
    handle.rs           # MailboxHandle<T>, MailboxStream<T>, execute/collect shims
  session.rs            # facade: attach/new/execute/Drop
  sync_driver.rs        # reader/driver/writer threads (topology unchanged)
```

`ProjectionStore` lands in S4 as a *peer* of the coordinator (a machine the
coordinator folds with), never a field of a god struct.

---

## 8. Falsification

F1–F35 carry over **verbatim** — they test protocol behavior and buffer
strategy, which this draft does not change; the machines must pass them
in composition. The new suite falsifies the decomposition itself:

| # | trace | asserts |
|---|---|---|
| **F36** | **per-machine harnesses** | each machine's harness runs with no I/O, no tmux, no sibling machine, under 1s total: framing ~12 cases (F9–F12, F16 unit-level), ledger ~9 (begin/end pairing, body charging, retire-vs-terminate, FIFO depth 8), permit pools ~3 (exhaustion, release, typed-token non-crossing), outbound ~3 (byte bound, drain_all batching, full-backpressure), demand ~5 (the five states incl. Cancelling), attach ~4 (gate, probe, fail), queue ~4 (item/byte budgets, exact charging, pop-release), terminal ~2 (first-wins, retention), cancel ~3 (idempotent request, observe ack, atomic liveness), notify ~2 (install-replace, notify-on-transition). If any harness needs the coordinator to run, the split is wrong. |
| **F37** | **generic-free coordinator** | `RuntimeCore` compiles with zero type parameters (structural); one session drives `MailboxHandle<Bytes>` and a typed handle interleaved, all F1–F30 pass. |
| **F38** | **lock-domain loom** | loom model of the mailbox notify race (F17) plus outbound push/drain contention between driver and writer: no deadlock, no lost wakeup, latest-installed Waker wins. |
| **F39** | **named budget failures** | each of the five pool exhaustions yields its distinct, named error: `SubmitError::Busy` (accepted), dispatch-held (wire — observable as the entry remaining undispatched), `OutboundFull` (outbound bytes), `QueueFull`→`ConsumerTooSlow` (mailbox items), `QueueFull`→`ConsumerTooSlow` (mailbox bytes). One trace per budget. |
| **F40** | **directive purity** | structural: no machine type has a field referencing another machine, the registry, or a pool (compile-checked via a `static_assertions`-style macro or CI grep); machines communicate only through returned directives. |
| **F41** | **zero-alloc survives the split** | F31's counting-allocator flood test passes unchanged on the segmented runtime — the machine boundaries and the one virtual call per row add zero steady-state allocations. |

**F36 is the headline falsifier.** It is the sans-IO discipline's second
dividend, cashed: if the ledger's harness needs the framing machine or a
registry to run, this draft failed its one claim.

---

## 9. Deferral-ledger deltas

The split changes three entries on the standing ledger; the rest are
untouched.

- **`push_counted(item, byte_size)` — lands** (design2 §3.2.3). The deferral
  trigger (no home for exact byte accounting) dissolves: `ItemQueue` *is*
  the home, and the `size_of::<T>()` proxy disappears with it.
- **`Weak<Mutex<RuntimeCore>>` back-reference — dissolves** (design2
  §3.2.8). The trigger was cancel latency under long-running-no-body
  commands. With `CancelState` atomic and consumer-written (§4.3), the
  consumer needs no core reference at all: the sink observes cancel on its
  next mailbox lock. The remaining promptness concern (retiring a pending,
  never-begun entry) is served by the ordinary API-inbox message. If a
  measured case still needs faster retirement, the shape is a cancel
  channel into the driver's select loop — unchanged from design2's note.
- **The `Either` notify arm** stays deferred with its trigger (F29
  failure) — the split does not touch it.

---

## 10. What does not change

The respect list, explicit:

- The **demux model** — FIFO + number verification, never number-keyed lookup.
- The **dual-permit semantics** — accepted vs wire, independently sized,
  release points exactly as design2 §1.2.
- The **cancel lifecycle** — three-state, terminal retained, `AcceptedPermit`
  released at cancel, `WirePermit` held to terminator.
- The **attach barrier** — ordinary command sequence with probe, no app op
  before `Live`.
- The **buffer strategy** — `Bytes` everywhere, borrowed core, one
  refcount bump per routed line, `%output` lazy decode, Arc-retention
  bounds, `write_vectored` outbound (design3 in full).
- The **driver topology** — reader + driver + decoupled writer; the writer
  is required, not optional.
- The **consumer surface** — sync `execute()` shim and async
  `MailboxStream<T>` co-equal, both thin wrappers over the same mailbox
  core; neither canonical.
- The **Notify contract** — design2 §3.1, word for word.
- The **build order** — S1–S5 gates unchanged; this draft restructures S1's
  internals (machines land in S1: framing, ledger, permits, outbound,
  registry, mailbox quartet, coordinator; attach S2, demand S3, projections
  S4 as peers).
- The **falsification suite** — F1–F35 carried, F36–F41 added.

---

## 11. Costs and guardrails

The cost is honest and named:

- **~12 small files** instead of two god structs. More types, more
  interfaces — the cost lay-of-the-land §4.5 already conceded for *having*
  the sans-IO option, now paid where it buys harnesses.
- **One virtual call per routed row** — the `MailboxSink` dyn dispatch.
  Measured against F31/F41; a row already crosses a mutex, so the vtable
  hop is noise. If it ever measures otherwise, the fallback is an
  `enum AnySink` over the crate's known handle types — a mechanical change
  behind the registry, not a redesign.
- **The coordinator fold must stay thin.** Review invariant: no policy in
  `RuntimeCore` method bodies; a branch in the fold not present in a
  machine's `on_*` is a defect. This is F40's spirit, checked by review.
- **Directive-enum discipline.** Each machine's directive enum must stay
  small (≤7 variants); a directive enum growing past that is a machine that
  wants splitting (the rubric, re-applied).

Guardrails against over-fragmentation — the symmetric failure mode, and the
reason this draft is called "right-sized" rather than "maximal":

- If a piece's harness has fewer than two real asserts, it is not a
  machine; merge it back into its host.
- If two pieces always co-appear in every trace and share an invariant
  knot, they are one piece (this is why the mailbox keeps one lock).
- No message bus between machines; directives are returned, never queued.
- No event-sourcing or trait soup: the registry's `MailboxSink` is the
  only `dyn` in the runtime.

---

## 12. References

Prior rounds in this wave:

- [`design3.glm52.md`](/.design/control2/design3.glm52.md) — the buffer
  strategy this draft's data paths inherit verbatim.
- [`design2.glm52.md`](/.design/control2/design2.glm52.md) — the posture,
  the Waker contract (§3.1), the eleven recovered picks (§3.2) this draft
  re-homes.
- [`design-syn0.glm52.md`](/.design/control2/design-syn0.glm52.md) — the
  substrate and the module-layout seed (§4.9).
- [`design-syn0.ds4f.md`](/.design/control2/design-syn0.ds4f.md) — the
  mailbox contract (§3.3) restated as the sink policy (§3.5).
- [`design.m3.md`](/.design/control2/design.m3.md) — `push_counted`
  (§802-808) and the cancel lifecycle.
- [`design.gpt56t.md`](/.design/control2/design.gpt56t.md) — the dual
  permits and `SessionLimits` discipline.

Sibling drafts of this wave (unread per wave discipline — independent
outputs to be cross-compared in synthesis):

- [`design4.gpt56.md`](/.design/control2/design4.gpt56.md)
- [`design4.gpt56s.md`](/.design/control2/design4.gpt56s.md)

Orientation:

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) — §4
  sans-IO on both sides and the 2×2 matrix; §4.5 the costs; §7.8 the seam.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the wire
  facts the framing machine encodes.

Grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current singleton-sink parser; the framing machine's raw material.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current sync transport the coordinator fold replaces.
