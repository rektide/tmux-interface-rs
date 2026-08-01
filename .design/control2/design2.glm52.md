---
type: Design act (round 2 — picks within the seams the syn0 syntheses surface)
title: "control2 design2 — recovering what syn0 dropped, resolving the Waker contradiction"
description: A second design act for the control2 wave. The two syn0 syntheses converged on nearly the entire substrate (FIFO demux with number-as-verification, dual permits, sans-IO cores, three-state cancel, attach-as-barrier, one catalog with facets, decoupled writer) but left one direct technical contradiction (Waker storage: bare Waker vs Arc<Mutex<Option<Waker>>>) and silently dropped eleven distinctive ideas from the original five acts. This act inherits the converged substrate as settled, resolves the Waker contradiction by locating replaceability in the mailbox lock, and re-adjudicates each of the eleven dropped ideas with an explicit [adopt]/[reject]/[defer] plus a justification, a cost, and where applicable a falsifiable claim. Produces sharpened type sketches for the recovered picks, a build order using ds4f-syn's S1-S6 phasing, and a replay suite that adds k2-7's two missing falsification criteria. Written independently against the two syntheses and the five original acts — not polling for a syn1.
resource: /.design/control2/design2.glm52.md
tags: [design, design2, control-mode, sans-io, waker-reconciliation, recovered-ideas, build-order, falsification]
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

# control2 design2 — recovering what syn0 dropped, resolving the Waker contradiction

## 0. Situation

