---
type: Design act (round 4 — state segmentation)
title: "control2 design4 — right-sized state cells under one sans-IO coordinator"
description: A fourth design act for the control2 wave. Rounds 1-3 converged the substrate (FIFO demux with command-number verification, dual permits, two sans-IO cores, three-state cancel, attach-as-barrier, zero-copy Bytes receive path) but left every runtime-side concern inside one monolithic RuntimeCore — eight-plus distinct state machines (framing, reply ledger, admission, lifecycle, output demand, subscriptions, projections, outbound queue) sharing one struct and one transition function. This act's contribution is structural: segment the state-holding systems into independently-owned, independently-testable, independently-bounded cells, composed by a stateless coordinator that owns the cells and nothing else. Each cell is small (a handful of fields, an enumerable state set), sans-IO by construction, single-writer by discipline (no interior locks anywhere in the runtime core), and falsifiable by its own micro-harness plus the wave's carried replay matrix. Produces the State Register (a total accounting of every mutable field in the system, its owner, its mutators, and its bound), the cell inventory with per-cell contracts, the composition and borrow-threading rules that keep design3's zero-copy path intact, a revised build order where each slice ships whole cells, and the independence test — the falsifier for the segmentation itself.
resource: /.design/control2/design4.gpt56s.md
tags: [design, design4, control-mode, sans-io, state-segmentation, state-cells, coordinator, single-writer, zero-copy, build-order, falsification]
status: draft
generated: { by: ai:gpt-5.6-sol, at: 2026-08-16T00:00:00Z }
verified: { by: unverified }
stale_after: 2027-02-16
sources:
  - id: design3
    resource: /.design/control2/design3.glm52.md
    title: "control2 design3 — bytes::Bytes as the unified wire type"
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
  - id: orientation
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — orientation and open seams"
    author: ai:glm-5-2
  - id: protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
---

# control2 design4 — right-sized state cells under one sans-IO coordinator

## 0. Situation: what this wave has, and what it still lacks

The control2 corpus now runs: two orientation documents
([`lay-of-the-land.md`](lay-of-the-land.md),
[`tmux-protocol.md`](tmux-protocol.md)), five parallel design acts, two
syntheses ([`design-syn0.glm52.md`](design-syn0.glm52.md),
[`design-syn0.ds4f.md`](design-syn0.ds4f.md)), and two follow-up acts —
[`design2.glm52.md`](design2.glm52.md) (throughput posture: real depth,
required decoupled writer, async co-equal) and
[`design3.glm52.md`](design3.glm52.md) (buffer strategy: `bytes::Bytes`
as the unified wire type, one unavoidable copy per direction, the core
stays borrowed).

What is settled, and will not be relitigated here:

- **FIFO demux with the command number as verification token**
  (`[credit:ds4f]`): the *k*-th `%begin` belongs to the *k*-th
  outstanding submission; the number pairs `%begin`↔`%end`, traces, and
  asserts in replay. Never the routing key. Prediction stays deferred
  behind the multi-client counter probe (Q-1).
- **Dual permits** (`[credit:gpt56t]`): `AcceptedPermit` (admission)
  and `WirePermit` (wire window) as two independently-sized pools.
- **Strict two-state framing**: `OutsideBlock` / `InBlock`, structural
  header parsing, `ProtocolError` on any violation.
- **Attach as an ordinary command sequence with a probe barrier**:
  `Spawned → AwaitingStartupBegin → DrainingStartup →
  ProbingCapabilities → Live`.
- **Three-state cancel with terminal retention**
  (`[credit:m3]`): `None / Requested / Acknowledged`; discard-on-arrival;
  `terminal_outcome()` survives handle drop.
- **The MailboxCore contract** (`[credit:m3]`, quarantined Notify seam):
  per-handle bounded queue + terminal + cancel + `Option<NotifyHandle>`
  over `enum { Condvar, Waker }`, bare `Waker` with replaceability via
  the mailbox lock (`[syn:glm52 + ds4f-syn]`).
- **Zero-copy receive path** (`[credit:design3]`): reader reads into a
  reused `BytesMut`, splits lines as `Bytes`; the core is borrowed
  (`&str` in, borrowed actions out); the driver bridges borrow→owned at
  exactly one site (`slice_ref`).
- **The `execute() = submit + collect` reduction** as the migration
  shim (`[credit:k2-7]`).
- **Replay conformance** as the falsification discipline.

What is *not* settled — and what this act targets — is the **shape of
the state that holds all of this**. Every document in the corpus, from
the five acts through design3, hosts the runtime's state in one
monolithic `RuntimeCore`:

```rust
// design2 §4.1 — the shape every later doc inherits
pub struct RuntimeCore {
    frame: FramingCore,
    pending: VecDeque<PendingRequest>,
    accepted_budget: PermitAccount,
    wire_budget: PermitAccount,
    outbound: VecDeque<Outbound>,
    output_demand: OutputDemand,
    state: RuntimeState,
    limits: SessionLimits,
    // ... plus, across the corpus: projections, subscriptions,
    // last_number, body accounting, discard flags, capability snapshot
}
```

That is **eight-plus state machines in one struct**, mutated by one
omnivorous `push_line`/`submit`/`cancel` surface. The wave kept
splitting *APIs* (catalog/runtime, core/mailbox, sync/async) but never
split *state*. The costs are quiet but real:

- **No unit of review.** A change to output-demand transitions reads as
  a change to the runtime; nothing structural distinguishes it from a
  change to demux routing.
