---
type: Design act (round 2 — throughput-first rewrite)
title: "control2 design2 — a pipelined interface-control runtime"
description: A second design act for the control2 wave, rewritten from the ground up around the crate's actual purpose. The syn0 syntheses converged on the substrate (FIFO demux, dual permits, sans-IO cores, three-state cancel, attach-as-barrier, decoupled writer) but defaulted to depth 1 — a conservative inheritance from gpt56t's build-order discipline that, applied as a product default, throws away the entire reason command-number demux exists. This act reframes the runtime as a high-throughput pipelined interface-control system: real wire depth (8+), real consumer concurrency (max_accepted >= max_wire), the decoupled writer as a required component (not optional infrastructure), and the async consumer surface as a co-equal part of the foundation (not a deferred additive arm). Integrates the Waker reconciliation (bare Waker, replaceability via mailbox lock), re-adjudicates the eleven ideas the syntheses silently dropped, and produces a build order where the sync + async consumer surfaces land together once the replay suite gates the core.
resource: /.design/control2/design2.glm52.md
tags: [design, design2, control-mode, sans-io, throughput, pipelining, dual-permits, async-first, waker-reconciliation, build-order, falsification]
status: draft
generated: { by: ai:glm-5-2, at: 2026-08-01T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-11-01
sources:
  - id: syn0-glm52
    resource: /.design/control2/design-syn0.glm52.md
    title: "control2 synthesis (glm-5-2) — the route through the five acts"
    author: ai:glm-5-2
  - id: syn0-ds4f
    resource: /.design/control2/design-syn0.ds4f.md
    title: "control2 synthesis (deepseek-v4-flash) — the demux-capable runtime, proven sync-first"
    author: ai:deepseek-v4-flash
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
  - id: orientation-lay
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — the orientation for this wave"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
---

# control2 design2 — a pipelined interface-control runtime

## 0. Situation and reframing

The control2 wave produced five design acts and two syn0 syntheses. The
syntheses converged on nearly the entire substrate — FIFO demux with
the command number as verification token, dual permit pools, sans-IO
cores, three-state cancel, attach-as-barrier, the `execute = submit +
collect` reduction. This is settled; design2 accepts it as the
baseline.

What the syntheses got wrong was the **posture**. They shipped the
converged substrate under depth-1 defaults (`max_wire = 1, max_accepted
= 1`) — behavioral equivalence to today's one-in-flight-at-a-time
transport. The stated justification was gpt56t's "prove the transport
before trusting it at depth" discipline. That is a sound **build-order**
argument (the replay suite must gate the core before consumers rely on
it); it is not a sound **product default** for a crate named
*tmux-interface-control*. Command-number demux exists to enable
pipelining. Defaulting to depth 1 throws away the entire reason the
correction was made.

This act reframes the runtime as what it is: **a high-throughput,
pipelined interface-control system where the consumer issues many
commands concurrently, tmux processes them serially in submission order
(W1+W4), and the runtime's job is to keep the wire full and the
consumer multiplexed.**

The practical consequences of the reframing:

1. **Real defaults, not conservative ones.** `max_wire = 8, max_accepted
   = 32` as starting defaults (configurable via `SessionLimits`). The
   replay suite exercises depth 8 as a matter of course, not as a
   special case.
2. **The decoupled writer is required, not optional.** At `max_wire >
   1` the stdin/stdout deadlock is reachable (slow-draining tmux → our
   stdin write blocks → reader can't drain stdout → tmux can't drain
   stdin). The decoupled writer (reader thread + writer thread, bounded
   `outbound` queue between core and writer) is the structural fix.
   Without depth > 1 there is no buffer to drain and the decoupled
   writer is pointless; with depth > 1 it is mandatory. They are a
   package deal.
3. **The async consumer surface is co-equal with sync, not deferred.**
   At `max_accepted > 1` the consumer holds many `MailboxHandle<T>`
   instances and must multiplex. Sync multiplexing is a `try_recv()`
   poll loop (documented, not built). Async multiplexing is `Stream` +
   `select!`/`FuturesUnordered` — the natural shape. The async arm is
   not an "additive arm" layered on after the sync core is proven; it
   is half of the consumer surface, and it lands in the same slice as
   sync once the replay suite gates the core.

What design2 still inherits from the syntheses without re-deriving:
FIFO demux, dual permit *pools* (note: two **kinds** of permits, each
independently sized to any number — not "two permits total"), sans-IO
cores, three-state cancel, attach-as-barrier, strict framing,
zero-copy `OutputRef`, and the `execute = submit + collect` reduction
as the sync compatibility shim.

---

## 1. The throughput model

Named explicitly so the rest of the document can reference it.

### 1.1 What depth means

Two independent bounds, each a `usize` in `SessionLimits`:

| bound | bounds | analogy |
|---|---|---|
| **`max_wire`** | commands written to tmux stdin without their `%end`/`%error` | the in-flight wire window |
| **`max_accepted`** | requests the consumer has submitted without their terminal | the consumer's outstanding-request budget |

tmux processes commands **serially per client** (W1+W4,
[`tmux-protocol.md`](/.design/control2/tmux-protocol.md) §3, §6). So
`max_wire` is not about parallel server-side processing — it is about
**hiding round-trip latency**. With `max_wire = 8`, tmux starts command
#2 the instant command #1's `%end` arrives, without waiting for the
client to read #1's reply and write #2. Under a 1ms socket round-trip,
depth 1 caps throughput at ~1000 commands/sec; depth 8 raises the
ceiling 8× (bounded by tmux's own processing rate). For burst patterns
(initial state sync, bulk configuration) the difference is the
difference between "snappy" and "sluggish."

`max_accepted` is the consumer's concurrency budget. At `max_accepted =
32` the consumer can submit 32 requests in a burst; they fill `pending`,
and the runtime dispatches up to `max_wire` of them to the wire at a
time, holding the rest until wire permits free. The consumer observes
replies on each `MailboxHandle<T>` independently, in any order.

### 1.2 Why the dual-permit model (not one combined permit)

gpt56t's refinement, adopted by both syntheses. Two permit **pools**,
each independently sized:

| pool | held from | released at | bounds |
|---|---|---|---|
| **`AcceptedPermit`** (limit `max_accepted`) | successful `submit()` | normal terminal, or local retirement on cancel/overflow | consumer's outstanding requests + their live mailbox state |
| **`WirePermit`** (limit `max_wire`) | command-number allocation at dispatch to the wire | matching `%end`/`%error`, or session death | ledger entries + discarded reply bodies on the wire |

The separation matters at `max_accepted > max_wire` — the realistic
case. A consumer submits 32 requests (`max_accepted = 32`); the runtime
dispatches 8 to the wire (`max_wire = 8`); the remaining 24 sit in
`pending` holding `AcceptedPermit`s but not `WirePermit`s. When a wire
entry terminates, its `WirePermit` releases and the next `pending` entry
is dispatched. A cancelled request releases its `AcceptedPermit`
immediately (the consumer can submit a replacement) while its
`WirePermit` is held until its block drains — so the cancelled request's
mailbox state stays bounded. A single combined permit cannot express
"32 pending, 8 on the wire" — it forces the consumer to block at the
wire depth.

### 1.3 The consumer surface, by concurrency regime

| `max_accepted` | sync consumer | async consumer |
|---|---|---|
| 1 | `execute()` blocks (today's behavior; compatibility shim) | `Stream` + `await` on one handle at a time |
| N > 1 | `try_recv()` poll loop over N handles (documented pattern, not built) | `Stream` per handle + `select!` / `FuturesUnordered` |

The sync `max_accepted = 1` shape exists for compatibility and simple
use. The **natural consumer surface for throughput is async**: N
`MailboxStream<T>` instances multiplexed via `FuturesUnordered`, each
independently cancelable, each independently polled. This is why the
async arm is not deferred (§5).

### 1.4 The buffering model — what fills, what drains, and why the decoupled writer is required

Four buffers, each bounded:

| buffer | lives in | filled by | drained by |
|---|---|---|---|
| `pending: VecDeque<PendingRequest>` | `RuntimeCore` | `submit()` | dispatch to wire (releases nothing yet); terminator (pops entry) |
| `outbound: VecDeque<Outbound>` | `RuntimeCore` | the core (on `submit`, on `OutputDemand` toggle) | the **writer thread** |
| reader→driver inbox (bounded channel) | between reader and driver threads | the reader thread (complete lines) | the driver (feeds core via `push_line`) |
| `MailboxCore<T>.queue` | per-handle, `Arc<Mutex<…>>` | the runtime (on body/terminal routing) | the consumer (`recv` / `poll_recv`) |

At `max_wire = 1` the `outbound` queue never has more than one entry
(the next write happens only after the previous reply). The writer
thread is pointless — the driver could write inline. **But `max_wire =
1` is not the target.**

At `max_wire > 1` the `outbound` queue can accumulate entries when tmux
is slow to drain its stdin. If the driver writes inline (pump-writes-
inline, the ds4f/k2-7/gpt56t pattern), a blocking stdin write stalls
the driver, which stalls the reader inbox, which stalls the reader,
which stalls tmux's stdout draining, which stalls tmux's stdin
processing → **stdin/stdout deadlock** (ds4f-syn §2.4 T4). The
decoupled writer breaks the cycle: the writer thread owns stdin and may
block safely; the driver never touches stdin; the reader keeps draining
stdout. The `outbound` queue is the buffer that makes this possible.

**The decoupled writer and `max_wire > 1` are a package deal.** You
don't build one without the other. design2 ships both, together, in
slice 1.

---

## 2. What design2 inherits as settled (the substrate, restated under the throughput framing)

The syntheses converged on all of this; design2 accepts it as
baseline. Restated in throughput-first vocabulary:

- **Demux:** FIFO `VecDeque<PendingRequest>` head as the routing key;
  the command number is recorded at `%begin`, verified at `%end`/
  `%error`, used for tracing, asserted in replay. The queue works
  identically at length 1 and length 32. `[credit:ds4f]`
- **Permits:** two independently-sized pools — `AcceptedPermit` and
  `WirePermit` — enabling `max_accepted` and `max_wire` to differ.
  `[credit:gpt56t]`
- **Cores:** two sans-IO cores (`FramingCore`, `MailboxCore<T>`)
  separated by a Notify seam. The core is driven by a driver that
  feeds lines and takes events. `[credit:glm52, m3, k2-7]`
- **Cancel:** three-state `CancelState::{None, Requested,
  Acknowledged}`; body lines for a cancelled owner are discarded on
  the routing switch; terminal record retained so late
  `terminal_outcome()` resolves; `AcceptedPermit` released at cancel,
  `WirePermit` held to terminator. `[credit:m3, ds4f, gpt56t]`
- **Framing:** strict two-state (`OutsideBlock` / `InBlock`);
  structural header parsing; `ProtocolError` on violation. The number
  on `%begin` is recorded; the number on `%end` must match.
- **Attach:** ordinary command sequence with a probe barrier;
  `Spawned → AwaitingStartupBegin → DrainingStartup →
  ProbingCapabilities → Live`. `[credit:gpt56t]`
- **Catalog:** one `SchemaCatalog` with named facets now; k2-7's
  three-catalog decomposition is a mechanical refactor at slice 5.
  `[syn:glm52 + k2-7]`
- **Driver:** **decoupled writer is required** — reader thread is the
  core's single mutator; writer thread drains `outbound`; the driver
  orchestrates both and owns `RuntimeCore`. `[credit:glm52, ds4f-syn
  §2.4]`
- **Migration:** `execute() = submit + collect` as the sync shim; the
  async surface is the primary consumer surface for throughput.
  `[credit:k2-7, gpt56t]`

---

## 3. The picks within the new seams

### 3.1 [T0] The Waker storage contradiction — resolved

The one direct disagreement between the two syntheses. glm52-syn §3.5
(line 417-420) picks the bare `Waker`; ds4f-syn §2.5 (line 264-267)
picks `Waker(Arc<Mutex<Option<Waker>>>)`. glm52-syn's overhead argument
("adds a lock the Waker doesn't need") vs ds4f-syn's correctness
argument ("a stored Waker alone cannot be updated on re-poll").

**Reconciliation `[pick]` `[syn]`:** bare `Waker`, with replaceability
located in the mailbox lock. The `NotifyHandle` lives inside
`MailboxCore<T>`, which is behind `Arc<Mutex<MailboxCore<T>>>` shared
between runtime and consumer. To replace the `Waker`, the consumer
locks the mailbox and swaps the variant. The mailbox lock IS the
replaceability mechanism. ds4f-syn correctly identifies that glm52's
original sketch didn't spell this out — but the fix is one sentence of
contract, not an inner `Mutex`.

```rust
pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(std::task::Waker),  // bare; replaceability via mailbox lock
}

// Contract (load-bearing):
// Every consumer-side re-poll that finds empty+nonterminal MUST:
//   1. lock the mailbox
//   2. install cx.waker().clone() into notify (replacing the prior Waker)
//   3. re-check the queue/terminal condition under the same lock
//   4. only then return Pending
```

**Cost:** zero. **Falsifier:** F17 (lost-wakeup stress) extended with
rapid re-poll using distinct `Waker` values; the latest registration
must win. `[credit:glm52-syn for the shape; ds4f-syn for the contract]`

### 3.2 The eleven recovered ideas — re-adjudicated

Each was silently dropped by both syntheses. Each gets an explicit
`[adopt]` / `[reject]` / `[defer]` here.

#### 3.2.1 m3's `Cancelling` output-demand state — `[adopt]`

**Source:** [`design.m3.md:574-591`](/.design/control2/design.m3.md).

m3's five-state machine adds `Cancelling` — reachable from `Enabling`
when `disable()` arrives before the enable-toggle's `%end`. Both
syntheses silently narrowed to four states. **Cost:** one transition,
one trace (F23). `[credit:m3]`

#### 3.2.2 gpt56t's pre-decode body-byte charging — `[adopt]`

**Source:** [`design.gpt56t.md:97-108, 149-150`](/.design/control2/design.gpt56t.md).

Charge each body line's raw wire bytes to `PendingRequest.body_bytes`
**before** decoding, so `max_reply_body_bytes` is enforced pre-decode.
A body line whose raw size is under `max` but decodes to over `max`
(octal expansion) would OOM under post-decode charging; under
pre-decode it discards cleanly. **Cost:** one `usize` per
`PendingRequest`, one addition per body line. **Falsifier:** F24.
`[credit:gpt56t]`

#### 3.2.3 m3's `push_counted(item, byte_size)` — `[defer]`

**Source:** [`design.m3.md:802-808`](/.design/control2/design.m3.md).

m3's fix for the `size_of::<T>()` byte-proxy rough edge on
`MailboxItem::Row(T)`. v1 uses the proxy (the runtime is the only
pusher and knows the wire byte size). **Trigger:** a measured case
where the proxy is wrong by >2×. `[credit:m3]`

#### 3.2.4 gpt56t's `ProtocolDiagnostic` channel — `[adopt]`

**Source:** [`design.gpt56t.md:253, 300-303`](/.design/control2/design.gpt56t.md).

Unknown/unrecognized outside-block lines surface as a typed
`CoreEvent::Diagnostic` and forward to `tracing`, never silently
dropped. **Cost:** one `CoreEvent` variant. **Falsifier:** F25.
`[credit:gpt56t]`

#### 3.2.5 gpt56t's `SessionLimits` with `NonZeroUsize` — `[adopt]`

**Source:** [`design.gpt56t.md:139-147`](/.design/control2/design.gpt56t.md).

```rust
pub struct SessionLimits {
    pub max_accepted: NonZeroUsize,           // may not be zero
    pub max_wire: NonZeroUsize,               // may not be zero
    pub max_line_bytes: usize,
    pub max_reply_body_bytes: usize,
    pub reader_inbox: ByteQueueLimit,
    pub mailbox: MailboxLimits,
}
```

The `NonZeroUsize` on `max_accepted`/`max_wire` encodes "may not be
zero" at the type level — a zero-depth runtime cannot be constructed
through `SessionLimits`. **Cost:** two wrapper types. `[credit:gpt56t]`

#### 3.2.6 gpt56t's `DiscardReason` / `WriterResult` / `transport_closed()` — `[adopt]`

**Source:** [`design.gpt56t.md:105-108, 242-243`](/.design/control2/design.gpt56t.md).

Discard carries a reason (`Cancelled`, `ResponseTooLarge`,
`ConsumerTooSlow`, `MalformedTrailer`); the writer reports
`WriterResult` back; transport-close is a distinct driver-trait method.
The syntheses' flattened `SessionClosed(CloseCause)` loses the
granularity. **Cost:** a few enum variants. **Falsifier:** F8 asserts
`DiscardReason::ResponseTooLarge`; F14 asserts `transport_closed`
distinct from `%exit`-induced `SessionClosed`. `[credit:gpt56t]`

#### 3.2.7 k2-7's `ToggleOutput` as distinct `CoreOutput` variant — `[reject]`

**Source:** [`design.k2-7.md:166`](/.design/control2/design.k2-7.md).

The output-demand toggle is a `refresh-client -f no-output` tmux
command; under the core-emits-`Write`-as-event pattern, its
`%begin..%end` is already replay-observable. A distinct variant
duplicates what `Write` already carries. `[credit:k2-7]` for naming
the concern; the cheaper mechanism wins.

#### 3.2.8 k2-7's `Weak<Mutex<RuntimeCore>>` in `MailboxHandle` — `[defer]`

**Source:** [`design.k2-7.md:370`](/.design/control2/design.k2-7.md).

The consumer's `Drop` would signal the runtime directly for immediate
cancel. In v1, `CancelState` lives on `MailboxCore`, which the runtime
locks on every body-line routing decision — cancel is observed within
one body-line of arrival. **Trigger:** a measured case where
one-body-line latency is too slow (long-running command with no body
output). At that point the shape is a cancel-channel into the driver's
select loop, not a shared `Mutex<RuntimeCore>`. `[credit:k2-7]`

#### 3.2.9 ds4f's AtomicBool "belt-and-suspenders" rationale — `[adopt]`

**Source:** [`design.ds4f.md:322-324`](/.design/control2/design.ds4f.md).

The `cancel_requested: AtomicBool` is a **liveness** defense: the
runtime consults it on every body-line inspection even when the
API-inbox cancel message cannot get through (inbox saturated). Adopt
the rationale as a named invariant. **Cost:** one doc comment.
**Falsifier:** F26. `[credit:ds4f]`

#### 3.2.10 ds4f's "round-trip removal" as distinct depth benefit — `[adopt]`

**Source:** [`design.ds4f.md:289-292`](/.design/control2/design.ds4f.md).

Two independent benefits of depth N: (1) **round-trip removal** — tmux
starts the next command immediately after the previous reply, no
client round-trip (a throughput argument); (2) **cancellation
responsiveness** — a cancelled request's replacement writes while the
old drains (a latency argument). The syntheses folded both under
"latency." Adopt both as named concepts in the promotion trigger.
`[credit:ds4f]`

#### 3.2.11 k2-7's two missing falsification criteria — `[adopt]`

**Source:** [`design.k2-7.md:586-594`](/.design/control2/design.k2-7.md).

- **F27 (catalog expressiveness):** existing `commands/` and
  `variables/` round-trip through the catalog's operation/event
  entries.
- **F28 (output-flood deadlock):** `%output` flood while a long command
  is in flight — reader and driver stay responsive, bounded reader
  inbox backpressures correctly. (Distinct from the stdin/stdout
  deadlock of §1.4; this is the read-side hazard.)

`[credit:k2-7]`

---

## 4. Type sketches (throughput-first)

Illustrative, not normative. Defaults shown are starting points;
everything is configurable via `SessionLimits`.

### 4.1 `SessionLimits` and `RuntimeCore`

```rust
pub struct SessionLimits {
    pub max_accepted: NonZeroUsize,           // default: 32
    pub max_wire: NonZeroUsize,               // default: 8
    pub max_line_bytes: usize,                // default: 64 * 1024
    pub max_reply_body_bytes: usize,          // default: 1 MiB
    pub reader_inbox: ByteQueueLimit,         // bounded; default ~1 MiB
    pub mailbox: MailboxLimits,               // per-handle item + byte budgets
}

pub struct RuntimeCore {
    frame: FramingCore,
    pending: VecDeque<PendingRequest>,        // FIFO; len <= max_accepted
    accepted_budget: PermitAccount,           // pool limit: max_accepted
    wire_budget: PermitAccount,               // pool limit: max_wire
    outbound: VecDeque<Outbound>,             // drained by writer thread
    output_demand: OutputDemand,              // five-state SM (§3.2.1)
    state: RuntimeState,                      // Spawned → … → Live → Dead
    limits: SessionLimits,
}

struct PendingRequest {
    mailbox: MailboxId,
    accepted: bool,                           // holds an AcceptedPermit
    cancelled: AtomicBool,                    // §3.2.9 belt-and-suspenders
    cancel_state: CancelState,               // None / Requested / Acknowledged
    kind: RequestKind,                        // Application | Management
    body_kind: BodyKind,                      // Rows | Raw | Empty
    body_bytes: usize,                        // §3.2.2 — charged pre-decode
}
```

### 4.2 `CoreEvent` — runtime emits, driver/consumer observe

```rust
pub enum CoreEvent {
    Write(Vec<u8>),                           // outbound; drained by writer thread
    Row { mailbox: MailboxId, line: String },
    Terminal { mailbox: MailboxId, outcome: TerminalOutcome },
    Notification(NotificationLine),
    Diagnostic { line: String },              // §3.2.4 — unrecognized outside-block
    SessionClosed(CloseCause),
}

pub enum TerminalOutcome {
    Delivered { kind: TerminalKind, tail: Option<Vec<u8>> },
    Discarded { reason: DiscardReason },      // §3.2.6
}

pub enum DiscardReason {
    Cancelled, ResponseTooLarge, ConsumerTooSlow, MalformedTrailer,
}
```

### 4.3 `MailboxCore<T>` and `NotifyHandle`

```rust
pub struct MailboxCore<T> {
    queue: VecDeque<MailboxItem<T>>,          // bounded by MailboxLimits
    terminal: Option<TerminalRecord>,
    cancel: CancelState,                      // None / Requested / Acknowledged
    notify: Option<NotifyHandle>,             // §3.1 — Condvar or bare Waker
    limits: MailboxLimits,
}

pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(std::task::Waker),                  // bare; replaceability via mailbox lock (§3.1)
}