The control2 wave produced five design acts and two syn0 syntheses. The
syntheses agree on nearly the entire substrate — FIFO demux with the
command number as a verification token (ds4f's epistemic argument),
gpt56t's dual permits, glm52's zero-copy `OutputRef` and decoupled
writer, m3's three-state `CancelState`, attach-as-barrier, the
`execute = submit + collect` migration reduction, the rejection of the
`Either` notify arm. This is settled; §1 records it once and design2
does not relitigate it.

What the syntheses left for design2 to do:

1. **One direct technical contradiction.** glm52-syn picks a bare
   `Waker`; ds4f-syn picks `Waker(Arc<Mutex<Option<Waker>>>)`. The
   arguments are stated but unreconciled — overhead vs replaceability.
   This is the only place the two syntheses literally disagree.
2. **Eleven distinctive ideas from the original acts that both
   syntheses leave unaddressed.** Not rejected — just silently dropped.
   Each is a real proposal from a real act; dropping them silently is
   the failure mode the wave's `[adopt]/[reject]/[defer]` discipline
   exists to prevent.
3. **A few open questions the syntheses explicitly named but did not
   close** (`max_wire` default; the cross-boundary notify test; the
   multi-client counter probe).

This act picks within these three categories. It does not redesign the
substrate — that work is done. The discipline: every recovered idea
gets an explicit `[adopt]` / `[reject]` / `[defer]` with a
justification, a cost, and where applicable a falsifiable claim and a
promotion trigger. Nothing disappears silently again.

**Legend** (extends the wave's):

- `[adopt]` — this act carries the idea forward into the design.
- `[reject]` — this act declines the idea, with the reason.
- `[defer]` — this act declines for v1, with the named trigger that
  promotes it.
- `[credit:act]` — names the act (or synthesis) the pick came from.
- `[syn]` — a reconciliation that subsumes two or more acts' picks.

---

## 1. What design2 inherits as settled

Recorded once so the act does not carry it as a live question. The two
syntheses agree on all of this; design2 accepts it as the baseline.

- **Demux:** FIFO `VecDeque<PendingRequest>` head as the routing key;
  the command number is recorded at `%begin`, verified at `%end`/
  `%error` (intra-block pairing), used for tracing, and asserted in
  replay. Never the routing key. `[credit:ds4f]`
- **Permits:** dual — `AcceptedPermit` (admission) + `WirePermit`
  (window). `[credit:gpt56t]`
- **Cores:** two sans-IO cores (FramingCore, MailboxCore) separated by
  a Notify seam. `[credit:glm52, m3, k2-7]`
- **Cancel:** three-state `CancelState::{None, Requested,
  Acknowledged}`; body routed by framing switch and discarded if the
  owner is `Requested`/`Acknowledged`; terminal record retained so a
  late `terminal_outcome()` resolves after handle drop; `WirePermit`
  released at block terminator, `AcceptedPermit` at terminal delivery
  or local retirement. `[credit:m3, ds4f, gpt56t]`
- **Framing:** strict two-state (`OutsideBlock` / `InBlock`);
  structural header parsing; `ProtocolError` on violation.
- **Attach:** ordinary command sequence with a probe barrier; the
  detailed chain `Spawned → AwaitingStartupBegin → DrainingStartup →
  ProbingCapabilities → Live`. `[credit:gpt56t]`
- **Notify:** `enum NotifyHandle { Condvar, Waker }` stored as
  `Option<NotifyHandle>`; `Either` rejected. (The Waker arm's storage
  shape is §2.1 below.)
- **Catalog:** one `SchemaCatalog` with named facets now; k2-7's
  three-catalog decomposition is a mechanical refactor at slice E.
  `[syn:glm52 + k2-7]`
- **Driver:** decoupled writer — reader is the single mutator of
  `RuntimeCore`, writer drains a separate `outbound` queue; required
  for `max_wire > 1` safety. `[credit:glm52, ds4f-syn §2.4]`
- **Migration:** `execute() = submit + collect` verbatim; first slice
  changes no public signature; no public `MailboxHandle`/`Stream`
  until replay passes. `[credit:k2-7, gpt56t]`
- **Build order:** ds4f-syn's S1–S6 phasing — S1 gates everything; the
  async arm is its own S3 slice. design2 adopts this labeling
  (§5) over glm52-syn's F/A/B/C/D/E because the explicit async-split
  makes gpt56t's "don't build the second concurrency protocol before
  the ledger is replay-proven" land as a real phase boundary.

---

## 2. The picks within the new seams

### 2.1 [T0] The Waker storage contradiction — the one direct disagreement

glm52-syn §3.5 (line 417-420) picks the bare `Waker`; ds4f-syn §2.5
(line 264-267) picks `Waker(Arc<Mutex<Option<Waker>>>)`. The two
arguments are at cross-purposes:

- **glm52-syn's overhead argument:** "A stored `Waker` is already
  clone-cheap and thread-safe; wrapping it in `Arc<Mutex<Option<…>>>`
  adds a lock the `Waker` doesn't need."
- **ds4f-syn's correctness argument:** "`poll_next` registers
  `cx.waker()` on every poll; a stored `Waker` value alone cannot be
  updated. k2-7's `Arc<Mutex<Option<Waker>>>` is correct; glm52's raw
  `Waker` sketch is incomplete."

**Both are right about a real concern; the reconciliation is
mechanical. `[pick]` `[syn]`** The `NotifyHandle` lives inside
`MailboxCore`, which is already behind `Arc<Mutex<MailboxCore<T>>>`
shared between the runtime (pusher) and the consumer (recver). To
replace the `Waker`, the consumer locks the mailbox and swaps the
variant — the mailbox lock IS the replaceability mechanism. The bare
`Waker` is therefore correct *in context*, and the redundant inner
`Mutex` k2-7 adds is precisely the overhead glm52-syn names.

What ds4f-syn correctly identifies is that glm52's *original sketch*
(`design.glm52.md` §3.7) did not spell out where replaceability comes
from — a real gap in the act, but not a gap in the shape. The fix is
one sentence of contract, not one wrapper of `Mutex`.

**Resolution: bare `Waker`, with the replaceability contract stated
explicitly.**

```rust
pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(std::task::Waker),            // bare; replaceability comes from the mailbox lock
}

// Contract (load-bearing):
// Every consumer-side re-poll that finds empty+nonterminal MUST:
//   1. lock the mailbox
//   2. install cx.waker().clone() into notify (replacing whatever was there)
//   3. re-check the queue/terminal condition under the same lock
//   4. only then park / return Pending
// The "install then recheck under the lock" closes both the lost-wakeup
// race AND the replace-on-poll requirement. The Waker is not mutated
// except under the mailbox lock; no inner Mutex is needed.
```

**Cost:** zero — this is the bare-Waker shape glm52-syn picks, plus an
explicit statement of the discipline. **Falsifier:** the lost-wakeup
stress harness (F17 / R9) extended with an adversarial pattern that
re-polls rapidly with distinct `Waker` values, asserting the latest
registration wins. If a stale `Waker` ever fires, the contract is
broken.

**What this reconciles:** glm52-syn's overhead concern (no redundant
lock) AND ds4f-syn's correctness concern (replaceability is real and
must be named). Both syntheses are credited; neither's literal shape
survives unchanged — glm52-syn's shape does, with ds4f-syn's contract
spelled out.

---

### 2.2 The eleven recovered ideas — re-adjudicated

Each appears in one or both syntheses' "notable" or "rough edge" lists;
neither synthesis carried it through to a pick. design2 picks.

#### 2.2.1 m3's `Cancelling` output-demand state — `[adopt]`

**Source:** [`design.m3.md:574-591`](/.design/control2/design.m3.md).

m3 draws a five-state `OutputDemand` machine: `Off / PendingEnable / On
/ PendingDisable / Cancelling`. The `Cancelling` state is reachable
from `PendingEnable` when `disable()` is called while we are waiting
for the enable toggle's `%end`. Both syntheses silently narrow to four
states (`Disabled / Enabling / Enabled / Disabling`) without flagging
the loss — the case "consumer toggles output off before the on-toggle
has acked" becomes unrepresentable.

