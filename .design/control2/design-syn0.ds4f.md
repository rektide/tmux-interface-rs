---
type: Synthesis
title: "control2 synthesis — the demux-capable runtime, proven sync-first"
description: A cross-review and re-integration of the five control2 design acts (glm52, gpt56t, ds4f, k2-7, m3). States the wave's converged core (command-number demux, two sans-IO cores, strict framing, cancel-as-discard, attach-as-barrier, two-worker driver, replay conformance). Resolves the wave's real tensions — the demux key (FIFO submission order with the command number as verification, not prediction), slice scope and async timing (transport-first, sync-first, async as an additive arm), pipelining depth and the accepted-vs-wire two-permit accounting, worker topology and the stdin/stdout deadlock hazard, the Notify arms, the catalog one-vs-many question, and migration — into a single merged design. Produces merged type sketches for FramingCore, RuntimeCore, MailboxCore and Notify, a six-slice build order, a merged replay-trace suite, and a per-act cross-comparison.
resource: /.design/control2/design-syn0.ds4f.md
tags: [synthesis, control-mode, sans-io, command-number, fifo-demux, two-permit, runtime, mailbox, notify, build-order, cross-review]
status: draft
generated: { by: ai:deepseek-v4-flash, at: 2026-08-01T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-11-01
sources:
  - id: orientation-lay
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — the orientation for this wave"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
  - id: act-glm52
    resource: /.design/control2/design.glm52.md
    title: "control2 act (glm-5-2) — selections across every seam"
    author: ai:glm-5-2
  - id: act-gpt56t
    resource: /.design/control2/design.gpt56t.md
    title: "control2 act (gpt-5-6-terra) — demux-first transport"
    author: ai:gpt56t
  - id: act-ds4f
    resource: /.design/control2/design.ds4f.md
    title: "control2 act (deepseek-v4-flash) — reply routing by order, number as verification"
    author: ai:deepseek-v4-flash
  - id: act-k2-7
    resource: /.design/control2/design.k2-7.md
    title: "control2 act (kimi-k2.7) — sans-IO runtime + command-number demux"
    author: ai:kimi-k2.7-code
  - id: act-m3
    resource: /.design/control2/design.m3.md
    title: "control2 act (m3) — the sans-IO, command-number-demux foundation"
    author: ai:m3
---

# control2 synthesis — the demux-capable runtime, proven sync-first

## 0. Situation

The control2 wave began with two orientation documents —
[`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) (the map, which
deliberately refused to select within its nine open seams) and
[`tmux-protocol.md`](/.design/control2/tmux-protocol.md) (the protocol probe
that corrected the prior wave's "no request-id" claim). Five models then
wrote independent design acts. This synthesis does the cross-review and
re-integration the wave exists to produce.

The headline findings of the wave, accepted by all five acts and not
relitigated here:

- **Command-number demux is real.** `%begin`/`%end`/`%error` carry a
  monotonic per-command number; the current parser throws it away; the
  positional-slot runtime built on that throwaway is dissolved.
- **Sans-IO on both sides** — a runtime core and a mailbox core, separated by
  a runtime-neutral notification seam — dissolves `SessionBus` and the
  "blocking recv is canonical" lock-in.
- The catalog/runtime split, honest projections, the watch scenario, strict
  framing, and replay conformance all **survive** the correction.

What the acts still disagreed on, and what this synthesis resolves, is the
subject of §2. The merged design is §3, the build order §4, deferral §5,
falsification §6, and the cross-comparison §7.

---

## 1. Convergence: what all five acts agree on

The settled core. A successor design need not re-derive any of this.

1. **The positional singleton sink is gone.** Reply routing keys off the
   framing state, which now carries the command number (`InBlock {
   command_number }`), not a `BodySink`. All five acts say this; the only
   question is what the *demux key* is (§2.1).
2. **Two sans-IO cores.** A runtime/framing core (line grammar, reply
   routing, permit accounting, output-demand, projections) and a mailbox
   core (per-handle bounded queue + terminal record + cancel slot + notify
   slot). The parser is already sans-IO; the wave pushes the discipline
   through the stack.
3. **A runtime-neutral Notify seam.** The mailbox doesn't know whether the
   consumer is sync or async; the consumer installs a notifier, the runtime
   calls `.notify()`. Consensus on **enum over trait object** (the only
   disagreement is how many arms — §2.5).
4. **Strict two-state framing.** `OutsideBlock` / `InBlock`, structural
   header parsing (reject wrong arity, non-numeric number, nested `%begin`,
   `%end`/`%error` outside a block, terminator-number mismatch, body-line
   `%`-prefix treated as body), `ProtocolError` on violation, never
   reinterpreted as a row. Load-bearing contract 6, strengthened.
5. **Cancel = drain-and-discard with terminal retention.** After write,
   mark the entry discard, keep it until its terminator, drop body to
   discard, publish the terminal (kind `Cancelled`) to a retained record so
   a late `terminal_outcome()` still resolves. Before write, remove and
   never write.
6. **Attach is a management-request sequence, not a special framing case.**
   The startup block is the first request's reply; probe/baseline commands
   follow through the ordinary ledger; no application op is admitted before
   `Live`, so the catalog can truthfully resolve `Unsupported`.
7. **Two-worker sync driver as v1.** Reader + driver/pump; async is a
   second thin wrapper over the same core. The only disagreement is whether
   the core's outbound writes go through the pump or a separate writer
   (§2.4).
8. **Bounded admission.** Byte budgets + item budgets; permits gate
   `pending`; a bounded inbox over an unbounded queue is forbidden.
9. **Migration preserves the sync `execute`/`collect` surface.** A
   blocking collect over the new streaming core, so most call sites change
   only their import path.
10. **Replay conformance is the falsification discipline.** The runtime is
    real when recorded wire traces drive the core to expected outcomes.

---

## 2. The tensions, resolved

The wave's value is in what it disagreed on. Seven tensions, each with the
resolution this synthesis commits to.

### 2.1 [T1] The demux key: prediction vs. FIFO order  — the headline tension

The five acts split into two families on a question that determines whether
the core survives a second control client:

| family | acts | demux mechanism | requirement |
|---|---|---|---|
| **prediction** | gpt56t, k2-7, m3, (glm52) | assign the number locally at submit (`S+1`, `S+2` after startup block `S`), key the inflight table (`HashMap`/`BTreeMap`) by that predicted number; `%begin` looks it up | the number the client predicts must equal the number tmux emits — i.e. **diff = 1 per connection** |
| **order** | ds4f | demux by FIFO submission position (the head of `pending` owns the next `%begin`); the command number is a **verification token**, not a key | only reply ordering (guaranteed: serial per-client processing, `tmux-protocol.md` §3, §6) |

The prediction family carries a false-positive failure mode the order family
does not. The probe observed a command-number base of ~480 on a fresh server,
which is consistent with a **server-global** counter, not a per-connection
one. Whether diff = 1 survives a *second attached control client* issuing
commands is **unprobed** (the probe README's Q-1). If another client shares
the counter, our observed numbers skip; a strict prediction lookup then
either misroutes the reply or (in gpt56t's variant) kills the session with a
false `ProtocolError`.

**Resolution — FIFO order as the demux key, the command number as
verification.** The order family is robust to the counter being shared, to
skips, and to the base being arbitrary. It costs nothing the wave needs: the
number is still parsed and verified, pairing `%begin` ↔ `%end` (a mismatch
is a strict framing error), used as the observability/tracing vocabulary, and
asserted in replay traces. `last_number` is a **diagnostic**, not an
invariant. The protocol-error check "a `%begin` when `pending` is empty"
detects the same "tmux emitted a block we never submitted" class that the
prediction family detects by map lookup, without being fooled by a shared
counter.

This is not a rejection of prediction — it is a **sequencing**. The
reconciling path: ship FIFO; once a probe confirms diff = 1 holds under
multi-client contention, tighten verification to also assert at `%begin`
(`last_number + 1`). Verification at `%end` alone costs nothing and assumes
nothing; that is the correct v1 posture. (glm52's "learned from the first
`%begin` rather than assumed" is a partial mitigation — it fixes the *base*,
not the multi-client *skip* — and is subsumed: learn the base for
diagnostics, never rely on it for routing.)

**Falsifier that decides the argument:** a replay trace in which two
consecutive blocks carry numbers that jump by > 1 (simulating a second
client on a shared counter). The order family routes both blocks correctly
and records the skip; the prediction family kills the session. F16 in §6.

### 2.2 [T2] Slice scope: transport-first vs. foundation-first

| position | acts | what the first slice builds |
|---|---|---|
| **transport-first** | gpt56t | the command-number ledger + framing, under the **existing sync `execute` API**, with a deliberately small internal handle seam. No async, no waker/condvar mailbox, no subscriptions. "Do not add a public raw `Stream<String>` as a bridge — a second API to retract." |
| **foundation-first** | glm52 (slice F), m3 (build steps 1–3) | both cores + the Notify seam + drivers first; everything else re-hosted on them |

gpt56t's argument is the sharpest statement of the tension: the mailbox /
notify is a **second concurrency protocol with its own lost-wakeup and
ownership obligations**, and it should not delay, or be hidden inside, the
command-number correction. glm52's counter is that the cores *are* the
substrate A–D get re-hosted on, so F must exist first.

**Resolution — sync-first, two-phase.** Phase 1 builds the wire ledger under
the sync surface with a **minimal condvar-only mailbox** (the sync collect
path needs *some* wait mechanism; a `Mutex`+`Condvar` is std-only, no async
dependency, no waker). The async waker arm, the `Stream` adapter, and
subscriptions are **phase 2, additive on the proven core**. This honors
gpt56t's "don't build the async concurrency protocol before the ledger is
replay-proven" while keeping the mailbox-core-as-substrate end state that
glm52 and m3 argue for. The Notify enum ships with one arm in phase 1; the
waker arm is a pure addition (it does not change the mailbox or runtime
APIs). gpt56t's "don't expose a public `Stream<String>` bridge" holds: the
typed row surface waits for the catalog, but the *internal* mailbox handle
exists from phase 1 because cancellation and streaming rows both need it.

### 2.3 [T3] Pipelining depth and the two-permit accounting

The acts split on the *default* depth — gpt56t alone argues for a real wire
window (`max_wire_blocks` = 8, "large enough to exercise the real protocol
mechanism"); glm52, ds4f, k2-7 all default to 1 and promote when measured;
m3 defers the default entirely.

The durable contribution is **gpt56t's two-permit split**, which the other
acts miss:

| credit | held from | released at | bounds |
|---|---|---|---|
| `AcceptedPermit` | successful API admission | normal terminal result, **or local retirement on cancellation/overflow before reply completion** | pending user work and live consumer state |
| `WirePermit` | command-number allocation just before dispatch | matching `%end`/`%error`, or session death | ledger entries and discarded reply bodies |

This is the resolution. The two accounts are **structurally separate** — a
dropped request's caller state is freed immediately (its `AcceptedPermit`
releases) while its wire entry drains under its retained `WirePermit`. That
is the precise statement of the wave's "free at submit, route the reply by
number" rule, and it gives some of the cancellation-responsiveness benefit
ds4f only attributes to depth N. Defaults stay conservative:

- `max_accepted = 1` — one live consumer request at a time (today's
  behavior).
- `max_wire = 1` — one command on the wire (today's behavior). **The first
  knob to turn is `max_wire = 2`** with `max_accepted = 1`: a cancelled
  request's replacement is written while the old block drains, so tmux
  processes it immediately after — the depth-N cancellation-responsiveness
  argument, at bounded cost, without shipping general pipelining.

gpt56t's 8 is a *testing* argument (exercise the protocol mechanism), not a
*product* argument; the replay harness can exercise depth 8 (F2, F3) without
shipping it as the default. General depth N stays `[defer]` with a measured
trigger (§5).

### 2.4 [T4] Worker topology: decoupled writer vs. pump-writes-inline

ds4f, k2-7, gpt56t all have a **pump that owns the core AND writes stdin**.
glm52 splits: the **reader is the core's single mutator**; a separate
**writer thread** drains the core's `outbound` queue under its own lock.
These look interchangeable; they are not.

Under a pump that writes stdin inline, a **blocking stdin write stalls the
pump** — it can no longer feed stdout lines to the core, so the reader's
bounded channel fills, so the reader blocks, so tmux's stdout pipe fills,
so tmux stops draining its stdin. That is a **stdin/stdout deadlock**, and
it becomes reachable exactly when the wave wants pipelining: at `max_wire >
1`, a slow-to-drain tmux can leave our stdin pipe full. At depth 1 it is
harmless (the write for the next command happens only after the previous
reply, so tmux has drained); the point of the demux architecture is to
*stop* serializing, so the design must be safe at depth N from the start.

**Resolution — decoupled writer.** Two workers: (1) a **reader thread**
that enforces the byte-budgeted line reader and forwards complete lines
through the bounded wire inbox; (2) a **core driver** that owns `RuntimeCore`
and consumes lines + API messages, and (3) a **writer thread** that drains
the core's `outbound` queue into tmux stdin and may block safely. The reader
remains the core's single mutator; the writer is a drain-and-write sidecar
that never touches core state (glm52 §4.3's lock discipline: per-handle
mailbox locks on the reader path, one outbound lock on the writer path).
Under async the same shape is two tasks. The pump-writes-inline variant is
acceptable only if writes are made bounded/non-blocking (an async driver
naturally is); a sync pump is not.

### 2.5 [T5] Notify arms

glm52: `enum NotifyHandle { Condvar, Waker }`, closed. k2-7: same two arms
but `Waker(Arc<Mutex<Option<Waker>>>)`. m3: four arms — `Condvar`, `Waker`,
`Either` (both at once, "first wake wins"), `None`.

Two judgments settle it:

- **The `Waker` arm must be replace-on-poll.** `poll_next` registers
  `cx.waker()` on every poll; a stored `Waker` value alone cannot be
  updated. k2-7's `Arc<Mutex<Option<Waker>>>` is correct; glm52's raw
  `Waker` sketch is incomplete. Adopt k2-7's shape.
- **`Either` and `None` are over-engineering.** A single handle is driven
  by one consumer mode at a time; the cross-boundary case m3 guards is rare
  and self-admitted as possibly removable. `None` is just
  `Option<NotifyHandle>`.

**Resolution — two arms, with k2-7's waker storage:**

```rust
pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(Arc<Mutex<Option<std::task::Waker>>>),
}

impl NotifyHandle {
    pub fn notify(&self) {
        match self {
            NotifyHandle::Condvar(pair) => {
                let g = pair.0.lock().unwrap();
                pair.1.notify_all();
                drop(g);
            }
            NotifyHandle::Waker(cell) => {
                if let Some(w) = cell.lock().unwrap().as_ref() {
                    w.wake_by_ref();
                }
            }
        }
    }
}
```

**The lost-wakeup invariant is load-bearing and gets a dedicated stress
test** (F17): every push/terminate that transitions the mailbox
empty→nonempty (or appends to its terminal) calls `notify()` **while holding
the mailbox lock**; every `recv`/`poll_next` finding empty+nonterminal
installs/registers its handle **then re-checks the condition under the same
lock** before parking. This is the single subtle invariant of the consumer
seam; glm52 and m3 state it identically.

### 2.6 [T6] Catalog one-vs-many

glm52: **one `SchemaCatalog` with named facets** — "splitting forces a join
at every lookup because every facet keys off the same operation/event
identity." k2-7: **three catalogs** (`SchemaCatalog` + `CapabilityCatalog` +
`ProjectionCatalog`) wrapped in a `ProtocolCatalog` with
`available_at(observed) -> AvailableCatalog`. m3: single `Arc<SchemaCatalog>`,
deferred. ds4f: treats the catalog as an external resolver, agnostic.

**Resolution — one catalog with named facets, and k2-7's gate as a method.**
The join argument is decisive: every facet (invocation, reply shape,
availability, projection metadata, ordering evidence) keys off the same
operation/event identity, so splitting buys independence the design never
uses and pays a join every lookup. The four catalog philosophies the
orientation tabulated stack precisely when each lives in a facet. k2-7's
`available_at` — the "compiled ∩ observed" intersection computed after the
attach capability probe — becomes a method on the one catalog, not a second
type. And gpt56t's discipline holds: **the transport slice needs none of
this**, only a thin decoder lookup (`ReplyPlan`/`BodySink` compatibility
boundary or a `SchemaRef`), so the question is genuinely deferred to the
catalog slice (§4, S5).

### 2.7 [T7] Migration

glm52: `execute_collect` ergonomic default + thin compat shim, landing with
the first slice. gpt56t: the first slice **retains
`session.execute(command) -> Result<Command::Reply, Error>`** verbatim.
k2-7: keep `ControlSession`, deprecate later. ds4f/m3: out of scope.

**Resolution — gpt56t's, as the phase-1 contract.** The first slice changes
no public signature: `execute` becomes `submit + collect` over the new core.
This is the migration story embedded in the first deliverable rather than
bolted on later, and it is what makes the transport slice testable against
the existing command types (`NewSession`, `SplitWindow`, …) without a
consumer migration racing the transport risk. The new streaming/mailbox
surface lands additive in phase 2; `ControlSession` is deprecated only after
the core is replay-proven.

---

## 3. The merged architecture

### 3.1 FramingCore — pure line grammar, borrowed outcomes

Strict two-state framing (`tmux-protocol.md` §4, §7); the `InBlock` state
carries the command number. Structural header parsing: `%begin`/`%end`/
`%error` parsed in full (time, number, flags); wrong arity, non-numeric
number, `%end`/`%error` outside a block, nested `%begin`, and a terminator
whose number differs from the open block's number are all `ProtocolError`.
A `%`-prefixed line inside a block is body. Borrowed, alloc-free outcome per
line (glm52); the `%output` path uses a borrowed `OutputRef<'a>` that defers
octal decoding into a caller-supplied reuse buffer so the namesake watch loop
is steady-state allocation-free.

```rust
pub enum FramingOutcome<'a> {
    Continue,
    Begin  { command_number: u64, flags: u64 },
    Body   { command_number: u64, line: &'a str },
    End    { command_number: u64 },
    Error  { command_number: u64, message: &'a str },
    Notification(Notification),      // owned; low-volume path
    Output(OutputRef<'a>),           // borrowed; high-volume watch path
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

### 3.2 RuntimeCore — FIFO demux, two-permit accounting

The core owns framing, the pending queue, the two permit accounts, the
outbound byte queue, output-demand state, and the attach/probe/lifecycle
state. Sans-IO: a driver feeds lines/actions and takes events.

```rust
pub struct RuntimeCore {
    frame: FramingCore,
    pending: VecDeque<PendingRequest>,  // FIFO; demux by order, length <= accepted+wire bounds
    accepted: usize,                    // AcceptedPermit account
    wire: usize,                        // WirePermit account
    max_accepted: usize,                // v1: 1
    max_wire: usize,                    // v1: 1 (first knob to turn: 2)
    last_number: Option<u64>,           // diagnostic baseline, NOT a routing invariant
    outbound: VecDeque<Outbound>,       // drained by the writer driver
    output_demand: OutputDemand,        // Disabled / Enabling / Enabled / Disabling
    state: RuntimeState,                // Spawned -> ... -> Live -> Dead
}

struct PendingRequest {
    mailbox: MailboxId,
    accepted: bool,                     // holds an AcceptedPermit
    cancelled: bool,
    kind: RequestKind,                  // Application | Management
    body_kind: BodyKind,                // Rows | Raw | Empty (m3; consulted at the route site)
}
```

**Demux by order, verify by number.** On `%begin`, the head of `pending`
owns the block (a `%begin` with an empty `pending`, beyond the startup
request, is `ProtocolError`); the number is recorded. Body lines route by the
framing switch to the head's mailbox — or discard, if cancelled. On
`%end`/`%error`, the number **must equal the open block's number**
(mismatch = `ProtocolError`), the terminal is delivered to the owner's
mailbox (retained even for a cancelled owner), the request is popped, and
its `WirePermit` releases. The `Draining` state does not exist; its intent —
no misrouting — is served by the FIFO invariant *plus* number pairing, which
is a strictly stronger guarantee than slot retention.

**Permit rules.** `submit` grants an `AcceptedPermit` against
`max_accepted` and a `WirePermit` against `max_wire`; exhaustion is
`SubmitError::Busy` and no write is emitted. A request cancelled after
submission **releases its `AcceptedPermit` immediately** (its caller may
submit again) while retaining its `WirePermit` through the terminator — the
gpt56t two-permit benefit, adopted.

**Interface.**

```rust
impl RuntimeCore {
    pub fn submit(&mut self, req: SubmitSpec) -> Result<MailboxId, SubmitError>;
    pub fn cancel(&mut self, mailbox: MailboxId);
    pub fn push_line(&mut self, line: &str) -> Result<CoreEvent, ProtocolError>;
}

pub enum CoreEvent {
    Write(Vec<u8>),                     // outbound, to the writer driver
    Row { mailbox: MailboxId, line: String },
    Terminal { mailbox: MailboxId, outcome: TerminalOutcome },
    Notification(NotificationLine),     // opaque here; scope-routing is the subscription table's job
    SessionClosed(CloseCause),          // %exit, EOF, write failure, framing death; fails all pending once
}
```

`submit` returns `Write` (the core *emits* the command rather than letting
the driver write inline), keeping the core pure and write-order observable
for replay. `SubmitSpec` = `{ wire, route_to, body_kind, schema, terminal_only }`
(m3's shape: the runtime does not parse the wire or look at the command
name; it stamps, hands over, and waits for the block).

### 3.3 MailboxCore + Notify

The consumer-side core, shared `Arc<Mutex<MailboxCore<T>>>` between runtime
(push) and consumer (recv). Bounded by items and bytes; a push that would
exceed the budget terminalizes with `ConsumerTooSlow` (contract 4). Terminal
is a first-class record, set once, first-wins; the queue never stores it as
a sentinel. Cancel state survives drop. The notify handle lives inside the
locked core (glm52's "notify while holding the lock").

```rust
pub struct MailboxCore<T> {
    queue: VecDeque<MailboxItem<T>>,
    item_budget: usize,
    byte_budget: usize,
    terminal: Option<TerminalRecord>,
    cancel: CancelState,                // None / Requested / Acknowledged (m3)
    notify: Option<NotifyHandle>,       // installed by the consumer; Condvar-only in phase 1
}

pub enum MailboxItem<T> {
    Row(T),
    Raw(Vec<u8>),                       // for body_kind Raw
    Output(CoalescedOutput),            // coalesced %output chunks
}

pub struct TerminalRecord {
    pub kind: TerminalKind,             // End | Error | StreamClosed | Cancelled | MalformedTrailer
    pub cause: TerminalCause,
    pub tail: Option<Vec<u8>>,          // last body bytes for diagnostics
}

pub enum TerminalKind {
    End, Error, StreamClosed, Cancelled, MalformedTrailer,
}

impl<T> MailboxCore<T> {
    pub fn push(&mut self, item: MailboxItem<T>) -> Result<(), MailboxFull>;
    pub fn terminate(&mut self, terminal: TerminalRecord);
    pub fn try_recv(&mut self) -> Receive<T>;      // Item | Terminal | Pending
    pub fn recv(&mut self) -> Receive<T>;          // sync; parks on Condvar arm
    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Receive<T>;  // phase 2
    pub fn request_cancel(&mut self);              // survives drop; idempotent
    pub fn terminal_outcome(&self) -> Option<&TerminalRecord>;  // works after handle drop
    pub fn install_notify(&mut self, notify: NotifyHandle);
}
```

### 3.4 Drivers

Two workers for sync v1, with the **decoupled writer** of §2.4:

1. **Reader thread** — blocks on tmux stdout, enforces `max_line_bytes`
   before allocation (contract 5), forwards complete lines through a bounded
   wire inbox.
2. **Core driver** — owns `RuntimeCore`; a bounded, fair receive over the
   wire inbox + API inbox; on a line `push_line`, on a message
   submit/cancel; the reader is its single mutator.
3. **Writer thread** — drains the core's `outbound` queue into tmux stdin;
   may block; never touches core state.

Under async the same shape is two tasks (`select!` over stdout-read and the
job queue, drain-and-write for stdin), driven against the identical core
(k2-7's `drive_runtime`).

### 3.5 Catalog

One `SchemaCatalog` with named facets (invocation, reply spec, availability
= compiled ∩ observed, projection facet, ordering evidence), plus
`available_at(&CapabilitySnapshot)` as the gate method. The transport slice
needs only a thin decoder lookup — `ReplyPlan`/`BodySink` compatibility for
the existing `Command` types — and the facets are filled in with the
projection slice (§4, S5). The "is this catalog data?" test stands: if it
keys off operation/event identity it is a facet; if not (the capability
snapshot) it is a sibling field.

### 3.6 Consumer surface

`MailboxHandle<T>` wraps the `Arc<Mutex<MailboxCore<T>>>` + notify; exposes
`recv` (sync), `try_recv`, `poll_recv`/`Stream` (phase 2), `collect`,
`cancel`; `Drop` sets cancel and notifies the runtime through the parallel
slot; `terminal_outcome` survives drop (m3). `session.execute(cmd)` = submit
+ collect, verbatim (T7). The single-threaded-multiplexing answer is "the
async wrapper + `select!`"; a sync daemon that refuses async drives several
handles with a manual `try_recv` poll loop — documented, not built.

---

## 4. Build order

| slice | proves | ships |
|---|---|---|
| **S1 — wire ledger under the sync surface** (≈ glm52 F∩A + gpt56t's transport act) | framing grammar + number pairing; FIFO demux; two-permit accounting; cancel-as-discard with terminal retention; bounded admission; Busy | `FramingCore`, `RuntimeCore` (FIFO, permits = 1/1), `MailboxCore<T>` with Condvar-only notify, reader + core-driver + writer, `session.execute` unchanged |
| **S2 — attach barrier + capability probe** (≈ glm52 B) | `Spawned → … → ProbingCapabilities → Live`; catalog refuses declared-Unsupported work; management requests through the ordinary ledger | `CapabilitySnapshot`, attach/probe command sequence, `Live` gate |
| **S3 — async arm** (additive; gpt56t's deferral lifts) | Waker notify arm, `Stream` adapter, the 2×2 driver matrix, no lost wakeups | `NotifyHandle::Waker`, `poll_recv`, `MailboxStream<T>` |
| **S4 — output demand + zero-copy `%output`** (≈ glm52 C) | `OutputDemand` SM; `%output`/`%extended-output`/`%pause`/`%continue` routing; `OutputGap` terminal; coalescing default; local-view honesty | `OutputDemand`, `OutputRef` reuse buffer |
| **S5 — projections + catalog facets** (≈ glm52 D) | `ObjectState<T>`; refresh-fence tainting to `Stale`; only-Complete-publishes-`Known`; `OrderingEvidence` enforced | `ProjectionStore`, `ProjectionFacet`, the faceted `SchemaCatalog` |
| **S6 — schema generation** (≈ glm52 E) `[defer]` | one declaration → typed struct + format + decoder + projection + availability | the generator; converges `commands/` `variables/` `formats/` |

**S1 is the gate.** Everything after is contracts on top of a proven ledger.
F2/F3 (pipelined depth-2 traces) run in the S1 harness even though the
product default is 1/1, so the protocol mechanism is exercised where it costs
nothing. The async arm (S3) does not begin until S1's replay suite passes —
that is gpt56t's ordering, adopted.

---

## 5. Deferred, with named triggers

- **Pipelining depth > 1 (`max_accepted`/`max_wire` > 1/1).** *Trigger:* a
  measured consumer whose round-trip latency dominates, or a management
  command observably blocked behind a long streaming reply. *First step, not
  the whole ladder:* `max_wire = 2` with `max_accepted = 1` for
  cancellation responsiveness (§2.3). *Cost to promote:* pick a backpressure
  policy on write-side exhaustion.
- **`Collection` subscription scope.** *Trigger:* a consumer needing
  cross-pane-in-window or cross-session scope where `Global` + client filter
  is measurably too lossy/late.
- **Reattach.** *Trigger:* a probe shows tmux preserves useful server state
  across a control-client crash **and** we accept best-effort reattach with
  no correlation to the dead client's in-flight request.
- **Schema generation (S6).** *Trigger:* the catalog surface is settled
  enough to generate against; hand-written builder maintenance starts
  dominating.
- **Write-side / bidirectional replay.** *Trigger:* a write-path bug that
  read-side replay cannot reproduce. (The core's `Write`-as-event shape keeps
  the mechanism free even when the harness isn't shipped.)
- **Multi-client output-demand probe** (`lay-of-the-land.md` §7.4). Not a
  build decision — a precondition: does a second client's toggle corrupt
  this client's `%output` stream? Until probed, the SM is honest about its
  local view and the type says so.
- **Prediction-based `%begin`-time verification.** *Trigger:* a probe
  confirms diff = 1 survives multi-client contention. Until then, FIFO +
  `%end`-time pairing is the invariant (§2.1).

---

## 6. Falsification: the merged replay suite

The wave's discipline, consolidated. S1 gates on F1–F18; S2 on F19; S4 on
F20; S5 on F21–F22.

| # | trace | asserts |
|---|---|---|
| F1 | startup baseline | attach block's number seeds `last_number`; `Live` gates app ops |
| F2 | two pipelined commands (harness depth 2) | driver receives two writes before either terminator; A's rows → A, B's → B; outbound command numbers asserted, not just decoded values |
| F3 | long reply then short reply | B written while A's block is open; A's entire block completes before B begins; ownership correct |
| F4 | demux-by-order with number pairing | A then B; rows route by FIFO; each `%end` number equals its `%begin` |
| F5 | cancelled first reply | A is discard after write; B written and delivered; A's rows never reach B; A's terminator frees only A's `WirePermit` |
| F6 | pending cancellation | a request cancelled before allocation is never written; both permits released |
| F7 | `%error` | terminates only entry N with tmux's error; frees N's credits |
| F8 | reply-body limit | exceeding `max_reply_body_bytes` → Discard + `ResponseTooLarge`; wire credit held to terminator |
| F9 | `%begin` with empty `pending` (beyond startup) | `ProtocolError` |
| F10 | mismatched terminator number | `ProtocolError`; never delivered as a row |
| F11 | nested `%begin` / `%end` outside block / malformed or non-numeric header | `ProtocolError` |
| F12 | notification boundary | notification outside a block → handler; `%`-prefixed non-frame inside a block → body sink |
| F13 | bounded admission | accepted and wire saturated → `Busy`; no hidden unbounded pending |
| F14 | `%exit` / EOF / writer failure mid-block | `SessionClosed`; every pending terminalized exactly once |
| F15 | oversized line | capped scan fails before over-allocation; session closes |
| F16 | number-skip tolerance | blocks whose numbers jump > 1 (simulated second client) route correctly by order; skip recorded as diagnostic — the falsifier that decides T1 |
| F17 | lost-wakeup | consumer `recv` between empty-check and notify-install wakes anyway; stress harness with adversarial scheduling |
| F18 | terminal retention after drop | handle dropped before terminal; `terminal_outcome` still resolves |
| F19 | attach barrier | no app op admitted before probe reply consumed; capability snapshot precedes `Live` |
| F20 | output-demand local view | single client: toggle transitions deterministic and reversible; `%output` arrives iff local view Enabled |
| F21 | only-Complete-publishes-Known | 35-field pane snapshot → `Known`; 3-field dynamic row does not overwrite |
| F22 | refresh-fence tainting | relevant event during in-flight snapshot → `Stale { last_known }`, not `Known` |

F4/F5/F9/F10 are the traces the prior runtime could not express: the number
was thrown away (F4, F10), `Draining` existed to hide the routing problem
(F5), and an empty `pending` was indistinguishable from a legitimate
`%begin` (F9).

---

## 7. Cross-comparison of the five acts

| | glm52 | gpt56t | ds4f | k2-7 | m3 |
|---|---|---|---|---|---|
| **scope** | everything | transport only | runtime core only | everything | foundation only |
| **demux key** | prediction (HashMap) | prediction (ledger) | **order + verify** | prediction (HashMap) | prediction (BTreeMap) |
| **permits** | 1 combined, promote | **two-permit**, wire 8 | 1 combined | 1 combined | deferred |
| **notify** | enum, 2 arms | deferred | undeclared | enum, waker-as-Arc | enum, 4 arms |
| **catalog** | one-with-facets | deferred (thin) | agnostic | three catalogs | one, deferred |
| **driver** | reader + writer | reader + pump | reader + pump | reader + pump | deferred |
| **attach** | phases | command-number barrier | management requests | Startup state | `ToRuntime` route |
| **replay traces** | 7 | **13 (most rigorous)** | 10 | 6 criteria | 5 falsifications |

**design.glm52.md** — the comprehensive route-finder. The most complete
selection across every seam, each with justification + falsifiable claim +
cost. Its standout contributions: the two-driver **lock discipline** ("the
reader driver is the runtime's single mutator"); **zero-copy `OutputRef`**;
the **borrowed `FramingOutcome`**; deferral **with triggers** as a pattern;
the learned-from-first-`%begin` baseline (superseded by FIFO, but the right
instinct about not trusting the base). Weaknesses: picks a lot that need not
be forced in one act; the raw-`Waker` notify sketch misses replace-on-poll
(T5); keying `pending` by predicted number inherits the prediction risk (T1).

**design.gpt56t.md** — the discipline hammer. The sharpest correctness
argument in the wave: keep the public API stable while proving the ledger;
"don't hide a second concurrency protocol inside the command-number
correction"; `execute_raw`/command-sequence syntax excluded as a correctness
boundary; **the two-permit accounting** (the wave's best resource model);
the **13-trace proof sequence** including *assert command numbers on
outbound actions*; the "one active block vs many pending replies"
distinction. Weaknesses: makes diff = 1 a session-killing invariant without
the multi-client probe — the exact false-positive failure mode FIFO avoids;
the 8-deep wire window is a testing rationale promoted to a default; defers
the mailbox entirely, so its own slice can't express consumer cancellation
cleanly.

**design.ds4f.md** — the robustness theorist. Carries the wave's strongest
single idea: **FIFO submission-order demux with the command number as
verification**, robust to a server-global counter and unprobed multi-client
contention; plus the load-bearing nine restated under demux as one table, the
empty-pending-`%begin` check, and the "Draining intent survives by a strictly
stronger guarantee" argument. Weaknesses: narrowest scope (declines notify,
catalog, scope); the pump-writes-inline driver carries the unflagged
stdin/stdout deadlock hazard (T4); its combined permit releases only at
terminal, missing gpt56t's accepted-permit-immediate-release refinement.

**design.k2-7.md** — the balanced full act. The best structured for
cross-review: explicit **"what this act preserves / what it dissolves"**
lists; the correct **`Arc<Mutex<Option<Waker>>>`** waker storage; a clean
two-thread driver with ownership spelled out; honest **open questions for
cross-review**. Weaknesses: the three-catalog decomposition is the one pick
this synthesis pushes back on (T6); prediction-family demux without the
multi-client question; `Box<dyn Any + Send>` in `ReplyReady` is an escape
hatch that leaks the row-shape problem rather than solving it; the submit
lifecycle diagram is muddier than gpt56t's two-case cancellation table.

**design.m3.md** — the architect. The richest type-level foundation: the
fullest **MailboxCore** (MailboxItem, TerminalRecord with tail, CancelState,
Receive), the **lost-wakeup rule** stated crisply, the end-to-end **watch
walkthrough** as a concrete check, and an honest uncertainty list (byte-budget
proxy, body_kind-in-framing trade, `Either` over-engineering) — each named so
a follow-up can sharpen it. Weaknesses: defers two of the most load-bearing
seams (worker topology, pipelining depth), leaving no complete route; the
BTreeMap key (prediction family); the `Either`/`None` notify arms are
self-admitted over-engineering (T5); `size_of::<T>()` as a byte proxy is a
known rough edge.

**Characterization in one line each:** glm52 maps and selects the whole
route; gpt56t is the one to build the first slice from; ds4f is the
correction's purest expression; k2-7 is the most reviewable draft; m3 is the
foundation the consumer surface deserves.

---

## 8. What this synthesis leaves open

Nothing is left open by omission. These are the seams this synthesis *picks*
or defers, so a reviewer can attack them directly:

- **The FIFO-vs-prediction question is settled but probed later.** F16 makes
  the robustness claim checkable now; the multi-client counter probe
  (`.test-agent/tmux-pipelining/`) decides whether prediction can later
  tighten `%begin`-time verification.
- **`max_wire = 1` vs 2.** The two-permit structure is adopted; the default
  value is the one empirical knob the wave cannot close by argument. F5/F6
  exercise both.
- **The `Either`/`None` notify arms** are rejected, but the cross-boundary
  case they guarded (async wrapper over a sync handle) should be pinned by a
  test when S3 lands, not assumed away.
- **The catalog one-vs-many** is picked (one-with-facets) but genuinely
  deferred to S5, when there is something to join against.
- **The async arm's exact shape** (S3) — runtime-neutral by construction; the
  consumer's choice of tokio/async-std/mini-runtime is outside the crate.

The discipline this synthesis preserves from the orientation: selections are
made **separately, with a falsifiable claim and a cost**, so that each is
attackable without taking down the rest.

---

## 9. References

Orientation (this wave):

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) — the map;
  §3 correction, §4 sans-IO, §7 the seams.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the wire facts
  (§2 command number, §3 pipelining, §6 guarantees) and the "InBlock {
  command_number }" observation (§7).

The five acts:

- [`design.glm52.md`](/.design/control2/design.glm52.md)
- [`design.gpt56t.md`](/.design/control2/design.gpt56t.md)
- [`design.ds4f.md`](/.design/control2/design.ds4f.md)
- [`design.k2-7.md`](/.design/control2/design.k2-7.md)
- [`design.m3.md`](/.design/control2/design.m3.md)

Canonical prior wave (load-bearing):

- [`stream.md`](/.design/command/stream.md) — the watch scenario, schema
  substrate; §9's pipelining claim is corrected by the protocol probe.
- [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md) —
  the catalog/runtime split, honest projections.
- [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) — the
  load-bearing nine, the catalog side, the minimum slice.

Grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the current
  singleton-sink parser; throws away the command number at `:80`.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current sync transport; one in-flight slot, unbounded channel.
- [`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) — the
  probe scripts; Q-1 (multi-client counter) is the open empirical question
  that F16 and the §8 prediction trigger hang on.