- **No unit of test.** The replay matrix exercises the whole; the parts
  are only reachable through the whole. The corpus's own discipline —
  "each selection separately attackable" — stops at the struct
  boundary.
- **No unit of bounding.** Memory bounds are argued globally (design3
  §5) rather than per-owner; a budget leak in one concern is invisible
  until it is a leak in the runtime.
- **One transition function accretes.** `push_line` in the god-object
  shape must consider every concern on every line. The corpus's
  `FramingOutcome`-then-`CoreAction` pipeline already fixed the *data*
  flow; the *control* flow stayed monolithic.

This act's directive (from the wave commission): *separate and segment
the state-holding systems into right-sized — or small — pieces, while
respecting the split, sans-IO aspects already established.* The claim:
the corpus contains a natural decomposition that (a) partitions the
load-bearing nine contracts one-cell-each, (b) preserves design3's
borrowed/zero-copy core exactly, (c) makes glm52's single-writer lock
discipline checkable per cell rather than aspirational for the whole,
and (d) turns the build order into a sequence of whole-cell landings.

---

## 1. The needs and tensions this act must satisfy

Before the design, the obligations — stated so the design can be graded
against them. These are the corpus's underlying needs, desires, and
tensions, consolidated; each gets a disposition in §3-§8.

### 1.1 Needs (the reasons the crate exists)

| # | need | source |
|---|---|---|
| N1 | **Watch a pane** — subscribe to `%output` for pane %5 indefinitely, high-volume, allocation-free in steady state | `stream.md` §3; design3 §6 |
| N2 | **Comfortable one-shot control** — `execute(cmd) -> Reply` for the 95% scripting case | k2-7's reduction; gpt56t's phase-1 contract |
| N3 | **Burst throughput** — initial state sync and bulk configuration want wire depth ≥ 8, not round-trip-per-command | design2 §1.1 |
| N4 | **Embedded daemon compatibility** — a consumer that refuses any async runtime must be first-class | orientation §6.1 |
| N5 | **Testability without tmux** — the core drives from recorded traces; no live server in CI | replay conformance |
| N6 | **Memory bounds under adversarial input** — slow consumers, oversized lines, output floods; bounded or terminal, never OOM | load-bearing nine, contracts 4-5 |
| N7 | **Honest state** — projections that distinguish `Known / Stale / Gone`, never lying about freshness | stream2-syn2 |
| N8 | **Migration without churn** — existing call sites change import paths, not shapes | T7 |

### 1.2 Tensions (where the corpus pulled in two directions)