**Cost:** one state-machine transition and one extra replay trace.
**Falsifiable claim:** under trace F23 (§6), a `disable()` issued
between the enable toggle's `%begin` and `%end` produces a `Cancelling`
state that resolves to `Off` on the disable-toggle's ack, with no
spurious `%output` body delivered in between. `[credit:m3]`

#### 2.2.2 gpt56t's pre-decode body-byte charging — `[adopt]`

**Source:**
[`design.gpt56t.md:97-108`](/.design/control2/design.gpt56t.md),
[`design.gpt56t.md:149-150`](/.design/control2/design.gpt56t.md).

gpt56t's `ReplyEntry` carries `body_bytes: usize`, charged **before**
the body line is handed to the `BodySink`. The discipline: enforce
`max_reply_body_bytes` against the raw wire bytes, not the decoded
payload size. Both syntheses carry the limit (R14 / F8 →
`ResponseTooLarge` → Discard) but drop the ordering invariant. The
missing case: a body line that decodes to >`max` but whose raw wire
bytes are <`max` (octal escape expansion, multibyte UTF-8). Under
post-decode charging this OOMs the process before the limit fires;
under pre-decode charging it discards cleanly.

**Cost:** one `usize` field per `PendingRequest`; one addition per
body line (before the framing switch). **Falsifiable claim:** under
trace F24 (§6), a body of raw size just under `max_reply_body_bytes`
that decodes to >`max` is discarded with `ResponseTooLarge` and does
not allocate the decoded buffer. `[credit:gpt56t]`

#### 2.2.3 m3's `push_counted(item, byte_size)` fix — `[defer]`

**Source:**
[`design.m3.md:802-808`](/.design/control2/design.m3.md).

m3 names the rough edge — `MailboxItem::Row(T)` has no natural byte
size, so the byte budget uses `size_of::<T>() + alignment_padding` as
a proxy — and prescribes `MailboxCore::push_counted(item, byte_size:
usize)` for predictability. Both syntheses diagnose the rough edge and
drop the prescription.

`[defer]`, with trigger. The diagnosis is real; the prescription
changes the public `MailboxCore::push` signature in a way that gates on
having real consumers (the runtime is the only pusher in v1, and it
knows the wire byte size of each row). v1 uses the `size_of::<T>()`
proxy and accepts the rough edge. **Promotion trigger:** a measured
case where the proxy is wrong by >2× (e.g. a `Row(T)` whose `T` holds
a `Vec` of substantial length), causing either spurious
`ConsumerTooSlow` or unbounded effective queue growth. The promoted
shape is m3's `push_counted`; the runtime passes the wire byte length
it already has. `[credit:m3]`

#### 2.2.4 gpt56t's `ProtocolDiagnostic` channel — `[adopt]`

**Source:**
[`design.gpt56t.md:253`](/.design/control2/design.gpt56t.md),
[`design.gpt56t.md:300-303`](/.design/control2/design.gpt56t.md).

gpt56t's `RuntimeAction::Diagnostic { event: ProtocolDiagnostic }`
routes unknown/unrouted notifications — outside any block, not
recognized by the notification decoder — to a typed diagnostic stream
rather than dropping them silently or reinterpreting them as reply
rows. The diagnostic channel is observable: a `tracing` target the
operator can wire up.