impl<T> MailboxCore<T> {
    pub fn push(&mut self, item: MailboxItem<T>) -> Result<(), MailboxFull>;
    pub fn terminate(&mut self, terminal: TerminalRecord);
    pub fn try_recv(&mut self) -> Receive<T>;
    pub fn recv(&mut self) -> Receive<T>;           // sync; parks on Condvar
    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Receive<T>; // async; installs Waker
    pub fn request_cancel(&mut self);
    pub fn terminal_outcome(&self) -> Option<&TerminalRecord>;
    pub fn install_notify(&mut self, notify: NotifyHandle);
}
```

### 4.4 The consumer surface — sync shim + async primary

```rust
// Sync compatibility shim (max_accepted = 1 natural fit, but works at any depth)
impl Session {
    pub fn execute<C: Command>(&self, cmd: C) -> Result<C::Reply, Error> {
        let handle = self.submit(cmd)?;
        handle.collect()                      // blocks to terminal
    }
}

// Async primary surface (max_accepted > 1 natural fit)
impl MailboxHandle<T> {
    pub fn recv(&self) -> Receive<T>;              // sync blocking
    pub fn try_recv(&self) -> Receive<T>;           // non-blocking
    pub fn poll_recv(&self, cx: &mut Context<'_>) -> Receive<T>; // async
    pub fn cancel(&self);
    pub fn terminal_outcome(&self) -> Option<&TerminalRecord>;
}

// MailboxStream<T> implements Stream (futures crate)
// Consumer multiplexes N streams via FuturesUnordered or select!
```

The sync `execute()` shim and the async `MailboxStream<T>` are both
thin wrappers over `MailboxCore<T>::recv` / `poll_recv`. They land
together in slice 1 (§5).

### 4.5 Driver trait (§3.2.6 writer feedback)

```rust
pub trait Driver {
    fn writer_result(&mut self, result: WriterResult);
    fn transport_closed(&mut self, error: TransportError);
}

pub enum WriterResult { Ok, Err(WriterError) }
```

---

## 5. Build order

Reframed. The sync and async consumer surfaces land **together** in S1,
because they are both thin wrappers over the same `MailboxCore` and the
replay suite gates the core, not the wrappers. Async is not deferred.

| slice | proves | ships | gate |
|---|---|---|---|
| **S1 — the pipelined core** | framing + FIFO demux at real depth; dual-permit accounting; decoupled writer under `max_wire = 8`; cancel-as-discard; bounded admission; pre-decode body-byte charging; `SessionLimits` type discipline; `DiscardReason`/`WriterResult`/`transport_closed`; belt-and-suspenders `AtomicBool`; both sync `execute()` shim and async `MailboxStream<T>` | `FramingCore`, `RuntimeCore` (FIFO, dual permits, depth 8/32 defaults), `MailboxCore<T>` with both Notify arms, reader + driver + **decoupled writer**, `Session::execute` shim, `MailboxHandle<T>` + `MailboxStream<T>` | F1-F18, F24, F26, F29 |
| **S2 — attach barrier + capability probe** | `Spawned → … → Live`; catalog refuses declared-Unsupported; management requests through the ordinary ledger | `CapabilitySnapshot`, attach/probe command sequence, `Live` gate | F19, F27 |
| **S3 — output demand + zero-copy `%output`** | five-state `OutputDemand` SM with `Cancelling`; `%output`/`%extended-output`/`%pause`/`%continue` routing; `OutputGap` terminal; coalescing; zero-copy `OutputRef`; local-view honesty | `OutputDemand`, `OutputRef` reuse buffer | F20, F23, F28 |
| **S4 — projections + catalog facets** | `ObjectState<T>`; refresh-fence tainting to `Stale`; only-Complete-publishes-`Known`; `OrderingEvidence` | `ProjectionStore`, `ProjectionFacet`, the faceted `SchemaCatalog` | F21, F22 |
| **S5 — schema generation + catalog decomposition** `[defer]` | one declaration → typed struct + format + decoder + projection + availability; k2-7's 3-catalog split | the generator; the mechanical facet→catalog refactor | F27 (round-trip) |

**S1 is the gate.** F2/F3 exercise depth-2 routing in the harness; a
new depth-8 stress trace (F30, §6) exercises the shipped default — the
reader, driver, and writer threads must stay responsive under a
full-depth burst with a slow-draining tmux stdin.

**The decoupled writer is part of S1, not deferred.** It is the
structural fix for the stdin/stdout deadlock that `max_wire = 8` makes
reachable. Shipping S1 without it is shipping a known-deadlocking
runtime.

**The async consumer surface is part of S1, not deferred.** The
`NotifyHandle::Waker` arm is a thin variant alongside `Condvar`; both
implement the same `notify()` method. The `MailboxStream<T>` adapter
is a thin `Stream` impl over `poll_recv`. These are not "a second
concurrency protocol" (gpt56t's framing of the deferral) — they are the
other half of the consumer surface, and the consumer surface is what
makes `max_accepted > 1` usable. The lost-wakeup invariant (§3.1
contract) is the one subtle part; it is tested by F17/F29 and applies
to both arms identically.

---

## 6. Falsification: the replay suite

F1-F22 from ds4f-syn, carried forward. F23-F29 from design2 round 1
(the recovered picks). F30 new: the depth-8 stress trace that matches
the shipped default.

| # | trace | asserts | slice gate |
|---|---|---|---|
| F1 | startup baseline | attach block's number seeds `last_number`; `Live` gates app ops | S1 |
| F2 | two pipelined commands (depth 2) | two writes before either terminator; rows route by FIFO; command numbers asserted | S1 |
| F3 | long reply then short reply | B written while A's block open; A completes before B begins | S1 |
| F4 | demux-by-order with number pairing | rows route by FIFO; each `%end` number equals its `%begin` | S1 |
| F5 | cancelled first reply | A discard after write; B delivered; A's rows never reach B; A's `WirePermit` freed only at terminator | S1 |
| F6 | pending cancellation | cancelled before allocation never written; `AcceptedPermit` released | S1 |
| F7 | `%error` | terminates only entry N; frees N's credits | S1 |
| F8 | reply-body limit (pre-decode) | exceeding `max_reply_body_bytes` → `DiscardReason::ResponseTooLarge`; decoded buffer not allocated | S1 |
| F9 | `%begin` with empty `pending` | `ProtocolError` | S1 |
| F10 | mismatched terminator number | `ProtocolError` | S1 |
| F11 | nested `%begin` / `%end` outside block / malformed header | `ProtocolError` | S1 |
| F12 | notification boundary | outside-block → handler; `%`-prefixed line inside block → body | S1 |
| F13 | bounded admission | `max_accepted` saturated → `SubmitError::Busy`; no hidden unbounded pending | S1 |
| F14 | `%exit` / EOF / writer failure mid-block | `transport_closed` distinct from `SessionClosed`; every pending terminalized once | S1 |
| F15 | oversized line | capped scan fails before over-allocation | S1 |
| F16 | number-skip tolerance | blocks whose numbers jump > 1 route correctly by order; skip recorded as diagnostic | S1 |
| F17 | lost-wakeup (with rapid re-poll) | consumer `recv` between empty-check and Waker-install wakes anyway; latest Waker registration wins; adversarial scheduling | S1 |
| F18 | terminal retention after drop | handle dropped before terminal; `terminal_outcome` still resolves | S1 |
| F19 | attach barrier | no app op before probe reply; capability snapshot precedes `Live` | S2 |
| F20 | output-demand local view | single client: toggle transitions deterministic; `%output` arrives iff local view Enabled | S3 |
| F21 | only-Complete-publishes-Known | 35-field pane snapshot → `Known`; 3-field dynamic row does not overwrite | S4 |
| F22 | refresh-fence tainting | event during in-flight snapshot → `Stale { last_known }` | S4 |
| F23 | `Cancelling` state | `disable()` between enable-toggle's `%begin` and `%end` → `Cancelling` → `Disabled` on disable-toggle ack; no `%output` in window | S3 |
| F24 | pre-decode body-byte charging | raw size under `max`, decoded size over `max` (octal expansion) → `ResponseTooLarge`; decoded buffer not allocated | S1 |
| F25 | `ProtocolDiagnostic` | unrecognized outside-block line → `CoreEvent::Diagnostic` → `tracing`; never silently dropped | S1 |
| F26 | belt-and-suspenders cancel | API inbox saturated; consumer `Drop` → runtime observes `Requested` within one body-line inspection via `AtomicBool` | S1 |
| F27 | catalog expressiveness | existing `commands/` and `variables/` round-trip through catalog entries | S2 |
| F28 | output-flood deadlock | `%output` flood during long command; reader + driver responsive; bounded reader inbox backpressures | S3 |
| F29 | cross-boundary notify | async `Stream` over sync-driven (condvar-armed) `MailboxCore`; `Waker` fires under §3.1 contract; no stale-waker wakeup | S1 |
| **F30** | **depth-8 stress** | 32 commands submitted (depth 32); 8 on wire (depth 8); slow-draining tmux stdin (simulated); reader, driver, writer stay responsive; no deadlock; `outbound` queue drains; all 32 replies delivered correctly | **S1** |

**F30 is the new load-bearing trace for the throughput posture.** It
proves the decoupled writer + real depth actually work together under
the adversarial condition (slow stdin draining) that makes depth > 1
hazardous. If F30 deadlocks, the decoupled writer is wrong.

---

## 7. Deferred, with named triggers

- **`push_counted(item, byte_size)` API (§3.2.3).** *Trigger:* measured
  `size_of::<T>()` proxy error >2×.
- **`Weak<Mutex<RuntimeCore>>` back-reference (§3.2.8).** *Trigger:*
  measured cancel latency under long-running-no-body commands.
- **`Either` notify arm (§3.3 below).** *Trigger:* F29 fails (async
  wrapper over sync driver cannot be served by bare `Waker`).
- **Prediction-based `%begin`-time verification.** *Trigger:* multi-
  client counter probe (`.test-agent/tmux-pipelining/` Q-1) shows
  per-connection counter.
- **`Collection` subscription scope.** *Trigger:* cross-pane-in-window
  consumer need where `Global` + filter is measurably too lossy/late.
- **Reattach.** *Trigger:* probe shows tmux preserves state across
  control-client crash.
- **Schema generation + catalog decomposition (S5).** *Trigger:*
  catalog facet surface settled; hand-written builder maintenance
  dominates.
- **Write-side / bidirectional replay.** *Trigger:* a write-path bug
  read-side replay cannot reproduce. (The `Write`-as-event shape keeps
  the mechanism free.)
- **Multi-client output-demand probe** (orientation §7.4). Not a build
  decision — a precondition. Until probed, the SM is honest about its
  local view.
- **Tuning `max_wire` / `max_accepted` upward from 8/32.** *Trigger:*
  a measured consumer whose burst size or round-trip latency dominates
  at the shipped defaults. The knobs exist; the proof suite exercises
  depth 8. Promotion is a config change, not a redesign.

### 7.1 What is explicitly NOT deferred (the posture change)

- **The async consumer surface** is NOT deferred. It lands in S1
  alongside sync. It is the primary surface for `max_accepted > 1`.
- **The decoupled writer** is NOT deferred. It is required for
  `max_wire > 1` and lands in S1.
- **Real depth** (`max_wire = 8, max_accepted = 32`) is NOT deferred.
  It is the shipped default. The replay suite exercises it (F30).

---

## 8. What changed from design2 round 1

For reviewers who read the first version:

1. **Posture corrected.** The first version inherited the syntheses'
   depth-1 default and proposed `max_wire = 2, max_accepted = 1` as a
   "less conservative" intermediate. This version rejects that framing
   entirely: depth 1 is the wrong default for a throughput-oriented
   interface-control runtime. Shipped defaults are `max_wire = 8,
   max_accepted = 32`.
2. **Async pulled forward.** The first version kept the syntheses'
   S3-async-as-additive-arm phasing. This version collapses S1 and S3
   into one slice: both sync and async consumer surfaces land together
   once the replay suite gates the core, because they are thin wrappers
   over the same `MailboxCore`.
3. **Decoupled writer made non-optional.** The first version inherited
   the decoupled writer as settled substrate but didn't connect it to
   the depth question explicitly. This version states the package deal:
   `max_wire > 1` requires the decoupled writer; both ship in S1.
4. **Throughput model made explicit (§1).** The first version had no
   dedicated throughput discussion. This version names the four
   buffers, what fills/drains each, and why the decoupled writer is the
   structural fix for the stdin/stdout deadlock.
5. **F30 added.** The depth-8 stress trace is the new load-bearing
   falsifier for the throughput posture.
6. **The 11 recovered picks are unchanged** (§3.2). The Waker
   reconciliation is unchanged (§3.1). These were right in round 1;
   the posture around them was wrong.

---

## 9. References

Syntheses under review (this wave):

- [`design-syn0.glm52.md`](/.design/control2/design-syn0.glm52.md)
- [`design-syn0.ds4f.md`](/.design/control2/design-syn0.ds4f.md)

The five original acts:

- [`design.glm52.md`](/.design/control2/design.glm52.md)
- [`design.gpt56t.md`](/.design/control2/design.gpt56t.md)
- [`design.ds4f.md`](/.design/control2/design.ds4f.md)
- [`design.k2-7.md`](/.design/control2/design.k2-7.md)
- [`design.m3.md`](/.design/control2/design.m3.md)

Orientation:

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) — §7
  the open seams.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — §3
  pipelining permitted; §6 serial-per-client guarantee.

Grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current singleton-sink parser.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current sync transport.
- [`.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) —
  the probe scripts; Q-1 is the multi-client counter question.