| # | tension | poles | corpus state |
|---|---|---|---|
| T1 | throughput posture | depth 8/32 shipped default (design2) vs depth 1 promoted-when-measured (syn0) | unresolved by argument; both deferrals exist |
| T2 | routing epistemics | prediction (4 acts) vs FIFO+verify (ds4f) | **settled: FIFO+verify**; prediction deferred behind probe Q-1 |
| T3 | buffer strategy | owned Strings at boundaries vs borrowed core + Bytes at edges | **settled by design3**: borrowed core |
| T4 | consumer parity | "blocking recv canonical" vs "neither canonical" vs "async additive later" | design2 says co-equal in slice 1; ds4f-syn says additive phase 2 |
| T5 | catalog philosophy | one type with facets vs three composing types vs dumping ground | one-with-facets now, mechanical split at slice E |
| T6 | cancel responsiveness vs memory bounds | free caller state immediately vs hold ledger entry to terminator | **settled: dual permits** express both |
| T7 | composition | monolithic core (all docs) vs segmented cells (this act's mandate) | **open — the subject here** |
| T8 | core purity vs convenience | core emits actions (pure, replay-observable) vs core pushes mailboxes directly | actions shape settled (ds4f); segmentation makes it load-bearing |

Dispositions: T2, T3, T5, T6 are inherited as settled. T1 and T4 get
*structural* resolutions in §5 (the knob and the arm each become
single-cell concerns, dissolving the "one posture must win" framing).
T7 and T8 are what this act designs.

---

## 2. The segmentation principle

**Definition — state cell.** A state cell is a struct that (1) owns one
concern's mutable state and nothing else, (2) exposes transition
methods that take `&mut self` plus borrowed inputs and return small
value/enum outputs, (3) performs no I/O, no allocation on the hot path,
no locking, and no calls into other cells, and (4) is falsifiable by a
micro-harness that constructs it standalone.

**Right-sized means:**

- **≤ ~6 enumerable states** per state machine (a `match` you can hold
  in your head; the corpus's own machines — framing 2, output-demand 5,
  lifecycle 6, cancel 3 — all qualify).
- **≤ ~5 fields**, each either a counter, a bounded queue, a small
  enum, or a table keyed by one identity.
- **One knob.** Each tunable bound in `SessionLimits` is owned by
  exactly one cell; the cell that enforces a budget is the cell that
  holds the state the budget bounds.
- **One contract from the load-bearing nine.** See §3.1 — the nine
  partition one-each, which is the strongest evidence the cut is
  natural rather than arbitrary.
- **Independently constructible.** Defaults exist; the micro-harness
  needs no other cell. If a cell cannot be tested alone, it is cut
  wrong.

**Composition rules:**

- **C1 — cells never call cells.** The coordinator sequences them; each
  cell's output is a value the coordinator (or driver) interprets.
  Rippling transitions are impossible by construction.
- **C2 — the coordinator owns cells, not state.** `ControlCore` holds
  `Cells` and zero fields of its own. Enforced by construction and by
  the independence test (§7).
- **C3 — single writer.** Exactly one thread (the coordinator loop)
  may mutate runtime-side cells. Therefore **no cell contains a lock,
  atomic, or channel** — interior synchronization is structurally
  unnecessary, and glm52's "reader is the single mutator" discipline
  becomes a per-cell checkable property instead of a whole-runtime
  promise. Cross-thread state (outbound queue, mailboxes, cancel
  flags) lives *outside* the cell set, at the driver/mailbox layer,
  each with its own explicitly-chosen synchronization (§4.3).
- **C4 — borrowed through and through.** Cells speak `&'a str` and
  return borrowed/effect values. design3's bridge (`slice_ref`) happens
  once, in the driver, after the coordinator's actions are returned.
  No cell ever sees a `Bytes`.
- **C5 — stateless knowledge stays out.** The catalog (schema
  declarations, availability, projection metadata) is immutable data
  consulted by cells, not state held by them. The capability snapshot
  is data produced by the attach sequence and read thereafter. Neither
  belongs inside a cell's mutable set.

What segmentation is *not*: it is not aactor-per-cell, not a thread per
cell, not message-passing between cells. The whole cell set is driven
synchronously by one loop in one thread. The win is ownership,
reviewability, testability, and per-cell bounding — not concurrency.

---

## 3. The cell inventory

Eight runtime-side cells, one consumer-side cell (carried from the
corpus unchanged in contract), plus the driver-layer state (outside the
cell discipline, itemized in the State Register §5).

### 3.1 The load-bearing nine, partitioned

The prior wave's nine operational contracts
([`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) §2,
carried through every control2 doc) land one per cell:

| # | contract | owning cell |
|---|---|---|
| 1 | permit transfer admission (counted across every queue transition) | `Admission` |
| 2 | no misrouting across a dropped mid-block consumer (reformed: route by FIFO, verify by number) | `ReplyLedger` |
| 3 | monotonic cancellation as a shared fact (`AtomicBool` survives a full inbox) | `CancelFlag` (slot-shared, §4.3) |
| 4 | terminal control records separate from data queues | `MailboxCore` terminal record |
| 5 | byte budgets, not just item budgets (pre-decode, pre-allocation) | `LineMeter` (reader) + `ReplyLedger` body accounting + `MailboxCore` budgets + `Outbound` byte budget |
| 6 | strict framing grammar (`ProtocolError`, never a row) | `Framer` |
| 7 | capability probe before any application operation | `SessionPhase` |
| 8 | output demand as a state machine (client-local view) | `OutputDemand` |
| 9 | only complete snapshots publish `Known` | `Projections` |

One contract, one cell. No contract spans two cells; no cell carries
two contracts. That is the segmentation thesis in a single table.

### 3.2 `Framer` — the line grammar

```rust
pub struct Framer { state: FramingState }
pub enum FramingState { OutsideBlock, InBlock { number: u64 } }

impl Framer {
    /// Classify one line. Structural parse of %begin/%end/%error headers
    /// (time, number, flags; wrong arity or non-numeric => ProtocolError).
    /// A %-prefixed line inside a block is body. Never allocates.
    pub fn classify<'a>(&mut self, line: &'a str)
        -> Result<Framed<'a>, ProtocolError>;
}

pub enum Framed<'a> {
    Begin { number: u64 },
    Body { line: &'a str },
    End { number: u64 },
    Err  { number: u64, message: &'a str },
    Notification(&'a str),   // raw; typed parse is the dispatcher's job
    Output { pane: PaneRef<'a>, chunk: &'a str },  // borrowed; hot path
    Exit(Option<&'a str>),
}
```

- **State:** 1 enum, 2 variants. **Fields:** 1. **Knob:** none.
- Owns contract 6 entirely: nested `%begin`, `%end` outside a block,
  malformed header, terminator-number mismatch — all `ProtocolError`
  from this cell and nowhere else.
- Differs from the current crate parser
  ([`parser.rs:80`](/src/control_mode/parser.rs)) in exactly two ways:
  it structurally parses the header (the crate prefix-matches and
  discards the number), and it classifies rather than dispatches —
  dispatch belongs to the coordinator. The existing typed notification
  parsing ([`notification.rs`](/src/control_mode/notification.rs)) is
  reused verbatim as a library the coordinator calls.
- **Falsifier:** F10/F11 (grammar), F12 (body-vs-notification
  boundary), F16 (number skip tolerated).

### 3.3 `ReplyLedger` — FIFO demux and per-request accounting

```rust
pub struct ReplyLedger { slots: VecDeque<Slot> }
pub struct Slot {
    pub id: SlotId,
    pub phase: SlotPhase,        // Queued | Dispatched | Streaming
    pub cancel: Arc<CancelFlag>, // shared with the mailbox handle (§4.3)
    pub body_kind: BodyKind,     // Rows | Raw | Empty — consulted at route time
    pub body_bytes: usize,       // pre-decode charging [credit:gpt56t]
    pub sink: SinkRef,           // mailbox id / management sink / discard
}
pub enum SlotPhase { Queued, Dispatched, Streaming }
```

- **State:** one bounded `VecDeque` (bounded by `Admission`, not by
  itself — the ledger refuses what admission refuses). **Knob:**
  `max_reply_body_bytes` (enforced here, pre-decode, per slot).
- Transition surface: `enqueue(slot)`, `dispatch(id)` (wire credit
  granted), `associate(number)` — called on `Begin`: the **head** owns
  the block; empty-pending-beyond-startup is `ProtocolError`;
  cancels flip `sink` to discard — `body(line)` — charges bytes,
  returns route-or-discard — `terminate(number)` — pops, verifies
  pairing, returns the terminal outcome.
- The number is recorded at `Begin` and verified at `End`; `last_number`
  is a diagnostic field here, never an invariant (T2's settlement,
  made structural: there is no map keyed by number to tempt anyone).
- Owns contract 2's reformed mechanism. The dissolved `Draining` state
  remains dissolved: a cancelled `Streaming` slot is just a slot whose
  sink says discard.
- **Falsifier:** F2/F4 (FIFO routing — the harness asserts *head
  position*, not just delivery), F5/F6 (cancel paths), F7 (`%error`
  frees only its slot), F8/F24 (body-byte charging, pre-decode).

### 3.4 `Admission` — the two permit pools

```rust
pub struct Admission {
    accepted_out: usize, wire_out: usize,
    max_accepted: NonZeroUsize, max_wire: NonZeroUsize,
}
```

- **State:** 4 counters. **Knobs:** `max_accepted` (default 32),
  `max_wire` (default 8) — design2's posture, now expressed as *this
  cell's* configuration rather than a global architecture commitment.
- Surface: `try_accept() -> Result<AcceptedPermit, Busy>`,
  `grant_wire() -> Option<WirePermit>`, `release_accepted()`,
  `release_wire()`.
- Release discipline is contract 1: accepted releases at terminal
  delivery *or* local retirement (cancel before dispatch); wire
  releases at the matching terminator or session death. Because the
  counters live in one cell with four methods, conservation
  (`admitted == accepted_out + released_accepted`, at all times) is a
  one-cell property test, not a whole-runtime audit.
- **T1 disposition (structural):** depth is two `NonZeroUsize` fields
  in one cell. The design2-vs-syn0 fight was about which *runtime* to
  ship; with segmentation there is one runtime and a knob. The replay
  matrix exercises depth ≥ 2 (F2) and depth-8 stress (F30) regardless
  of the shipped default, per ship-real-test-more discipline.
- **Falsifier:** F13 (Busy on saturation, no write emitted), plus the
  conservation property (§7, P1).

### 3.5 `SessionPhase` — lifecycle and the attach barrier

```rust
pub enum SessionPhase {
    Spawned,
    AwaitingStartupBegin,
    DrainingStartup { number: u64 },
    ProbingCapabilities { pending: ProbeStatus },
    Live { capabilities: Arc<CapabilitySnapshot> },
    Dead { cause: CloseCause, recoverable: Recoverability },
}
```

- **State:** 1 enum, 6 states. **Knob:** none (patience/timeouts are
  driver-layer, fed in as events).
- Owns contract 7: application submissions are refused (a typed
  `SubmitError::NotLive`) until `Live` — which requires the capability
  snapshot, which requires the probe's reply consumed through the
  ordinary ledger. The catalog's `available_at(snapshot)` intersection
  is computed once, at the `Live` transition, and stored *as data* in
  the phase (C5: the snapshot is data, not state — nothing mutates it).
- `Dead { recoverable }` keeps re-attach representable without
  implementing it (orientation §7.5).
- **Falsifier:** F19 (no app op before probe reply), F1 (startup
  baseline seeds `last_number`).

### 3.6 `OutputDemand` — the client-local output switch

```rust
pub enum OutputDemand {
    Disabled, Enabling, Enabled, Cancelling, Disabling,
}
```

- **State:** 1 enum, 5 states (m3's `Cancelling` adopted per design2
  §3.2.1). **Knob:** none; the toggle commands are issued by the
  coordinator on transition, per the catalog's `OutputControlPlan`.
- Owns contract 8 and its honesty rule: this is the *local view*. The
  multi-client probe (orientation §7.4) stays open; the cell's doc
  comment says so, and F18 records whatever the probe shows.
- **Falsifier:** F20 (single-client determinism), F23 (`Cancelling`
  reached and exited correctly).

### 3.7 `Subscriptions` — the watch routing table

```rust
pub struct Subscriptions { table: Vec<Sub> }
pub struct Sub {
    pub id: SubId,
    pub scope: Scope,        // Object(PaneId|WindowId|SessionId) | Global  (v1)
    pub sink: SinkRef,       // mailbox to route matching notifications to
}
```

- **State:** 1 bounded table. **Knob:** `max_subscriptions`.
- This is the cell that serves N1 (the namesake use case): `%output
  %5 …` matches `Scope::Object(Pane(5))` and routes to the watcher's
  mailbox; unmatched notifications go to the session's default event
  sink. Scope algebra is *data in this cell* — `Collection` remains
  deferred (orientation §7.3), and adding it later is a new `Scope`
  variant plus a match arm, touching nothing else.
- **Falsifier:** watch walkthrough replay (m3 §9's end-to-end trace,
  re-hosted): subscribe → flood `%output` → all chunks arrive at the
  subscriber, coalesced per mailbox policy, zero steady-state
  allocations (F31).

### 3.8 `Projections` — the honest object store

```rust
pub struct Projections { objects: HashMap<ObjectId, ObjectState<Row>> }
pub enum ObjectState<T> { Unknown, Known(T), Stale { last_known: Option<T> }, Gone }
```

- **State:** 1 bounded table (`max_tracked_objects`; LRU eviction to
  `Unknown` under pressure). **Knob:** that bound.
- Owns contract 9 and the two wave rules made mechanical: only a
  catalog-`Complete` snapshot publishes `Known` (the cell consults the
  catalog's `ProjectionCompleteness` — read-only, C5); a relevant
  event observed during a refresh fence taints to `Stale`
  (`OrderingEvidence` consulted the same way).
- **Falsifier:** F21 (completeness gate), F22 (fence tainting).

### 3.9 `MailboxCore<T>` — the consumer-side cell (carried, unchanged in contract)

The corpus's most-specified piece
([`design.m3.md`](design.m3.md) §3;
[`design-syn0.ds4f.md`](design-syn0.ds4f.md) §3.3) is already
right-sized — queue + terminal + cancel + notify behind one
`Arc<Mutex<…>>`, the only place in the system where the Notify seam
exists. This act adopts it verbatim and adds only the boundary rule:

- **B1 — quarantine.** No runtime-side cell knows notify, wakers,
  condvars, or consumer identity exist. The coordinator emits `Route*`
  actions addressed to a `SinkRef`; the *driver* resolves `SinkRef` to
  the typed `Arc<Mutex<MailboxCore<T>>>` and pushes. gpt56t's "second
  concurrency protocol" worry (T4's residue) is answered structurally:
  the concurrency protocol is quarantined in one cell plus one driver
  resolution step, and cannot leak into the runtime.
- **T4 disposition (structural):** the `Condvar` and `Waker` arms are
  MailboxCore-internal, so the arm *code* lands with the foundation
  slice while the *public* `MailboxStream` surface waits for the replay
  gate — design2's co-equality (the capability is never second-class)
  and gpt56t's sequencing (no premature public API) both hold, because
  they were only ever in conflict about a monolith's release plan.

### 3.10 Cell summary

| cell | states | fields | knobs | contract | falsifiers |
|---|---|---|---|---|---|
| `Framer` | 2 | 1 | — | 6 | F10-F12, F16 |
| `ReplyLedger` | 3/slot | 1 queue | body bytes | 2 | F2, F4-F8, F24 |
| `Admission` | — | 4 counters | depth ×2 | 1 | F13, P1 |
| `SessionPhase` | 6 | 1 | — | 7 | F1, F19 |
| `OutputDemand` | 5 | 1 | — | 8 | F20, F23 |
| `Subscriptions` | — | 1 table | max subs | (N1) | watch trace, F31 |
| `Projections` | 4/object | 1 table | max objects | 9 | F21, F22 |
| `MailboxCore<T>` | (queue) | 4 | items+bytes | 3, 4 | F17-F18, F26, F29 |

---

## 4. Composition: the coordinator and the driver

### 4.1 The coordinator

```rust
pub struct ControlCore {
    cells: Cells,   // the eight runtime-side cells; nothing else
}

pub struct Cells {
    framer: Framer,
    ledger: ReplyLedger,
    admission: Admission,
    phase: SessionPhase,
    output_demand: OutputDemand,
    subs: Subscriptions,
    projections: Projections,
}

impl ControlCore {
    /// One line from tmux. Returns borrowed actions for the driver.
    pub fn on_line<'a>(&mut self, line: &'a str)
        -> Result<Vec<Action<'a>>, ProtocolError>;

    /// One API message from a consumer (submit / cancel / toggle / subscribe).
    /// Send-path encoding allocates (low frequency, per design3 §7.1).
    pub fn on_api(&mut self, msg: ApiMsg)
        -> Result<Vec<Action<'static>>, SubmitError>;

    /// Writer feedback (WriterResult, transport_closed).
    pub fn on_writer(&mut self, result: WriterResult) -> Vec<Action<'static>>;
}

pub enum Action<'a> {
    Write(Bytes),                                        // -> OutboundQueue
    RouteRow   { slot: SlotId, line: &'a str },          // driver materializes
    RouteOutput{ sub: SubId, pane: PaneRef<'a>, chunk: &'a str },
    RouteEvent { sub: SubId, event: Notification },      // owned; low volume
    Terminal   { slot: SlotId, outcome: TerminalOutcome },
    Close(CloseCause),
    Diagnostic { line: &'a str },                        // F25: never dropped
}
```

The coordinator's `on_line` is a *pure orchestration* — classify
(Framer), associate/charge (Ledger), consult phase/subs, emit actions.
It owns no logic that any cell owns; it contains no state of its own
(C2). Its whole body is sequenced delegations. `on_api` is where
`SubmitSpec` becomes an encoded `Bytes` and a ledger slot; `NotLive`
refusals happen here, from `SessionPhase`.

The outbound queue is deliberately *not* a cell field: it is shared
state with the writer thread, so it lives at the driver layer with its
own lock (C3; §4.3).

### 4.2 The pipeline, end to end

```mermaid
flowchart LR
    subgraph RW["reader thread (I/O)"]
        RM["BytesMut reuse\n+ LineMeter\n(max_line_bytes pre-alloc)"]
    end
    subgraph CO["coordinator thread (single writer to all cells)"]
        F["Framer"] --> L["ReplyLedger"]
        L --> A["Admission"]
        PH["SessionPhase"] --> SUBS["Subscriptions"]
        L --> PR["Projections"]
        OD["OutputDemand"]
        CORE["ControlCore\n(owns cells; stateless)"]
    end
    subgraph WR["writer thread (I/O)"]
        OQ["OutboundQueue\n(bytes-bounded, own lock)"]
    end
    subgraph CS["consumer side"]
        MB["MailboxCore&lt;T&gt;\nqueue+terminal+cancel+notify"]
        H["MailboxHandle / Stream"]
    end
    tmux -->|stdout| RM -->|&amp;str lines, bounded inbox| CORE
    CORE -->|Action::Write| OQ -->|write_vectored| tmux
    CORE -->|borrowed Route* actions| BR["bridge\nslice_ref -&gt; Bytes"] --> MB --> H
    H -.->|api inbox: submit/cancel| CORE
    H -.->|CancelFlag AtomicBool| L
```

Receive path, step by step (zero copies per design3; the cells add
none):

1. Reader reads into reused `BytesMut`; `LineMeter` enforces
   `max_line_bytes` **before** allocation; complete lines cross a
   bounded inbox as `Bytes` (move).
2. Coordinator validates UTF-8 once (`from_utf8` → `&str` borrow),
   calls `on_line`.
3. Cells classify/associate/charge on the borrow; `on_line` returns
   `Action`s borrowing the same line.
4. The driver materializes: `RouteRow`/`RouteOutput` →
   `bytes.slice_ref(line)` (the one refcount bump), pushes to the
   resolved `MailboxCore` under its lock, calls `notify()` **while
   holding the lock** (the lost-wakeup invariant, F17), checks the
   slot's `CancelFlag` before pushing (F26's one-body-line guarantee).
5. Consumer `recv()` (condvar) or `poll_recv` (waker) takes ownership;
   `%output` octal decode is lazy, into a caller-supplied reuse buffer
   (design3 §6).

### 4.3 Cross-thread state (outside the cells, by design)

| state | sync primitive | writers | readers | bound |
|---|---|---|---|---|
| reader inbox | bounded channel | reader | coordinator | items+bytes (`reader_inbox`) |
| api inbox | bounded channel | consumer handles | coordinator | items |
| `OutboundQueue` | `Mutex` | coordinator (push) | writer (drain) | bytes (`outbound_bytes`) |
| `MailboxCore<T>` | `Mutex` per handle | driver (push/terminate) | consumer (recv/notify-install) | items+bytes (`MailboxLimits`) |
| `CancelFlag` (`AtomicBool` + state) | atomic | consumer drop | coordinator at route time | 1 per slot |
| child process handles | owned by driver | writer/reader | — | 1 |

This is the complete list of locks/atomics/channels in the system. The
cells contain **none** — that is C3, and it is what makes the whole
runtime testable single-threaded with no mocking of synchronization.

### 4.4 Lock discipline

glm52's discipline, restated per-owner: the coordinator thread is the
single mutator of every cell (no locks needed); the writer thread
touches only `OutboundQueue`'s lock; the driver's bridge step touches
only per-mailbox locks, held briefly around push+notify; consumers
touch their own mailbox lock and their own cancel flag. No lock is
ever held while calling into a cell. No cell method can block (it has
nothing to block on). Deadlock freedom is structural (the lock graph
is a star, not a cycle), which is what makes `max_wire > 1` safe
(design2 §1.4's package deal: depth and the decoupled writer ship
together, in C3).

---

## 5. The State Register

Every mutable field in the system, its owner, and its bound. This is
the artifact the segmentation mandate asks for: a total accounting,
so "right-sized" is auditable rather than asserted.

| # | state | owner | kind | mutated by | bound / knob |
|---|---|---|---|---|---|
| 1 | `FramingState` | `Framer` | cell | coordinator | 1 enum |
| 2 | `slots: VecDeque<Slot>` | `ReplyLedger` | cell | coordinator | `max_accepted` (via Admission) |
| 3 | per-slot `body_bytes` | `ReplyLedger` | cell | coordinator | `max_reply_body_bytes` |
| 4 | accepted/wire counters | `Admission` | cell | coordinator | `max_accepted`, `max_wire` |
| 5 | `SessionPhase` | `SessionPhase` | cell | coordinator | 1 enum |
| 6 | `CapabilitySnapshot` | stored in `Live` | data (immutable once set) | — | 1 |
| 7 | `OutputDemand` | `OutputDemand` | cell | coordinator | 1 enum |
| 8 | `table: Vec<Sub>` | `Subscriptions` | cell | coordinator | `max_subscriptions` |
| 9 | `objects: HashMap` | `Projections` | cell | coordinator | `max_tracked_objects` |
| 10 | outbound `Bytes` queue | `OutboundQueue` (driver layer) | mutex | coordinator/writer | `outbound_bytes` |
| 11 | queue + terminal + cancel + notify | `MailboxCore<T>` | mutex (per handle) | driver/consumers | `MailboxLimits` |
| 12 | `CancelFlag` | per slot | atomic | consumer drop | 1 |
| 13 | read `BytesMut` + line scan | reader driver | thread-local | reader | `read_buffer_capacity`, `max_line_bytes` |
| 14 | reader inbox | channel | channel | reader/coordinator | `reader_inbox` |
| 15 | api inbox | channel | channel | consumers/coordinator | items |
| 16 | child stdio handles | drivers | owned | — | 1 session |
| 17 | `last_number` (diagnostic) | `ReplyLedger` | cell field | coordinator | 1 |

Rows 1-9, 17: single-writer, lock-free, allocation-free on the receive
hot path. Rows 10-12: cross-thread, each with exactly one chosen
primitive. Rows 13-16: I/O layer, owned by threads, never seen by
cells. **Total hot-path locks touched per body line: one mailbox lock
(push+notify).** Total allocations per body line in steady state: zero
(design3's F31, preserved).

`SessionLimits` therefore decomposes as *per-cell configuration*:

```rust
pub struct SessionLimits {
    pub admission:  AdmissionLimits,   // max_accepted, max_wire
    pub ledger:     LedgerLimits,      // max_reply_body_bytes
    pub reader:     ReaderLimits,      // max_line_bytes, read_buffer_capacity, reader_inbox
    pub outbound:   OutboundLimits,    // outbound_bytes
    pub mailbox:    MailboxLimits,     // items + bytes per handle
    pub subs:       SubsLimits,        // max_subscriptions
    pub tracking:   TrackingLimits,    // max_tracked_objects
}
```

gpt56t's `SessionLimits` type discipline (NonZeroUsize where zero is
nonsense) carries into each sub-struct.

---

## 6. What each corpus tension looks like after segmentation

- **T1 (depth):** two counters in `Admission`. Ship 8/32 (design2's
  posture — the crate is named *interface-control*); the replay matrix
  proves depth ≥ 2 (F2) and depth-8-under-slow-stdin (F30) either way.
  Changing the posture later is a default change, not a redesign. The
  fight dissolves because the thing fought over stopped being
  architectural.
- **T4 (sync/async):** the arms are MailboxCore-internal; public
  surface exposure is a release-gate question, not a design fork. N4
  (the async-free daemon) is served by the condvar arm plus the
  documented `try_recv` poll pattern; N3 is served by the waker arm.
- **T7 (composition):** designed here.
- **T8 (purity):** `Action<'a>` is the only output vocabulary; replay
  records `on_line`/`on_api` inputs and action outputs, which is the
  whole observable behavior of the coordinator — bidirectional replay
  stays cheap to add later (write-path bugs reproduce by feeding
  recorded actions back).
- **N1 (watch):** `Subscriptions` + `OutputDemand` + borrowed
  `Output` + lazy decode + mailbox coalescing — no other cell
  involved; the watch path touches `Framer`, `Subscriptions`, and one
  mailbox lock. The hot path crosses three of seventeen register rows.
- **N5 (testability):** each cell has a micro-harness (§7); the
  integration replay matrix (F1-F30, carried) runs against
  `ControlCore` + a mock transport. Neither needs tmux.
- **N6 (bounds):** every register row has an owner and a bound; the
  Memory audit is row-by-row rather than global.

---

## 7. Falsification

### 7.1 The independence test (the segmentation's own falsifier)

**P0 (independence):** every cell constructs with defaults and passes
its micro-harness with no other cell present. A cell that cannot is
cut wrong — merge it or re-cut it. Run in CI as one test per cell.

**P1 (admission conservation):** for any interleaving of
submit/dispatch/terminal/cancel events generated by a property fuzzer,
`admitted - retired == accepted_out` and `dispatched - terminated ==
wire_out`, and no sequence reaches a state where a released permit was
never held. One cell, pure function of event history.

**P2 (coordinator statelessness):** a compile-time/review-time check —
`ControlCore` has exactly one field (`cells`), and no method assigns
to `self` except through a cell. (Enforced socially + a
`debug_assert`-style state-dump diff; see P3.)

**P3 (state register executability):** a `debug` mode dumps every
register row after every coordinator step. A replay trace plus its
state-dump sequence is snapshot-tested; any state appearing in a dump
that is not in the register (§5) fails the test. The register is
therefore *maintained by CI*, not by discipline.

**P4 (lock census):** a test builds the full stack and asserts the set
of synchronization primitives constructed is exactly §4.3's list (one
outbound mutex, N mailbox mutexes, N cancel atomics, two channels).
Detects "just one little extra lock" drift.

### 7.2 The carried matrix

F1-F30 from design2/design3 carry forward unchanged in substance; each
trace is additionally tagged with the cells it exercises, so the
matrix doubles as cell coverage:

| trace | cells exercised |
|---|---|
| F1-F4 (startup, depth-2 routing, long-then-short, pairing) | Framer, Ledger, Admission, Phase |
| F5-F8 (cancel paths, `%error`, body limit) | Ledger, Admission, CancelFlag |
| F9-F12 (grammar) | Framer, Ledger |
| F13 (Busy) | Admission |
| F14-F15 (close, oversized line) | all + LineMeter |
| F16 (number skip) | Framer, Ledger |
| F17-F18 (lost wakeup, terminal retention) | MailboxCore |
| F19 (attach barrier) | Phase, Ledger |
| F20, F23 (output demand) | OutputDemand |
| F21-F22 (projections) | Projections |
| F24-F26 (pre-decode charge, diagnostics, cancel liveness) | Ledger, driver bridge |
| F27-F28 (catalog round-trip, output flood) | catalog + Subscriptions + reader |
| F29-F30 (cross-boundary notify, depth-8 stress) | MailboxCore + all |
| F31-F35 (design3's buffer traces) | driver layer |

New traces specific to this act: P0-P4 above, and **F36 (watch-path
footprint):** under a `%output` flood with one subscription, per-line
work touches only Framer → Subscriptions → one mailbox lock (asserted
by the P3 state-dump showing no other cell's state changing, and by
P4's lock census under load).

---

## 8. Module layout and build order

### 8.1 Layout (gpt56t's organization, cell-per-file)

```
src/control_mode/
  protocol/
    framing.rs        # Framer, Framed<'a>, header grammar
    notification.rs   # existing typed notification parsing (moved, reused)
    output.rs         # OutputRef borrow helpers, lazy octal decode
  cells/
    ledger.rs         # ReplyLedger, Slot, SlotPhase
    admission.rs      # Admission, permits, limits
    phase.rs          # SessionPhase, CapabilitySnapshot (data), Recoverability
    output_demand.rs  # OutputDemand (5-state)
    subscriptions.rs  # Subscriptions, Scope
    projections.rs    # Projections, ObjectState
  core.rs             # ControlCore (coordinator), Action<'a>, ApiMsg
  mailbox.rs          # MailboxCore<T>, NotifyHandle, TerminalRecord, CancelFlag
  drivers/
    sync.rs           # reader/writer/coordinator threads, LineMeter, OutboundQueue, bridge
    replay.rs         # mock transport driving ControlCore from traces
  session.rs          # facade: attach/new/execute/submit; the migration shim
  catalog.rs          # stateless: SchemaCatalog facets, availability, plans
```

### 8.2 Build order — whole cells per slice

| slice | ships | cells landed | gate |
|---|---|---|---|
| **C1 — grammar** | `Framer` + reader `LineMeter`; replay harness v0 | Framer | F10-F12, F15, P0 |
| **C2 — ledger + admission** | `ReplyLedger`, `Admission`; `execute()` shim on a minimal management sink | + Ledger, Admission | F2, F4-F9, F13, F16, P1 |
| **C3 — full sync foundation** | `MailboxCore` (both notify arms), `OutboundQueue`, three-thread driver, `session.rs` facade | + MailboxCore, drivers | F1, F3, F14, F17-F18, F24-F26, F29-F31, P2-P4 |
| **C4 — attach** | `SessionPhase`, capability snapshot, `Live` gate | + Phase | F19, F27 |
| **C5 — the watch path** | `OutputDemand`, `Subscriptions`, output routing + coalescing | + OutputDemand, Subscriptions | F20, F23, F28, F36, watch walkthrough |
| **C6 — honest state** | `Projections` | + Projections | F21, F22 |
| **C7 — async public surface** | `MailboxStream<T>` (the arm code shipped in C3; exposure gated here) | — | replay gate green |
| **C8 — catalog facets + generation** | catalog fills from declarations; k2-7's 3-way split as mechanical refactor | — (stateless) | F27 round-trip |

C1-C3 ≈ the corpus's S1/F+A under the new shape; C4 ≈ S2/B; C5 ≈
S3/C; C6 ≈ S4/D; C8 ≈ S5/E. Public handle exposure still gated behind
the C3 replay gate (gpt56t's rule); the async *surface* specifically
waits for C7 so the public API never moves twice (T4's settlement).

---

## 9. What this act does not change

- The protocol facts ([`tmux-protocol.md`](tmux-protocol.md)) and every
  settlement listed in §0: FIFO+verify, dual permits, strict framing,
  attach chain, three-state cancel, MailboxCore contract, zero-copy
  Bytes strategy, `execute = submit + collect`, replay discipline.
- The deferral list with triggers (design2 §7): prediction (Q-1),
  `Collection` scope, reattach, `push_counted`, `Weak<RuntimeCore>`
  back-reference, bidirectional replay harness, multi-client
  output-demand probe, depth tuning beyond 8/32.
- The current public API's migration story: `ControlSession::execute`
  keeps its signature through C3; the facade absorbs the change.
- The catalog's status: stateless knowledge, one type with named
  facets, decomposition at C8.

---

## 10. Cross-references

- [`design3.glm52.md`](design3.glm52.md) — the buffer strategy this
  act preserves exactly; C4 (borrowed actions) is design3's §3 with the
  god-object removed. Its F31-F35 remain the driver-layer gates.
- [`design2.glm52.md`](design2.glm52.md) — the throughput posture
  (8/32, required writer, async co-equal) adopted as `Admission`'s
  defaults and C3's scope; its eleven recovered picks (§3.2) are
  distributed to their owning cells (`Cancelling` → OutputDemand;
  pre-decode charging → Ledger; diagnostics → Action; NonZeroUsize →
  per-cell limits).
- [`design-syn0.glm52.md`](design-syn0.glm52.md),
  [`design-syn0.ds4f.md`](design-syn0.ds4f.md) — the syntheses whose
  merged architecture this act re-hosts; the demux resolution (§3.1
  there) is `ReplyLedger`'s pairing rule here.
- [`design.m3.md`](design.m3.md) — the MailboxCore contract and
  CancelState carried verbatim into `mailbox.rs`; the watch walkthrough
  (§9 there) is C5's acceptance trace.
- [`design.gpt56t.md`](design.gpt56t.md) — dual permits (→
  `Admission`), attach chain (→ `SessionPhase`), module layout (→
  §8.1), replay discipline (→ §7.2), and the public-surface gate.
- [`design.ds4f.md`](design.ds4f.md) — FIFO+verify (→ `ReplyLedger`),
  the CoreAction vocabulary (→ `Action<'a>`), depth-as-knob (→
  `Admission`).
- [`design.k2-7.md`](design.k2-7.md) — `execute = submit + collect`
  (→ `session.rs`), SubmitError taxonomy, catalog decomposition target
  (→ C8).
- [`lay-of-the-land.md`](lay-of-the-land.md) — §7.1/§7.2 (topology,
  depth) receive structural dispositions in §6; §7.8's Notify shape is
  settled in `mailbox.rs`; §5's catalog philosophies stack as facets.
- [`tmux-protocol.md`](tmux-protocol.md) — the wire facts every cell
  boundary respects; §7's "two routing mechanisms, two framing states"
  is the Framer/Ledger split stated protocol-side.
- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs),
  [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current singleton-sink, blocking-execute implementation C1-C3
  replaces; [`notification.rs`](/src/control_mode/notification.rs) is
  reused as the typed parse library behind `Framed::Notification`.