The syntheses leave this case implicit. ds4f-syn's `CoreEvent::
Notification` is opaque and the framing core routes only by "outside
any block," deferring scope-routing to the subscription table; that
addresses *recognized* notifications but is silent on *unrecognized*
ones. glm52-syn does not mention it.

**Cost:** one `CoreEvent` variant (`Diagnostic { line: String }` or a
typed `ProtocolDiagnostic`) and one `tracing` emission at the
framing-decoder miss site. **Falsifiable claim:** under trace F25 (§6),
a line outside any block that does not match any known notification
header surfaces as `CoreEvent::Diagnostic` and is forwarded to
`tracing`, never silently dropped. `[credit:gpt56t]`

#### 2.2.5 gpt56t's `SessionLimits` struct with `NonZeroUsize` / `ByteQueueLimit` — `[adopt]`

**Source:**
[`design.gpt56t.md:139-147`](/.design/control2/design.gpt56t.md).

```rust
struct SessionLimits {
    max_pending_requests: usize,             // = max_accepted
    max_wire_blocks: NonZeroUsize,           // may not be zero — type-level invariant
    max_line_bytes: usize,
    max_reply_body_bytes: usize,
    reader_inbox: ByteQueueLimit,            // a named bounded-queue type
}
```

The `NonZeroUsize` on `max_wire_blocks` encodes "may not be zero" at
the type level — the runtime that consumes it cannot construct a
zero-wire-window state through a `SessionLimits` value. `ByteQueueLimit`
is a named bounded-queue type whose constructors reject overflow at
the type boundary. Both syntheses scatter limits as plain `usize`
fields (`max_accepted`, `max_wire`, `max_line_bytes`,
`max_reply_body_bytes`) and lose the type-level refusal.

**Cost:** one wrapper struct and one newtype; the runtime's
constructors take `SessionLimits` rather than loose `usize`s.
**Falsifiable claim:** a compile-time check that
`SessionLimits::builder().max_wire_blocks(0).build()` does not
typecheck. `[credit:gpt56t]`

#### 2.2.6 gpt56t's `DiscardReason` / `WriterResult` / `transport_closed()` — `[adopt]`

**Source:**
[`design.gpt56t.md:105-108`](/.design/control2/design.gpt56t.md),
[`design.gpt56t.md:242-243`](/.design/control2/design.gpt56t.md).

gpt56t's driver↔core feedback surface is richer than the syntheses'
flattened `CoreEvent::SessionClosed`:

- `ReplyDelivery::{Live, Discard { reason: DiscardReason }}` — the
  discard carries a reason (`Cancelled`, `ResponseTooLarge`,
  `ConsumerTooSlow`, `MalformedTrailer`).
- `WriterResult` — the writer reports back whether a write succeeded
  or failed-with-error, so the core can distinguish "writer stalled"
  from "writer dead."
- `transport_closed(error: TransportError)` — distinct from
  `SessionClosed(CloseCause)`; the transport-level failure is its own
  method on the driver trait, not collapsed into the close-cause enum.

**Cost:** a few enum variants and one driver-trait method. The payoff
is observability: a discard reason is the difference between "the
consumer's rows stopped" and "the consumer's rows stopped *because the
consumer was too slow*." **Falsifiable claim:** under trace F8
(reply-body limit), the discard's `DiscardReason` is exactly
`ResponseTooLarge`, asserted in the replay driver. Under trace F14
(writer failure mid-block), the writer reports `WriterResult::Err` and
the core receives `transport_closed`, asserted distinct from a
`%exit`-induced `SessionClosed`. `[credit:gpt56t]`

#### 2.2.7 k2-7's `ToggleOutput(OutputDemandCommand)` as `CoreOutput` variant — `[reject]`

**Source:**
[`design.k2-7.md:166`](/.design/control2/design.k2-7.md).

k2-7's `CoreOutput::ToggleOutput(OutputDemandCommand)` models the
output-demand toggle as a first-class runtime *output* the driver must
service, distinct from ordinary command emission. The argument for:
the toggle's wire visibility becomes replay-observable as a distinct
event class.

**`[reject]`, with reason.** The toggle IS a `refresh-client -f
no-output` tmux command — its `%begin..%end` confirms the transition
(m3 §6.3, [`design.m3.md:593-596`](/.design/control2/design.m3.md)).
Under the core-emits-`Write`-as-event pattern both syntheses adopt,
the toggle emits a `Write` event like any other command, and the
transition is observable by the `OutputDemand` state machine reacting
to the toggle's `%end`. A distinct `ToggleOutput` variant duplicates
what the `Write` event already carries, and forces the driver to
special-case a path that is otherwise uniform. The seam stays clean.

The wire-visibility concern is real and is already met by the
`Write`-as-event shape. `[credit:k2-7]` for naming the concern; the
cheaper mechanism wins.

#### 2.2.8 k2-7's `Weak<Mutex<RuntimeCore>>` in `MailboxHandle` — `[defer]`

**Source:**
[`design.k2-7.md:370`](/.design/control2/design.k2-7.md).

k2-7's `MailboxHandle<T>` holds `runtime: Weak<Mutex<RuntimeCore>>` so
the consumer's `Drop` can signal the runtime directly (cancel
*immediately*), not just set a flag the runtime reads next time it
touches the mailbox.

**`[defer]`, with reason.** The cancel path in v1 does not need this.
`CancelState` lives on `MailboxCore`, which the runtime already locks
on every body-line routing decision (the framing switch consults the
owner's `cancel` flag — ds4f's "belt-and-suspenders" point, §2.2.9
below). So the runtime observes `Requested` within one body-line
arrival of the consumer's `Drop`, without a back-reference. The
back-reference's value is "cancel takes effect *before* the next body
line arrives" — a latency win, not a correctness win.

Adopting it would force `RuntimeCore` to live behind `Arc<Mutex<…>>`,
which conflicts with the lock discipline the substrate inherits
(reader is the single mutator; runtime owned by the driver thread, not
shared). The cost is therefore not "one `Weak` handle" but a
concurrency-model refactor.

**Promotion trigger:** a measured case where one-body-line-of-latency
cancel is too slow (e.g. a long-running tmux command with no body
output — the runtime does not lock the mailbox until the terminator,
so cancel takes the full command duration). At that point the right
shape is a dedicated cancel-channel into the driver's select loop, not
a `Weak<Mutex<RuntimeCore>>` — but that's a design2 problem, not a v1
one. `[credit:k2-7]`

#### 2.2.9 ds4f's AtomicBool "belt-and-suspenders" rationale — `[adopt]`

**Source:**
[`design.ds4f.md:322-324`](/.design/control2/design.ds4f.md).

ds4f's `cancel_requested: AtomicBool` is explicitly a **liveness**
defense: the driver consults the shared flag when it next inspects the
request, even if the `cancel` message through the API inbox cannot get
through (because the inbox is saturated). The syntheses carry the
mechanism (`cancel_requested: AtomicBool` appears once in glm52-syn
§4.5) but drop the rationale, which is the whole point.

`[adopt]` the rationale as a named invariant: the `AtomicBool` is not
redundant with the API-inbox cancel message — it is the path that
survives API-inbox saturation. **Cost:** one doc comment and one
explicit invariant in the test plan. **Falsifiable claim:** under
trace F26 (§6), the API inbox is saturated to its bound; a consumer
`Drop` nevertheless causes the runtime to observe `Requested` on the
next body-line inspection, within one body-line of arrival. `[credit:ds4f]`

#### 2.2.10 ds4f's "round-trip removal" as a distinct depth-N benefit — `[adopt]`

**Source:**
[`design.ds4f.md:289-292`](/.design/control2/design.ds4f.md).

ds4f names two distinct benefits of depth N:

1. **Round-trip removal** — tmux starts the next command the moment
   the previous reply finishes, avoiding a client round-trip. A
   *throughput* argument.
2. **Cancellation responsiveness** — a cancelled request's replacement
   is written while the old block drains. A *latency* argument.

The syntheses fold both under "latency" in the depth->1 deferral
trigger and lose the structural distinction. ds4f-syn §2.3 partially
recovers #2 (the `max_wire = 2, max_accepted = 1` intermediate) but
credits only #2; #1 is dropped.

`[adopt]` as a named concept in the deferral trigger (§5): "promote
`max_wire` when either (a) a measured consumer's round-trip latency
dominates — the throughput argument, or (b) a measured cancel-and-
resubmit pattern is observably slow — the responsiveness argument."
These are independent triggers; either suffices. **Cost:** one
sentence of deferral-trigger text. `[credit:ds4f]`

#### 2.2.11 k2-7's two missing falsification criteria — `[adopt]`

**Source:**
[`design.k2-7.md:586-594`](/.design/control2/design.k2-7.md).

k2-7 §11 names six falsification criteria; the syntheses carry four
but drop two:

- **#4: "The decomposed catalog cannot express the current command
  set."** Existing `commands/` and `variables/` modules must map
  cleanly into the catalog's operation/event entries; if a current
  command cannot be expressed, the catalog shape is wrong. This is
  the catalog-design sanity check the wave lacks.
- **#6: "The default sync driver with two threads deadlocks under
  output load."** A flood of `%output` while a long command is in
  flight must keep reader and pump responsive. **This is a different
  deadlock from ds4f-syn §2.4's T4** — T4 is stdin-blocking-the-pump
  (a write-side hazard); k2-7 #6 is output-flood-blocking-the-reader
  (a read-side hazard). Both must be guarded.

`[adopt]` both as named traces F27 and F28 (§6). **Cost:** two more
replay traces. The catalog-expressiveness check (F27) doubles as a
slice-E gate (the generator must round-trip the existing command
set); the output-flood deadlock check (F28) doubles as a stress test
for the bounded reader inbox. `[credit:k2-7]`

---

### 2.3 The few open questions the syntheses named but did not close

#### 2.3.1 `max_wire` default — 1 vs 2

Both syntheses leave this as the one empirical knob. ds4f-syn §2.3
proposes `max_wire = 2, max_accepted = 1` as the first promotion step
(cancellation responsiveness at bounded cost); glm52-syn leaves the
default at 1/1.

`[pick]` **v1 ships at `max_wire = 1, max_accepted = 1`** (behavioral
equivalence to today; no backpressure policy needed). The first
promotion is ds4f-syn's `max_wire = 2, max_accepted = 1`, gated by
the round-trip-removal trigger (§2.2.10). F2 and F3 exercise
`max_wire = 2` in the S1 replay harness regardless, so the mechanism
is proven where it costs nothing.

#### 2.3.2 The cross-boundary notify test (the `Either` arm's ghost)

Both syntheses reject the `Either` arm but both also say (§8 ds4f-syn,
§7 glm52-syn) that the cross-boundary case (sync consumer + async
wrapper on the same mailbox) should be pinned by a test when S3 lands,
not assumed away.

`[pick]` The S3 slice includes trace F29 (§6): an async `Stream`
wrapper over a sync-driven `MailboxCore`, where the underlying driver
is sync (condvar-armed). The `Waker` arm must fire correctly under the
mailbox-lock-replaceability contract of §2.1. If it does not, the
`Either` arm is the documented escape hatch — but it is added in
response to F29 failing, not preemptively. `[credit:glm52-syn, ds4f-syn
for the open question; m3 for the Either shape if needed]`

#### 2.3.3 The multi-client counter probe

ds4f-syn §8 names this as the precondition that decides whether
prediction can tighten `%begin`-time verification. The probe lives at
[`.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) and
its README's Q-1 is open.

