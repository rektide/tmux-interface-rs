---
type: Design act
title: "Runtime core — reply routing by order, command number as verification"
description: The control2 runtime correction, drafted as one act. Picks among the seams the orientation left open: a sans-IO runtime core whose framing state is `InBlock { command_number }` rather than a singleton sink, a FIFO pending-request table bounded by a permit pool, cancellation as drain-and-discard with terminal-record retention, attach as an ordinary management request sequence, and a two-worker v1 driver. Argues the demux key is submission order (the only key not dependent on a prediction assumption), with the command number serving as strict framing verification and the observability token — a refinement of the 'HashMap by number' sketch. Does not pick the Notify shape, the catalog one-vs-many question, or the subscription scope algebra.
resource: /.design/control2/design.ds4f.md
tags: [control-mode, runtime, sans-io, framing, pipelining, command-number, cancellation, permits, act]
status: draft
generated: { by: ai:deepseek-v4-flash, at: 2026-07-31T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-31
sources:
  - id: lay-of-the-land
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — where the control-mode design stands, and what is open"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference (this directory)"
    author: ai:glm-5-2
  - id: probe-readme
    resource: /.test-agent/tmux-pipelining/README.md
    title: "tmux -C accepts pipelining and tags each reply with a command number"
    author: ai:glm-5-2
  - id: stream3-glm52
    resource: /.design/command/stream3.glm-5-2.md
    title: "Stream3 — load-bearing operational contracts, the catalog side, the minimum slice"
    author: ai:glm-5-2
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: "Current sans-IO line dispatcher; singleton inflight sink, number thrown away"
    author: project
---

# Runtime core — reply routing by order, command number as verification

## 0. What this act is, and the direction it serves

The control2 orientation ([`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md))
deliberately made **no** selection among its open seams, to break the prior
wave's failure mode of accreting specification around unexamined assumptions.
This act is one of the selections that document exists to enable: the **runtime
core**, the piece the orientation explicitly identifies as where the correction
lands ("the correction is to the runtime state machine, not to the
architecture", §3). It answers the runtime seams the orientation names but does
not close:

- §7.1 **worker topology** — how many drivers the core needs;
- §7.2 **pipelining depth** — how many permits, and what the default is.

It also does the thing the protocol probe made newly load-bearing: design the
frame core around the fact that `%begin`/`%end`/`%error` carry a command number
([`tmux-protocol.md`](/.design/control2/tmux-protocol.md) §2), replacing the
positional singleton-sink demux of the current crate.

This act deliberately does **not** decide the other seams — the `Notify` exact
shape (§7.8), whether the catalog is one type or several (§5), the subscription
scope algebra (§7.3), or the migration path (§7.7). Those get their own acts.
The discipline of the control2 wave is narrow acts; this one stays inside the
runtime core and the transport seam it owns.

---

## 1. Assessment of the control2 wave docs — what I accept, and one refinement

### 1.1 What I accept as given

The two control2 documents, and the prior wave they cite, are consistent
enough to build on without re-deriving. I accept, in full:

- **The protocol facts** ([`tmux-protocol.md`](/.design/control2/tmux-protocol.md)):
  one reply block per command; the number on `%begin` and the matching
  `%end`/`%error`; replies in submission order; serial server-side processing;
  notifications never inside a block; the startup block is well-formed and
  carries a number too.
- **The architecture** ([`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md)):
  `SchemaCatalog` (immutable) + `SessionRuntime` (mutable), honest
  projections, req/res as `collect`. Not reopened.
- **The load-bearing nine** ([`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md)
  §2): permit transfer admission, monotonic cancellation, terminal control
  records, byte budgets, strict framing, capability probe, output demand as a
  state machine, only-complete-snapshots-publish-`Known`. Restated under demux
  in §9 — each survives, one with a mechanism change (the wave already
  qualified contract 2, `Draining`).
- **Sans-IO as the discipline** (lay-of-the-land §4): the core exposes
  queries/mutations, performs no I/O, and lets a driver decide how to wait.

### 1.2 The one refinement I add

The probe README sketches the successor runtime as "a `HashMap<CommandNumber,
RequestControl>` and a demux step on `%begin`". **A `HashMap` keyed by command
number cannot be the demux structure**, because the client does not know a
command's number until tmux emits its `%begin`. A demux key must be knowable
at *submission* time. The command number is assigned server-side, observed only
when the reply arrives.

Two candidate keys that *are* knowable at submission time:

- **Submission order (FIFO position).** Guaranteed by the protocol: server
  processing is serial per client, one reply per command, replies in submission
  order (`tmux-protocol.md` §3, §6 guarantee 4). The *k*-th reply belongs to the
  *k*-th outstanding submission. No assumption beyond what the probe verified.
- **Predicted number (`last_observed + 1`).** Works only if numbers increment
  by exactly 1 per command on this connection. The probe verified diff = 1 for
  a single client on 3.6, but the observed base was ~480 on a fresh server,
  which suggests the counter may be server-global rather than per-connection.
  **Whether diff = 1 survives a second attached control client is unprobed**
  (README Q-1). If another client's commands share the counter, our observed
  numbers would skip, and strict prediction would kill the session on a false
  `ProtocolError`.

**This act picks FIFO order as the demux key, and the command number as a
verification token.** The number is used for (a) pairing `%begin` with the
matching `%end`/`%error` (same number required — a mismatch is a strict framing
error), (b) the observability/tracing vocabulary, (c) replay-trace assertions.
Whether numbers are strictly consecutive is recorded per connection as a
diagnostic, not relied on as a correctness invariant. If a later probe proves
diff = 1 holds under multi-client contention, prediction can be enabled to
verify at `%begin`; until then, verification at `%end` costs nothing and
assumes nothing.

This preserves the *point* of the command-number correction — explicit,
verifiable reply routing that collapses the `Draining`/`AwaitingBegin`/positional-slot
machinery — without baking in an unprobed property. The states collapse
because the core holds a **queue** of pending requests rather than a singleton
slot, which is true at any depth; the number then guards the queue, rather than
being the queue's key.

---

## 2. The wire facts the core leans on

Restated as constraints, not choices (from `tmux-protocol.md` §6):

| # | wire fact | consequence for the core |
|---|---|---|
| W1 | one reply block per command, in submission order | demux by FIFO; the head of `pending` is the next `%begin`'s owner |
| W2 | number on `%begin` and matching `%end`/`%error` | verify pair on terminal; mismatch = `ProtocolError` |
| W3 | notifications never inside a block | `OutsideBlock` / `InBlock` switch is sufficient; no third interleaved state |
| W4 | serial per-client processing; pipelining safe | permits bound `pending`; no client-side serialization *required* |
| W5 | startup block well-formed, carries a number | attach is an ordinary first request; its block seeds the counter baseline |
| W6 | no causal link, no consistency token, no re-attach correlation | nothing here claims otherwise |

The current parser ([`parser.rs`](/src/control_mode/parser.rs:75-138)) matches
`%begin`/`%end`/`%error` by prefix and routes body to a singleton `inflight`
slot, discarding the numbers entirely. This core replaces the singleton with a
FIFO and stops discarding the numbers.

---

## 3. The core: `RuntimeCore`, sans-IO

The core owns framing + pending-request accounting + reply routing. It performs
no I/O: a driver feeds it lines and actions, and it returns events. It is a
plain data structure, `Send + Sync` under one mutex or owned by one driver.

```rust
pub struct RuntimeCore {
    frame: Frame,
    pending: VecDeque<PendingRequest>,   // FIFO; length <= permits granted
    permits: usize,                       // remaining pipeline budget
    last_number: Option<CommandNumber>,   // observed base, for diagnostics + tracing
}

enum Frame {
    OutsideBlock,
    InBlock { number: CommandNumber },   // owned block; body routes here
}

struct PendingRequest {
    mailbox: MailboxId,
    cancelled: bool,          // consumer gone; discard body, retain terminal
    kind: RequestKind,        // Application | Management
}

enum RequestKind {
    Application,              // a consumer query
    Management,               // attach / probe / baseline / output-demand; no consumer mailbox
}
```

The `MailboxId` refers to a consumer-side mailbox core (the wave's second
sans-IO core, lay-of-the-land §4.1), which this act does not fully design — it
only requires the mailbox to offer a bounded data queue plus a terminal control
record (load-bearing contract 4). The runtime delivers rows and terminals into
it; it never reads from it.

**Interface.**

```rust
impl RuntimeCore {
    // Actions (from the driver):
    pub fn submit(&mut self, req: PendingRequest, encoded: Vec<u8>)
        -> Result<CoreEvent, SubmitError>;
    pub fn cancel(&mut self, mailbox: MailboxId);

    // Input (from the reader):
    pub fn push_line(&mut self, line: &str) -> Result<CoreEvent, ProtocolError>;
}

pub enum CoreEvent {
    Write(Vec<u8>),                          // encode a command for tmux stdin
    Row { mailbox: MailboxId, line: String },// body line for the current block's owner
    Terminal { mailbox: MailboxId, outcome: TerminalOutcome }, // block closed
    Notification(NotificationLine),          // outside any block; dispatched elsewhere
    SessionClosed(CloseCause),               // %exit, EOF, or framing death; fails all
}
```

Notes on the shape:

- **`submit` returns `Write`.** The core *emits* the command to write rather
  than letting the driver write inline. This keeps the core pure and makes
  write-order observable for replay conformance when write-side replay is
  promoted (currently pruned to v2, stream3 §3.5 — the mechanism is free to
  keep even when the harness isn't shipped).
- **`Notification` is opaque here.** The frame core only knows "a line outside
  any block that is not a block frame". Parsing and scope-routing it is the
  subscription table's job, per `tmux-protocol.md` §7 ("notification routing is
  wholly separate from reply routing"). Keeping it opaque keeps the core's
  routing model single-purpose.
- **`Terminal` always routes to the owner's mailbox**, including a cancelled
  owner (terminal record retention, §6). This is the load-bearing contract 4.

---

## 4. The state machine

Three transitions, matching `tmux-protocol.md` §7's observation that the
`OutsideBlock` / `InBlock` switch is mandatory and only the *type* of `InBlock`
changes:

```
OutsideBlock --%begin <t> <num> <f>--> InBlock { number: num }
InBlock      --body line-------------> InBlock            (body routes to owner)
InBlock      --%end/%error <t> <num> <f>--> OutsideBlock  (num must equal block's)
```

Per-transition rules:

- **`%begin` (OutsideBlock).** If `pending` is empty and this is not the startup
  attach request (which is always the first thing enqueued), `ProtocolError`
  (tmux emitted a block we never submitted). Otherwise pop the head of
  `pending`, enter `InBlock { number }`. Record `last_number` if unset (the
  startup block seeds it).
- **Body line (InBlock).** Route to the owner's mailbox — or discard, if the
  owner is `cancelled`. This is the entire "drain" path; it is a branch on one
  bool, not a state. Body lines are routed by the framing switch, never by
  leading character (a body line may begin with `%`; `tmux-protocol.md` §1).
- **`%end` / `%error` (InBlock).** If `num != frame.number`, `ProtocolError`
  (W2, strict framing). Deliver `Terminal { outcome }` to the owner's mailbox,
  release the permit, pop the request, return to `OutsideBlock`.
- **`%end` / `%error` (OutsideBlock), or `%begin` while InBlock, or a block
  frame with wrong arity / non-numeric number.** `ProtocolError`. This is the
  strict framing grammar (load-bearing contract 6): malformed transitions close
  the session; they are never reinterpreted as rows.
- **`%exit`, or EOF on the wire inbox.** `SessionClosed(cause)`; every pending
  request fails with the cause.

The `Draining` state of the prior wave **does not exist here**. There is no
"hold the slot until terminator": the slot is a queue head, and the queue
position is unaffected by cancellation. The *spirit* of the old contract —
the next query's `%begin` must never be misrouted to a dropped query's consumer
— is preserved by the FIFO invariant plus the number pairing check, which is a
strictly stronger guarantee than holding a slot (it detects the misrouting
class even if order ever broke).

---

## 5. Permits and pipelining depth (open seam §7.2, picked)

**Permit model.** Each accepted request consumes one permit at admission; the
permit transfers with the request through `pending` and is released only at its
block terminal. `pending.len() <= total_permits` at all times. `submit` when
permits are exhausted returns `SubmitError::Busy`. This is load-bearing
contract 1 made concrete: a bounded API inbox is theater if `pending` is an
unbounded `VecDeque` — here `pending` is bounded by the same permit pool that
admitted the request.

**Default depth: 1.** The conservative default, behaviorally equivalent to
today's serialization (one outstanding command), *but* over the new machinery:
number-verified framing, queue-based cancellation, and a knob that costs
nothing to turn. The architectural correction holds at depth 1.

**Why depth N is a pure knob, and when to turn it.** Because the demux key is
FIFO order and `InBlock` is a single value, depth changes nothing structural —
it is one `usize` and one `Busy` boundary. N > 1 buys two concrete things,
neither of which is parallel query speedup (the server is serial, W4):

1. **Round-trip removal between consecutive commands.** tmux starts the next
   command the moment the previous reply finishes; with depth 1, the client
   spends a round-trip delivering it.
2. **Cancellation responsiveness.** Dropping request A whose block is streaming:
   at depth 1, the next submission waits for A's block to drain; at depth N, B
   was already written, so tmux processes B immediately after A.

Neither is proven critical yet. **Promote to N when** a workload demonstrates
that a management command (output-demand toggle, probe) or a subsequent query
is measurably delayed behind a long streaming reply. Per the wave's
"promote when measured" discipline, depth 1 ships; depth N is a one-line
profile change.

---

## 6. Cancellation

The consumer's `Drop` (via the shared control record's `cancel_requested:
AtomicBool`, contract 3) plus a `cancel(mailbox)` action on the core:

- **Before submission** (request still awaiting a permit): remove it, return
  the permit, never write. This is "free at submission" taken literally.
- **After submission** (in `pending`): mark the request `cancelled`. Body lines
  are discarded on arrival (§4); the mailbox **retains its terminal record** so
  a late `terminal_outcome()` still resolves (lay-of-the-land §6.2); the permit
  is released when the block terminates.

There is no special "don't free a written query before `%begin`" rule. The
queue head can be cancelled freely; the next `%begin` still maps to it, its
body is dropped, and only after its terminal does the *next* head become the
active owner. Misrouting is structurally impossible because routing is
positional in the queue, not ownership-based.

The `AtomicBool` is belt-and-suspenders against a full API inbox: the driver
consults the shared flag when it next inspects that request even if the
`cancel` message cannot get through.

---

## 7. Attach, management requests, and the number baseline

Attach is **not a special framing case** — it is the first ordinary request
sequence (tmux-protocol.md §7: "attach is not a special framing case; it's a
sequence of commands whose replies must be consumed before the runtime declares
itself Live").

- The runtime enqueues the attach request as the first `pending` entry,
  `kind: Management`, with its own management sink.
- Its block is the startup block (W5). The `%begin` for it sets
  `last_number`, the diagnostic baseline.
- The probe and baseline commands are further `Management` requests in the same
  queue. Their replies are consumed before the runtime declares `Live`
  (load-bearing contract 7: capability probe before any application operation).
- `Application` requests may not be admitted until the probe's reply is
  consumed, so the catalog can truthfully resolve `Unsupported` pre-write.

Management requests reuse the whole machinery — FIFO, verification, permits —
with the only difference being `kind: Management` and no consumer mailbox.

---

## 8. Worker topology (open seam §7.1, picked)

The sans-IO core needs **zero** drivers of its own; the driver question is a
transport question, and the core is agnostic to the answer. Picking a v1:

**v1 = two workers.** (1) A **reader thread** that blocks on tmux stdout,
enforces the byte-budgeted line reader (`max_wire_line_bytes` before
allocation, contract 5), and forwards complete lines through the bounded wire
inbox to the driver. (2) A **driver loop** that owns the `RuntimeCore` and the
stdin writer, and performs a bounded, fair receive over the wire inbox + the
API inbox (submissions, cancellations, shutdown). On a line: `push_line`. On an
API message: `submit`/`cancel`, then perform any returned `Write`.

This matches the prior wave's two-worker v1 (stream3 §3.1) and honors "promote
when measured": **promote to three workers** (separate stdin writer) only when
measurement shows stdin-write latency delaying stdout draining by more than
~1ms under realistic load. The alternative of a single worker using non-blocking
stdout reads is rejected for v1: it forces a busy-wait or a wakeup channel into
the reader, trading a simple blocking reader for a fragile poll loop.

The core's sans-IO nature means the driver loop can equally be an async task
over `poll_fn` (runtime-neutral notify seam) — a separate act (§7.8) decides
that shape. The two-worker sync driver is the v1 that needs no async runtime.

---

## 9. The load-bearing nine, restated under demux

| contract | status under this core | mechanism |
|---|---|---|
| 1 permit transfer admission | **stands** | permits granted at admission, held through `pending`, released at terminal (§5) |
| 2 `Draining` as a state | **dissolves; intent preserved** | queue-head discard + number-pairing check replace slot retention (§4, §6) |
| 3 monotonic cancellation | **stands** | `AtomicBool` + `cancel` action; flag survives full inbox (§6) |
| 4 terminal records separate from data queues | **stands** | mailbox-side; runtime always writes `Terminal` into the control record (§3) |
| 5 byte budgets | **stands** | reader-side, before allocation (§8) |
| 6 strict framing grammar | **stands, strengthened** | number pairing + transition table close the session on violations (§4) |
| 7 capability probe before app ops | **stands** | attach/probe/baseline are management requests; applications not admitted before Live (§7) |
| 8 output demand as a state machine | **stands** | unchanged; a management request family (§7) |
| 9 only complete snapshots create `Known` | **stands** | projection-side; untouched by this act |

Nothing load-bearing is weakened. The only mechanism change is contract 2's —
and that change was already anticipated by the orientation's footnote.

---

## 10. Falsification: replay conformance tests

The core is real when these traces pass against a replay transport (feed wire
lines, assert core events; the wave's falsification discipline). Each kills a
specific failure mode.

| # | trace | asserts |
|---|---|---|
| R1 | submit A, B (depth 2); feed A's block then B's block | A's body rows → A's mailbox; B's → B's; two `Write` events in submission order |
| R2 | feed `%begin 1000 7 1` then `%end 1000 8 1` | `ProtocolError` (number mismatch), not a delivered terminal |
| R3 | feed `%end` outside any block | `ProtocolError` |
| R4 | feed `%begin` while InBlock | `ProtocolError` |
| R5 | submit A, B (depth 2); cancel A; feed A's block then B's | A's body discarded; A gets `Terminal`; B's rows → B's mailbox |
| R6 | feed `%begin` with empty `pending` (beyond the startup request) | `ProtocolError` |
| R7 | startup attach request; feed its block; assert `last_number` set | attach block routed to management sink; baseline observable |
| R8 | feed `%exit` mid-block | `SessionClosed` delivered to every pending mailbox |
| R9 | feed a block frame with non-numeric / missing number | `ProtocolError` |
| R10 | fill permits; submit | `SubmitError::Busy`; no `Write` emitted |

R2, R5, R6 are the ones the prior runtime could not express: R2 because the
number was thrown away, R5 because `Draining` existed to hide the routing
problem, R6 because an empty `pending` was indistinguishable from a legitimate
`%begin`.

---

## 11. What this act deliberately does not decide

Per the control2 discipline, these stay open and get their own acts:

- **The `Notify` exact shape** (§7.8) — trait vs enum vs `Waker`-everywhere.
  This act only requires the mailbox's terminal control record and bounded data
  queue; the wake mechanism is orthogonal.
- **The catalog one-vs-many question** (§5) — whether schema declarations,
  capability probes, availability, projection metadata, and rule evidence are
  one `SchemaCatalog` or several. The core here treats the catalog as an
  external resolver that hands back `{ PendingRequest, encoded }`; it is agnostic.
- **The subscription scope algebra** (§7.3) — how `EventSpec.FreshnessScope`
  composes. Notifications are opaque to this core.
- **The consumer-side mailbox core** (§4.1) — its exact `Arc<Mutex<…>>` shape,
  overflow policies, and `collect` projection. Only its two required surfaces
  are assumed (§3).
- **Migration** (§7.7), **re-attach** (§7.5), and **the output-demand multi-client
  race probe** (§7.4) — out of scope for the frame core.
- **Pipelining depth N** — the knob exists (§5); the value is a measured
  promotion, not an act decision.

---

## 12. What I am unsure of

- **The multi-client counter question.** Whether command numbers stay
  consecutive when a second control client is attached is `[probe-needed]`
  (README Q-1). The design is robust either way (FIFO key), but the answer
  determines whether diff = 1 can later be promoted to a `%begin`-time
  verification invariant.
- **Whether `Write` as a returned event is the right seam.** It makes the core
  pure and write-side replay trivial, but it adds a `Vec<u8>` allocation per
  command. A driver-facing "here is the encoded command, you write it" vs
  "core returns the write to you" distinction may be bikesheddy; the act takes
  the pure route because it costs nothing until measured.
- **Depth-1 default vs an early depth-2.** The cancellation-responsiveness
  argument (§5) is real but unmeasured. If the first production workload shows
  a management command routinely blocked behind a long reply, the default flips
  to 2 with no design change. I would rather ship 1 and measure than pre-tune.

---

## 13. References

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) — the orientation
  this act selects within; §3 (the correction), §4 (sans-IO), §7 (the seams).
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the wire facts
  (§2, §3, §6) and the "InBlock { command_number }" observation (§7).
- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the current
  singleton-sink parser this core replaces.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the current
  sync transport (one in-flight slot, FIFO queue, positional rendezvous).
- [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) — the load-bearing
  nine, the two-worker v1, the promote-when-measured discipline.
- [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md) — the
  settled architecture this act extends.
- [`/README.md`](/.test-agent/tmux-pipelining/README.md) — the probe findings;
  the `HashMap` sketch §1.2 refines.