`[pick]` **design2 does not run the probe** — that's an empirical
act, not a design act. design2 records that:

- v1 routes by FIFO; the probe's outcome does not change v1.
- If the probe shows the counter is per-connection (diff = 1 always
  holds under multi-client contention), a strictly-additive tightening
  — assert at `%begin` that `number == last_number + 1` — is
  promoted. This is a one-line check added to the framing core.
- If the probe shows the counter is server-global, F16 (number-skip
  tolerance) is the operational reality and prediction stays deferred
  permanently.

The probe is the trigger; v1 is correct under either outcome.

---

## 3. Updated type sketches (the picks reflected)

The substrate sketches are unchanged from the syntheses; only the
picked refinements appear here. Sketches are illustrative, not
normative.

### 3.1 `SessionLimits` (§2.2.5)

```rust
pub struct SessionLimits {
    pub max_accepted: usize,                 // AcceptedPermit bound
    pub max_wire: NonZeroUsize,              // WirePermit bound; may not be zero
    pub max_line_bytes: usize,               // reader-side allocation cap
    pub max_reply_body_bytes: usize,         // pre-decode body-byte cap (§2.2.2)
    pub reader_inbox: ByteQueueLimit,        // bounded wire inbox between reader and driver
    pub mailbox: MailboxLimits,              // item + byte budgets per mailbox
}
```

### 3.2 `PendingRequest` (§2.2.2 body-byte accounting)

```rust
struct PendingRequest {
    mailbox: MailboxId,
    accepted: bool,                          // holds an AcceptedPermit
    cancelled: AtomicBool,                   // §2.2.9 belt-and-suspenders
    cancel_state: CancelState,               // None / Requested / Acknowledged
    kind: RequestKind,                       // Application | Management
    body_kind: BodyKind,                     // Rows | Raw | Empty (§2.2.7 of m3, consulted at route)
    body_bytes: usize,                       // §2.2.2 — charged BEFORE decode, against max_reply_body_bytes
}
```

### 3.3 `CoreEvent` (§2.2.4 diagnostic, §2.2.6 discard reason)

```rust
pub enum CoreEvent {
    Write(Vec<u8>),
    Row { mailbox: MailboxId, line: String },
    Terminal { mailbox: MailboxId, outcome: TerminalOutcome },
    Notification(NotificationLine),
    Diagnostic { line: String },             // §2.2.4 — unrecognized outside-block line
    SessionClosed(CloseCause),
}

pub enum DiscardReason {                     // §2.2.6
    Cancelled,
    ResponseTooLarge,
    ConsumerTooSlow,
    MalformedTrailer,
}

pub enum TerminalOutcome {
    Delivered { kind: TerminalKind, tail: Option<Vec<u8>> },
    Discarded { reason: DiscardReason },     // retained terminal record; terminal_outcome() still resolves
}
```

### 3.4 Driver trait (§2.2.6 writer-result, transport-close)

```rust
pub trait Driver {
    fn writer_result(&mut self, result: WriterResult);   // §2.2.6 — writer reports back
    fn transport_closed(&mut self, error: TransportError); // §2.2.6 — distinct from SessionClosed
    // ... reader-input methods as in ds4f-syn §3.4
}

pub enum WriterResult { Ok, Err(WriterError) }
```

### 3.5 `OutputDemand` (§2.2.1 five-state)

```rust
pub enum OutputDemandState {
    Disabled,
    Enabling,
    Enabled,
    Disabling,
    Cancelling,                              // §2.2.1 — reachable from Enabling on disable()
}
```

The `Cancelling → Disabled` transition fires on the *disable-toggle*'s
`%end` ack (not the enable-toggle's). The `Enabling → Enabled`
transition fires on the enable-toggle's `%end` ack.

### 3.6 `NotifyHandle` (§2.1 reconciliation)

```rust
pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(std::task::Waker),                 // bare; replaceability via mailbox lock (§2.1)
}
```

---

## 4. Build order (S1–S6, ds4f-syn labeling)

Adopted from ds4f-syn §4, with the recovered picks slotted into the
slices that prove them. F-numbers refer to §6.

| slice | proves | ships | gates |
|---|---|---|---|
| **S1 — wire ledger under the sync surface** | framing grammar + number pairing; FIFO demux; two-permit accounting; cancel-as-discard with terminal retention; bounded admission; pre-decode body-byte charging (§2.2.2); `SessionLimits` type-level discipline (§2.2.5); `DiscardReason`/`WriterResult`/`transport_closed` (§2.2.6); belt-and-suspenders `AtomicBool` (§2.2.9) | `FramingCore`, `RuntimeCore` (FIFO, permits = 1/1), `MailboxCore<T>` with Condvar-only notify, reader + driver + decoupled writer, `session.execute` unchanged | F1-F18, F23-F28 (subset) |
| **S2 — attach barrier + capability probe** | `Spawned → AwaitingStartupBegin → DrainingStartup → ProbingCapabilities → Live`; catalog refuses declared-Unsupported work; management requests through the ordinary ledger; `RequestKind::{Application, Management}` | `CapabilitySnapshot`, attach/probe command sequence, `Live` gate | F19, F27 (catalog-expressiveness) |
| **S3 — async arm** | Waker notify arm (bare, §2.1 contract); `Stream` adapter; the 2×2 driver matrix; cross-boundary test F29 | `NotifyHandle::Waker`, `poll_recv`, `MailboxStream<T>` | F29 (cross-boundary), F17 (lost-wakeup with rapid re-poll) |
| **S4 — output demand + zero-copy `%output`** | five-state `OutputDemand` SM with `Cancelling` (§2.2.1); `%output`/`%extended-output`/`%pause`/`%continue` routing; `OutputGap` terminal; coalescing default; zero-copy `OutputRef`; local-view honesty | `OutputDemand`, `OutputRef` reuse buffer | F20, F23 (Cancelling), F28 (output-flood deadlock) |
| **S5 — projections + catalog facets** | `ObjectState<T>`; refresh-fence tainting to `Stale`; only-Complete-publishes-`Known`; `OrderingEvidence` enforced; one catalog with named facets | `ProjectionStore`, `ProjectionFacet`, the faceted `SchemaCatalog` | F21, F22 |
| **S6 — schema generation + catalog decomposition** `[defer]` | one declaration → typed struct + format + decoder + projection + availability; k2-7's 3-catalog split | the generator; the mechanical facet→catalog refactor; F27 (catalog-expressiveness round-trip) | F27 |

**S1 is the gate.** F2/F3 (pipelined depth-2) run in the S1 harness
regardless of the product default (1/1). The async arm does not begin
until S1's replay suite passes.

---

## 5. Deferred, with named triggers

Consolidated from the syntheses plus design2's deferrals.

- **Pipelining depth > 1 (`max_wire` > 1, `max_accepted` > 1).**
  *Triggers (independent, either suffices, §2.2.10):* (a) a measured
  consumer whose round-trip latency dominates — the throughput
  argument; (b) a measured cancel-and-resubmit pattern that is
  observably slow — the responsiveness argument. *First step:* `max_wire
  = 2, max_accepted = 1` (ds4f-syn §2.3).
- **`push_counted(item, byte_size)` API (§2.2.3).** *Trigger:* a
  measured case where the `size_of::<T>()` byte proxy is wrong by
  >2×, causing spurious `ConsumerTooSlow` or unbounded effective
  queue growth.
- **`Weak<Mutex<RuntimeCore>>` back-reference in `MailboxHandle`
  (§2.2.8).** *Trigger:* a measured case where one-body-line-of-latency
  cancel is too slow (e.g. a long-running tmux command with no body
  output). *Resolution shape at that point:* a dedicated cancel-channel
  into the driver's select loop, not a shared `Mutex<RuntimeCore>`.
- **`Either` notify arm (§2.3.2).** *Trigger:* F29 fails — the
  cross-boundary case (async wrapper over sync driver) cannot be served
  by the bare `Waker` under the mailbox-lock-replaceability contract.
  The escape hatch is documented; the arm is added in response to F29,
  not preemptively.
- **Prediction-based `%begin`-time verification (§2.3.3).** *Trigger:*
  the multi-client counter probe at
  [`.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/)
  shows the counter is per-connection (diff = 1 holds under
  multi-client contention). *Promotion shape:* one-line `assert!` in
  the framing core.
- **`Collection` subscription scope.** *Trigger:* a consumer needing
  cross-pane-in-window scope where `Global` + client filter is
  measurably too lossy/late.
- **Reattach.** *Trigger:* a probe shows tmux preserves useful server
  state across a control-client crash **and** we accept best-effort
  reattach with no correlation to the dead client's in-flight request.
- **Schema generation (S6).** *Trigger:* the catalog surface is
  settled enough to generate against; hand-written builder maintenance
  starts dominating.
- **Write-side / bidirectional replay.** *Trigger:* a write-path bug
  read-side replay cannot reproduce. (The `Write`-as-event shape keeps
  the mechanism free even when the harness isn't shipped.)
- **Multi-client output-demand probe** (`lay-of-the-land.md` §7.4).
  Not a build decision — a precondition: does a second client's toggle
  corrupt this client's `%output` stream? Until probed, the SM is
  honest about its local view and the type says so.

---

## 6. Falsification: the merged replay suite

ds4f-syn's F1–F22 carried forward verbatim (the prior-wave substrate).
design2 adds F23–F29 for the recovered picks.

| # | trace | asserts | source |
|---|---|---|---|
| F1-F22 | (as in ds4f-syn §6) | (as in ds4f-syn §6) | ds4f-syn |
| **F23** | `disable()` issued between enable-toggle's `%begin` and `%end` | `OutputDemand` enters `Cancelling`; no `%output` body delivered in this window; resolves to `Disabled` on disable-toggle's `%end` ack | §2.2.1 `[credit:m3]` |
| **F24** | body of raw size just under `max_reply_body_bytes` that decodes to >`max` (octal expansion) | discarded with `DiscardReason::ResponseTooLarge`; decoded buffer not allocated | §2.2.2 `[credit:gpt56t]` |
| **F25** | unrecognized outside-block line (no known notification header) | surfaces as `CoreEvent::Diagnostic`; forwarded to `tracing`; never silently dropped | §2.2.4 `[credit:gpt56t]` |
| **F26** | API inbox saturated to its bound; consumer `Drop` | runtime observes `cancel_state == Requested` within one body-line inspection (the `AtomicBool`, not the API inbox message) | §2.2.9 `[credit:ds4f]` |
| **F27** | catalog-expressiveness: existing `commands/` and `variables/` modules round-trip through the catalog's operation/event entries | no current command unrepresentable; no projection/availability/decoder missing | §2.2.11 `[credit:k2-7]` |
| **F28** | output-flood deadlock: `%output` flood while a long command is in flight | reader and driver stay responsive; no deadlock; bounded reader inbox backpressures correctly | §2.2.11 `[credit:k2-7]` |
| **F29** | cross-boundary notify: async `Stream` wrapper over a sync-driven (condvar-armed) `MailboxCore` | `Waker` arm fires correctly under the §2.1 mailbox-lock-replaceability contract; no stale-waker wakeup | §2.3.2 |

**S1 gate:** F1-F18 plus F24 (pre-decode charging) and F26
(belt-and-suspenders). **S2 gate:** F19, F27. **S3 gate:** F29, F17
(re-run with rapid re-poll). **S4 gate:** F20, F23, F28.

The recovered-pick traces (F23-F29) are the design2 contribution to
the falsification surface. Each corresponds to a picked idea; each
fails (in a distinct way) if the implementation drops the pick.

---

## 7. What this act does not do

- **Does not relitigate the substrate.** The eleven ideas and the
  Waker contradiction are the seams design2 picks within; everything
  the syntheses settled (§1) is taken as given.
- **Does not run the multi-client counter probe.** That's an empirical
  act; design2 only records the consequences (§2.3.3).
- **Does not specify slice E's generator.** The catalog facet shape
  (glm52-syn §4.7) is the contract the generator must target; the
  generator itself is slice E, deferred with trigger.
- **Does not address every rough edge m3 §12 names.** Two are picked
  here (`Either` rejected, `body_kind` in framing rejected); three are
  deferred (`push_counted` §2.2.3, `Weak<Mutex<…>>` §2.2.8, the
  `Arc<Mutex<…>>` choice — moot under §2.1's reconciliation). m3's
  fifth uncertainty (the `ToRuntime` placeholder for attach) is filled
  by gpt56t's state chain, inherited as settled.

---

## 8. Summary

> The two syntheses agree on nearly everything; design2 picks within
> what they left open. The Waker contradiction is reconciled by
> locating replaceability in the mailbox lock (bare `Waker`, with the
> contract stated). Eleven distinctive ideas the syntheses dropped are
> re-adjudicated: eight adopted (`Cancelling` state, pre-decode
> body-byte charging, `ProtocolDiagnostic` channel, `SessionLimits`
> type discipline, `DiscardReason`/`WriterResult`/`transport_closed`,
> AtomicBool rationale, round-trip-removal framing, k2-7's two missing
> falsifiers); two deferred (`push_counted`, `Weak<Mutex<RuntimeCore>>`
  back-reference); one rejected (`ToggleOutput` as a distinct
  `CoreOutput` variant — the `Write`-as-event shape already carries
  it). Seven new replay traces (F23-F29) pin the picks.

---

## 9. References

Syntheses under review (this wave):

- [`design-syn0.glm52.md`](/.design/control2/design-syn0.glm52.md) —
  the glm-5.2 synthesis.
- [`design-syn0.ds4f.md`](/.design/control2/design-syn0.ds4f.md) —
  the deepseek-v4-flash synthesis.

The five original acts:

- [`design.glm52.md`](/.design/control2/design.glm52.md)
- [`design.gpt56t.md`](/.design/control2/design.gpt56t.md)
- [`design.ds4f.md`](/.design/control2/design.ds4f.md)
- [`design.k2-7.md`](/.design/control2/design.k2-7.md)
- [`design.m3.md`](/.design/control2/design.m3.md)

Orientation (this wave):

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) —
  the map; §7 the open seams.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the
  wire facts.

Grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current singleton-sink parser.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) —
  the current sync transport.
- [`.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) —
  the probe scripts; Q-1 (multi-client counter) is the open empirical
  question that design2 §2.3.3 hangs on.
