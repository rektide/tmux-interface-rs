---
type: Synthesis act (cross-review and re-integration)
title: "control2 design synthesis — the route through the five acts"
description: A synthesis of the five design acts in the control2 wave (glm52, gpt56t, ds4f, k2-7, m3). Resolves the wave's central technical disagreement — the reply demux key — in favor of FIFO order with the command number as a verification token (ds4f's epistemic argument, which the four HashMap-by-number designs either refute by prediction or fail to address). Adopts gpt56t's dual-permit model (Accepted + Wire) as the refinement of the single-permit pool, glm52's two sans-IO cores and zero-copy output path, k2-7's catalog-decomposition target, and gpt56t's module layout and replay matrix. Reconciles the depth-1-vs-8 split as ship-1-test-N. Ends with a per-act cross-comparison: strengths, notable features, weaknesses, and a characterization of where each act sits on the broad-vs-narrow scope axis.
resource: /.design/control2/design-syn.glm52.md
tags: [synthesis, control-mode, sans-io, command-number-demux, fifo, permits, catalog, mailbox, notify, build-order, cross-review]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-31T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-31
sources:
  - id: act-glm52
    resource: /.design/control2/design.glm52.md
    title: "control2 design — picking a route through the orientation's open seams"
    author: ai:glm-5-2
  - id: act-gpt56t
    resource: /.design/control2/design.gpt56t.md
    title: "Demux-first control runtime: a bounded, protocol-correct transport core"
    author: ai:gpt56t
  - id: act-ds4f
    resource: /.design/control2/design.ds4f.md
    title: "Runtime core — reply routing by order, command number as verification"
    author: ai:deepseek-v4-flash
  - id: act-k2-7
    resource: /.design/control2/design.k2-7.md
    title: "control2 act1 — sans-IO runtime + command-number demux"
    author: ai:kimi-k2.7-code
  - id: act-m3
    resource: /.design/control2/design.m3.md
    title: "The sans-IO, command-number-demux foundation"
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

# control2 design synthesis — the route through the five acts

## 0. What this synthesis is, and what the wave produced

The control2 wave asked five models to read the same two orientation
documents ([`lay-of-the-land.md`](lay-of-the-land.md),
[`tmux-protocol.md`](tmux-protocol.md)) and draft a **design act**: a
selection within the nine open seams the orientation deliberately left
open. The orientation's discipline was to *name* the seams without
*picking* within them; an act picks. A synthesis reviews the picks,
resolves the disagreements, and produces one vision of the best document.

The five acts span a scope axis:

| act | scope | posture |
|---|---|---|
| [`design.glm52.md`](design.glm52.md) | **broad** — picks all eleven seams | "the comprehensive target": two cores, Notify enum, catalog facets, consumer surface, build order, deferrals |
| [`design.gpt56t.md`](design.gpt56t.md) | **narrow** — transport/wire ledger only | "prove the transport beneath the existing sync API before adding the mailbox": explicitly defers MailboxCore and Notify |
| [`design.ds4f.md`](design.ds4f.md) | **narrow** — runtime core only | "the epistemically careful core": FIFO demux, number-as-verification; defers Notify, catalog shape, scope algebra |
| [`design.k2-7.md`](design.k2-7.md) | **broad** — picks all seams | "the complete spec": catalog decomposition, full driver pseudocode, migration steps, SubmitError taxonomy |
| [`design.m3.md`](design.m3.md) | **medium** — framing + mailbox split + Notify | "the Notify/mailbox specialist": four-arm Notify, MailboxCore contract, watch-scenario walkthrough |

This synthesis is written from the glm-5.2 point of view, but it is not a
defense of [`design.glm52.md`](design.glm52.md). Two of that act's picks
are reversed here (the demux key, the Notify arm count), both for reasons
another act argued better. The synthesis credits where the stronger
argument landed.

**Legend** (extends the orientation's and the acts'):

- `[src]`, `[probe]`, `[wave]`, `[open]` — as before.
- `[pick]` — this synthesis's selection within an open seam.
- `[syn]` — a reconciliation that subsumes two or more acts' picks.
- `[credit:act]` — names the act whose argument carried the pick.

---

## 1. Bottom line up front

1. **The wave converged on the substrate.** All five accept command-number
   demux, sans-IO, the catalog/runtime split, honest projections, and the
   load-bearing nine (contract 2 reformulated by mechanism). The
   positional-slot state machine, the capacity-1 writer inbox, the
   writer-ack race rules, the "don't free before `%begin`" rule, and
   `Draining` as a session-wide state are dissolved by every act. This is
   settled; §2 records it once so the synthesis doesn't relitigate it.

2. **The wave disagrees sharply on one technical question: the reply
   demux key.** Four acts route by a `HashMap`/`BTreeMap` keyed by command
   number (glm52, k2-7, m3 explicitly; gpt56t by predicted number). One
   act (ds4f) argues this is an error: the client does not know a
   command's number until tmux emits its `%begin`, so a number-keyed map
   *implicitly predicts* the number at submit, and prediction assumes
   diff = 1 — a property probed only single-client, and one the observed
   ~480 base suggests may be server-global. **ds4f is right.** The
   synthesis picks **FIFO order as the demux key, the command number as an
   intra-block verification token** (`[credit:ds4f]`). This assumes
   nothing beyond what the probe verified; prediction is a promotable
   refinement, not a v1 invariant. See §3.1.

3. **The depth-1-vs-8 split reconciles as ship-1-test-N.** Default 1
   (behaviorally equivalent to today; no backpressure policy needed in
   v1), but the replay matrix MUST exercise depth ≥ 2 — otherwise the
   demux machinery is never proven. gpt56t's depth-8 default is an
   unnecessary v1 commitment; its own proof matrix only needs 2. See §3.2.

4. **The broad/narrow scope split is a time-scale disagreement, not a
   substance disagreement.** gpt56t's discipline — "prove the transport
   before exposing a single public handle" — is the right build order.
   The broad acts (glm52, k2-7) are the *target* the first slice must not
   foreclose. The synthesis adopts gpt56t's slice-F-as-gate discipline
   while keeping the broad acts' target shape. See §3.3.

5. **The synthesized picks, in one table.**

| seam (`lay-of-the-land.md §`) | synthesis `[pick]` | credit |
|---|---|---|
| §7.1 worker topology | **two drivers** (reader + writer); reader is the single mutator of `RuntimeCore`; writer is a drain side-car | glm52, ds4f, k2-7 |
| §7.2 pipelining depth | **default 1; core demux-capable; replay matrix exercises depth ≥ 2** | ds4f (knob argument) + gpt56t (proof discipline) `[syn]` |
| §3 / demux key | **FIFO `VecDeque` head; command number is intra-block verification only** | ds4f |
| §7.3 subscription scope | **Object + Global in v1; `Collection` deferred** | glm52 |
| §7.4 output demand | **local `OutputDemand` SM, documented as local-view** | glm52 |
| §7.5 lifecycle / reattach | **type permits reattach; v1 does not implement** | glm52 |
| §7.6 schema generation | **defer (slice E)** | all |
| §7.7 migration | **`execute()` preserved as `submit + collect` shim** | k2-7, gpt56t |
| §7.8 Notify shape | **`Option<NotifyHandle>` where `NotifyHandle` is `enum { Condvar, Waker }`** | glm52 (Option) over m3 (None arm) `[syn]` |
| §7.9 command abstraction | **catalog is substrate; existing builders emit `Invocation` in v1** | glm52 |
| §5 catalog philosophy | **one catalog with named facets now; decomposition into 3 is slice E** | glm52 (now) + k2-7 (target) `[syn]` |
| §6 consumer surface | **neither canonical; both thin wrappers over the sans-IO mailbox core** | glm52, k2-7 |
| permits | **dual: `AcceptedPermit` (admission) + `WirePermit` (number/window)** | gpt56t |

---

## 2. Where all five acts converge (the settled substrate)

Recording this once so the synthesis doesn't carry it as a live question.

### 2.1 Command-number demux is accepted wholesale

Every act opens by adopting the protocol probe's two findings
([`tmux-protocol.md`](tmux-protocol.md) §2, §3): the command number is
real, monotonic, and present on `%begin`/`%end`/`%error`; and pipelining
is permitted. No act dissents. The disagreement is only about *how* to
use the number for routing (§3.1).

### 2.2 Sans-IO on both sides (4/5 design it; gpt56t defers the mailbox)

Four acts design two sans-IO cores: a runtime core (framing + routing +
permits + projections) and a mailbox core (per-handle queue + terminal +
cancel). gpt56t defers the mailbox core as a separate decision and ships
only the runtime core + a sync `execute` adapter. The synthesis adopts
the two-core shape (§4.2) but honors gpt56t's sequencing (§5).

### 2.3 What dissolves

Every act names the same dissolutions, carried forward from the
orientation's §3:

- the positional-slot state machine (`AwaitingWrite / AwaitingBegin /
  Streaming / Draining`);
- the capacity-1 writer inbox;
- the writer-acknowledgement-race rules;
- the "don't free a written query before `%begin`" rule;
- `Draining` as a session-wide state — its *intent* (no misrouting)
  survives by a mechanism the number enables (route by FIFO, verify by
  number; or, under prediction, route by number).

### 2.4 The load-bearing nine survive (contract 2 by new mechanism)

All five restate the nine and confirm: only contract 2 (`Draining`)
changes mechanism; the rest stand unchanged. ds4f's restatement (§9 of
[`design.ds4f.md`](design.ds4f.md)) is the cleanest table.

### 2.5 Attach is an ordinary command sequence with a probe barrier

Every act treats attach as the first ordinary request(s) whose replies
must be consumed before `Live`. gpt56t names the most detailed state
chain (`Spawned → AwaitingStartupBegin → DrainingStartup →
ProbingCapabilities → Live`); the synthesis adopts that chain (§4.6).

### 2.6 `execute()` is preserved

Four of five preserve `ControlSession::execute -> Reply` as a
compatibility/ergonomic path. k2-7 makes the reduction explicit:
`execute(cmd) = submit(cmd).collect()`. ds4f defers migration. The
synthesis adopts k2-7's reduction (§4.8).

### 2.7 Notify is an enum `{ Condvar, Waker }` (4/5; gpt56t defers)

Four acts pick an enum over a trait object or `Waker`-everywhere. The
disagreement is only the arm count (§3.5).

---

## 3. Where the acts diverge (the tensions)

### 3.1 The demux key: FIFO order vs number-keyed map vs predicted number `[the central tension]`

This is the most important technical disagreement of the wave, and the
synthesis resolves it decisively.

**The question.** When `%begin <t> <N> <f>` arrives, how does the runtime
know which pending request `N` belongs to?

**Three answers on the table:**

- **(A) Number-keyed map, number learned at `%begin`** (glm52, k2-7, m3).
  The runtime holds `HashMap<CommandNumber, InflightEntry>` or
  `BTreeMap<CommandNumber, …>`. On `%begin N`, look up `N`.
  `RuntimeCore::next_command_number` is "learned from the first `%begin`"
  (glm52 §4.2).
- **(B) Predicted number at submit** (gpt56t). The runtime assigns `S+1,
  S+2, …` after the startup block's `S`, inserts the ledger entry *before*
  writing, keyed by the predicted number. On `%begin N`, look up `N`.
- **(C) FIFO order, number as verification** (ds4f). The runtime holds a
  `VecDeque<PendingRequest>`. On `%begin N`, pop the head — that's the
  owner. `N` is recorded and checked at `%end`/`%error` (same `N`
  required), used for tracing, and asserted in replay; it is not the
  routing key.

**ds4f's argument that (A) is incoherent.** "A `HashMap` keyed by command
number cannot be the demux structure, because the client does not know a
command's number until tmux emits its `%begin`" (`[`design.ds4f.md`](design.ds4f.md) §1.2).
A demux key must be knowable at *submission* time — otherwise the entry
cannot be inserted before the reply arrives. So (A) is not actually "look
up by the observed number"; it is secretly (B): the number is predicted
at submit, inserted under the prediction, and the observed number is
checked to match. glm52, k2-7, and m3 do not acknowledge this — their
maps are keyed by a number that has no source until `%begin`, which means
the prediction is implicit and undefended.

**Is prediction safe?** Prediction (B) requires diff = 1 per command on
*this connection*. The probe ([`tmux-protocol.md`](tmux-protocol.md) §2)
verified diff = 1 for a single client on tmux 3.6. But the observed base
was ~480 on a fresh server, which "suggests the counter may be
server-global rather than per-connection" (`[`design.ds4f.md`](design.ds4f.md) §1.2).
[`tmux-protocol.md`](tmux-protocol.md) §2 calls the number "Global across
the control client" — meaning it does not reset per command type — but is
silent on whether a *second* control client shares the counter. **This is
`[probe-needed]` (README Q-1).** If a second client shares it, this
client's observed numbers skip where the other client's commands land,
and:

- (B) gpt56t kills the session: "a command number discontinuity is a
  `ProtocolError` and terminates the session" (§1). A false `ProtocolError`
  under multi-client contention.
- (A) glm52/k2-7/m3 either misroute silently (no verification) or, if
  they add verification, hit the same false-positive as (B).
- (C) ds4f is unaffected: FIFO routes by submission order, which W1+W4
  guarantee regardless of what the counter does.

**FIFO's protocol basis.** [`tmux-protocol.md`](tmux-protocol.md) §3 and
§6-guarantee-4 establish: replies arrive in submission order, and
server-side processing is serial per client. So the *k*-th `%begin` on
this connection belongs to the *k*-th outstanding submission — full stop,
no counter assumption. This is exactly what FIFO routes on.

**The synthesis resolution `[pick]` `[credit:ds4f]`.** Adopt (C): **FIFO
`VecDeque` head as the demux key; the command number is an intra-block
verification token (begin/end pairing), a tracing field, and a replay
assertion — never the routing key.** This:

- assumes nothing beyond what the probe verified;
- is robust to the multi-client counter question (works whether diff = 1
  or not);
- preserves the *point* of the command-number correction (explicit,
  verifiable routing that collapses the positional-slot machinery —
  ds4f §1.2: "the states collapse because the core holds a queue of
  pending requests rather than a singleton slot, which is true at any
  depth; the number then guards the queue");
- costs nothing — a `VecDeque` pop is cheaper than a `HashMap` lookup.

**Promotion path for prediction.** If a later probe proves the counter is
per-client (diff = 1 always holds under multi-client contention),
prediction can be promoted to a `%begin`-time invariant. That promotion
is additive (a stricter check), not a redesign. Until then, FIFO is
correct and prediction is a latent risk.

**What this means for the four number-keyed-map acts.** Their designs are
not wrong in the single-client case — they work, because there prediction
is safe. They are wrong in their *epistemics*: they route by a key whose
source they don't name, and two of them (glm52, m3) claim to "learn the
number from `%begin`" while keying a map that must be populated before
`%begin`. The fix is mechanical: replace the map with a `VecDeque`, keep
the rest of the design. k2-7's `HashMap<CommandNumber, Inflight>` becomes
`VecDeque<Inflight>`; m3's `BTreeMap<CommandNumber, InflightEntry>`
becomes `VecDeque<InflightEntry>`; glm52's `pending: HashMap<u64,
JobSlot>` becomes `VecDeque<JobSlot>`.

---

**A note on the intra-block verification.** ds4f frames the number as
useful for (a) `%begin`/`%end` pairing, (b) tracing, (c) replay. The
synthesis sharpens (a): within a single block, the number on `%begin N`
and `%end N` MUST match (a mismatch is a framing error,
[`tmux-protocol.md`](tmux-protocol.md) §2). This is an intra-block
integrity check; it does not require prediction (record `N` at `%begin`,
compare at `%end`). It is strictly stronger than what the positional
runtime could express (it threw `N` away). This is the honest scope of
the command number's routing role under FIFO: **verify, don't route.**

### 3.2 Default pipelining depth: 1 vs 8 vs deferred

| act | default depth | rationale |
|---|---|---|
| glm52, ds4f, k2-7 | **1** | behaviorally equivalent to today; no backpressure policy in v1; "promote when measured" |
| gpt56t | **8** | "a finite latency-hiding window large enough to exercise the real protocol mechanism" |
| m3 | **deferred** (`[open]`) | — |

**The reconciliation `[syn]`.** ds4f's strongest point: depth N is a
*pure knob* under FIFO + single-`InBlock` (the demux machinery doesn't
change with depth; it's one `usize` and one `Busy` boundary). So 1 vs 8
is a default, not a design fork. gpt56t's strongest point: shipping at
depth 1 means the replay tests can't exercise multi-inflight — the
correction's whole value is unproven.

**Both are right; the resolution is ship-1-test-N `[pick]`:**

- **public default = 1** (safety, equivalence to today, no backpressure
  policy needed);
- **the replay/proof matrix MUST exercise depth ≥ 2** (to prove the demux
  actually demuxes; see §6 traces R1, R5, the long-then-short trace).

gpt56t's depth-8 default is an unnecessary v1 commitment: its own proof
matrix (§ "Proof sequence") only needs depth 2 ("two pipelined typed
commands"). The latency-hiding benefit of 8 is real but unmeasured; it
promotes under the same "measure, then raise" discipline as everything
else.

### 3.3 Scope: broad target vs narrow foundation

The five acts span a scope axis (§0 table). gpt56t's framing is the
sharpest statement of the narrow position:

> The proposed two-sided sans-IO model is useful, but it is a separate
> decision from correct reply routing. A waker/condvar mailbox creates a
> second concurrency protocol with lost-wakeup and ownership obligations.
> It should not delay, or be hidden inside, the command-number
> correction. (`[`design.gpt56t.md`](design.gpt56t.md) "Assessment" §4)

This is a build-order argument, not a target argument. The broad acts
(glm52, k2-7) are the *target architecture*; the narrow acts (gpt56t,
ds4f) are the *first build slice*. **The synthesis treats them as
complementary `[syn]`:** adopt the broad acts' target shape (§4) but
gpt56t's sequencing discipline (§5: slice F gates everything; a public
handle is not exposed until slice F + A pass the replay matrix). gpt56t's
 sharpest operational consequence — "a public raw `Stream<String>` would
create a second API to retract; do not add it as a bridge" — is adopted
as a build-order rule.

### 3.4 The catalog: one type with facets vs three composing types vs deferred

| act | position |
|---|---|
| glm52 | **one `SchemaCatalog` with named facets per entry** (`ProjectionFacet`, etc.); "splitting forces a join at every lookup because every facet keys off the same operation/event identity" |
| k2-7 | **three catalogs** (`SchemaCatalog` + `CapabilityCatalog` + `ProjectionCatalog`) wrapped in a `ProtocolCatalog`; "addresses §5 directly: the catalog is no longer a single dumping ground" |
| gpt56t, ds4f, m3 | **defer** / treat the catalog as an external resolver |

**The reconciliation `[syn]`.** k2-7 is the only act to actually
decompose, and its decomposition is the right *target*: the orientation's
§5 named five kinds of catalog data (schema declarations, capability
probes, version availability, projection metadata, rule evidence) that
have distinct reasons for existing. But glm52's argument is
*operational*: every lookup keys off operation/event identity, so a split
is a join-at-every-call-site cost until (or unless) generation (slice E)
hides it.

**Resolution `[pick]`:** one catalog with named facets *now* (glm52's
shape), designed so k2-7's decomposition is a *mechanical* refactor at
slice E. The facet names ARE the future catalog boundaries:

```
SchemaCatalog (v1, one type)
  ├── operations: Vec<OperationEntry { id, invocation, reply, availability, projection }>
  ├── events:     Vec<EventEntry     { id, payload, scope, projection, ordering }>
  └── capability: CapabilitySnapshot   (sibling, not keyed per-op)

slice E refactor (mechanical):
  SchemaCatalog       = { operations.schema, events.payload }       (k2-7's SchemaCatalog)
  CapabilityCatalog   = { capability, per-op availability }         (k2-7's CapabilityCatalog)
  ProjectionCatalog   = { per-op projection, per-event projection, ordering } (k2-7's ProjectionCatalog)
```

Both acts win: glm52's one-lookup-now, k2-7's clean-separation-later. The
facet names are the contract that makes the refactor safe.

### 3.5 Notify shape: two-arm vs four-arm vs deferred

| act | Notify arms |
|---|---|
| glm52 | `enum NotifyHandle { Condvar, Waker }`, stored as `Option<NotifyHandle>` in the mailbox |
| k2-7 | `enum NotifyHandle { Condvar, Waker }` (Waker wrapped in `Arc<Mutex<Option<Waker>>>`) |
| m3 | `enum NotifyInner { Condvar, Waker, Either { condvar, waker }, None }` |
| ds4f, gpt56t | defer |

**Two sub-questions:** (a) do we need a `None` arm (no consumer
registered)? (b) do we need an `Either` arm (sync + async simultaneously)?

**(a) `None`:** m3 argues it's needed during attach/probe before the
user-facing handle exists. glm52 handles the same case with
`Option<NotifyHandle>` on the mailbox — the runtime's internal management
sink doesn't install a notify at all. **`Option<{Condvar, Waker}>` is
cleaner** than baking `None` into the enum: it composes with `Option`'s
standard toolchain, and it keeps the notify enum to its load-bearing two
arms. `[pick]` `[credit:glm52]`.

**(b) `Either`:** m3 includes it for "a sync consumer holding an async
handle, or an async wrapper over a sync handle," and then admits it "may
be over-engineering… the arm may be removable in a follow-up." The
synthesis agrees with m3's own doubt. The cross-boundary case is rare;
if it arises, construct a second `Notify`, or raise a typed error.
**Reject `Either` from v1** `[pick]`. The seam is shaped so adding it
later doesn't change the mailbox or runtime APIs (m3 §4.4 makes this
point, and it holds whether or not the arm exists yet).

**k2-7's `Arc<Mutex<Option<Waker>>>` wrapping:** this is heavier than
glm52/m3's bare `Waker`. A stored `Waker` is already clone-cheap and
thread-safe; wrapping it in `Arc<Mutex<Option<…>>>` adds a lock the
`Waker` doesn't need. **Prefer the bare `Waker`** (glm52, m3) `[pick]`.

### 3.6 Single permit vs dual permit (Accepted + Wire)

| act | permit model |
|---|---|
| glm52, ds4f, k2-7, m3 | **single permit pool** (one counter; released at block terminal) |
| gpt56t | **dual: `AcceptedPermit` (admission) + `WirePermit` (number/window)** |

gpt56t's split is the sharp refinement here. Two credits with different
release conditions:

| credit | held from | released at | bounds |
|---|---|---|---|
| `AcceptedPermit` | successful API admission | normal terminal, OR local retirement on cancel/overflow before reply completion | pending user work + live consumer state |
| `WirePermit` | command-number allocation / driver dispatch | matching `%end`/`%error`, or session death | ledger entries + discarded reply bodies |

The point: a dropped caller is retired from `pending` immediately
(`AcceptedPermit` released), but its ledger entry persists (`WirePermit`
held) until tmux's terminator — so dropped callers can't leak memory or
let reply bodies accumulate, yet they don't block unrelated commands. The
single-permit models fold both into one counter, which works but cannot
express "100 pending, 8 in flight" — a real shape for a bursty consumer
behind a bounded wire window.

**The synthesis adopts gpt56t's dual-permit model `[pick]` `[credit:gpt56t]`.**
It subsumes the single-permit model as the special case where the two
limits are equal; it is strictly more expressive; and it makes the
"dropped but still on the wire" lifecycle — which every act handles
awkwardly under a single permit — into a first-class, bounded state.

### 3.7 Minor tensions (resolved in passing)

- **`body_kind` in framing state (m3) vs in the inflight entry (everyone
  else).** m3 bakes `FramingState::InBlock { cmdnum, body_kind }` and
  admits it "ties the framing to the catalog's notion of body shape."
  Keep framing **pure** — `InBlock { command_number }` only; look up
  `body_kind`/`schema` from the inflight entry at the route site `[pick]`.
  This keeps the framing state machine minimal and protocol-faithful, at
  the cost of one `VecDeque` index per body line (negligible).

- **Zero-copy `%output` (glm52 only).** The namesake use case ("watch
  pane %5") IS the `%output` path, and it is high-volume. glm52's
  `OutputRef<'a>` borrows into the caller's line buffer and defers octal
  decode into a caller-supplied reuse buffer, making the steady-state
  output loop allocation-free. **Adopt this `[pick]` `[credit:glm52]`.**
  The current parser allocates a `PaneOutput { String, Vec<u8> }` per
  output line (`[`parser.rs`](/src/control_mode/parser.rs):144-154);
  glm52's borrowed outcome is the fix. The four acts that don't address
  this inherit the allocation cost on the hot path.

- **Module layout (gpt56t only).** gpt56t's
  `protocol/{framing,notification}.rs` + `runtime/{core,request,sync_driver}.rs`
  + `session.rs` facade is the cleanest organization. **Adopt it
  `[pick]` `[credit:gpt56t]`.**

- **Core emits `Write` as an event (ds4f, gpt56t, m3 converge) vs driver
  writes inline.** The core-returns-`Write` shape keeps the core pure and
  makes write-order observable for replay. **Adopt `[pick]`.**

---

## 4. The synthesized design

### 4.1 The demux model: FIFO + verification `[pick]` `[credit:ds4f]`

```
pending: VecDeque<PendingRequest>   // FIFO; length <= accepted permits
frame:   OutsideBlock | InBlock { number: CommandNumber }   // number recorded at %begin, verified at %end

on %begin <t> <N> <f> (OutsideBlock):
    if pending is empty (and not startup-attach):  ProtocolError
    pop pending head -> active owner
    enter InBlock { number: N }       // N recorded, NOT used to look up
    if N != expected_next_number:     // diagnostic only, NOT a correctness invariant
        trace!("number discontinuity: expected {}, got {}", expected, N)
    record last_number = N for tracing

on body line (InBlock):
    route to active owner's mailbox (or discard if owner cancelled)

on %end/%error <t> <N> <f> (InBlock { number }):
    if N != number: ProtocolError     // intra-block pairing check
    deliver terminal to owner's mailbox
    release WirePermit for this entry
    return to OutsideBlock
```

The number's roles, in priority order: (1) intra-block `%begin`/`%end`
pairing verification; (2) tracing/observability; (3) replay assertion.
Never (4) the routing key — that is FIFO position, guaranteed by W1+W4.

### 4.2 The two sans-IO cores

**`FramingCore`** — pure line grammar. The `InBlock` state carries the
command number (recorded, not used for lookup). Emits a small borrowed
outcome per line (`[credit:glm52]` for the borrowed-outcome shape and
zero-copy output):

```rust
[sketch]
pub enum FramingOutcome<'a> {
    Continue,
    Begin  { command_number: u64, flags: u64 },
    Body   { line: &'a str },                 // routed by FIFO ownership, not by number
    End    { command_number: u64 },           // must equal the InBlock number
    Error  { command_number: u64, message: &'a str },
    Notification(Notification),
    Output(OutputRef<'a>),                     // borrowed; zero-copy high-volume path
    Exit(Option<&'a str>),
}
```

**`RuntimeCore`** — owns `FramingCore`, the `VecDeque<PendingRequest>`,
the dual permit accounts, the projection store, `OutputDemand`. Sans-IO:
drivers feed lines/actions and take outbound writes.

```rust
[sketch]
pub struct RuntimeCore {
    framing: FramingCore,
    pending: VecDeque<PendingRequest>,        // FIFO demux (NOT a HashMap by number)
    accepted_budget: PermitAccount,           // admission credit (gpt56t)
    wire_budget: PermitAccount,               // window/number credit (gpt56t)
    outbound: VecDeque<Outbound>,             // drained by the writer driver
    projections: ProjectionStore,
    output_demand: OutputDemand,
    last_number: Option<u64>,                 // tracing only
    state: RuntimeState,                      // Spawned -> ... -> Live -> Dead
}
```

**`MailboxCore<T>`** — per-handle queue + terminal + cancel, shared
`Arc<Mutex<…>>` between runtime and consumer. Knows nothing about sync
vs async (`[credit:glm52, m3, k2-7]` for the shape):

```rust
[sketch]
pub struct MailboxCore<T> {
    queue: VecDeque<T>,
    bytes: usize,
    terminal: Option<Terminal<T>>,
    cancel: CancelState,                       // None | Requested | Acknowledged  [credit:m3]
    notify: Option<NotifyHandle>,              // Option over {Condvar, Waker}     [credit:glm52]
    limits: MailboxLimits,
}
```

### 4.3 The Notify seam: `Option<NotifyHandle>` over `enum { Condvar, Waker }` `[pick]`

```rust
[sketch]
pub enum NotifyHandle {
    Condvar(Arc<(Mutex<()>, Condvar)>),
    Waker(std::task::Waker),                   // bare Waker, no Arc<Mutex<Option<…>>>  [credit:glm52, m3 over k2-7]
}
// stored as Option<NotifyHandle> in MailboxCore — the None case handles
// attach/probe before a consumer handle exists                  [credit:glm52 over m3's None arm]
```

m3's `Either` arm is rejected as over-engineering (m3's own admission,
§4.4); the seam allows adding it later without API change.

**Lost-wakeup invariant (load-bearing, `[credit:glm52 §3.7]`):** every
push that transitions empty→nonempty (or appends to the terminal record)
MUST call `notify()` while holding the mailbox lock. Every `recv`/
`poll_next` that finds empty+nonterminal MUST install its `NotifyHandle`
then re-check the condition under the same lock before parking. The
"install then recheck" closes the race; it gets a dedicated stress-harness
replay test (§6 trace R9).

### 4.4 Permits: dual (Accepted + Wire) `[pick]` `[credit:gpt56t]`

```
submit(req):
    if accepted_budget == 0: return Busy
    if wire_budget == 0:     return Busy     (or queue in pending without wire credit)
    decrement accepted_budget
    append to pending
    assign wire credit when dispatched:
        decrement wire_budget
        emit Write(encoded)
    return Admitted

on %end/%error for the active entry:
    release wire_budget += 1
    (accepted_budget already released at terminal delivery, OR at local retirement on cancel)

on cancel before dispatch:
    remove from pending
    accepted_budget += 1
    (wire_budget never consumed — never dispatched)
```

This bounds pending user work and live consumer state (`accepted_budget`)
*independently* from ledger entries and discarded reply bodies
(`wire_budget`). The single-permit acts (glm52, ds4f, k2-7, m3) fold both
into one counter; the dual model subsumes that as the equal-limits
special case.

### 4.5 Cancellation: three-state, terminal retained `[pick]`

m3's `CancelState { None, Requested, Acknowledged }` is the cleanest
lifecycle:

- **`None → Requested`** on consumer `Drop` (sets `cancel_requested:
  AtomicBool` + calls `cancel(cmdnum)` on the core `[wave contract 3]`).
- **`Requested → Acknowledged`** when the runtime observes the cancel.
- Body lines for a `Requested`/`Acknowledged` entry are discarded on
  arrival (a branch on one bool — ds4f §4: "the entire drain path").
- The mailbox **retains its terminal record** so a late
  `terminal_outcome()` resolves after handle drop (`[credit:glm52 §6.2,
  ds4f §6]`).
- `WirePermit` released at block terminal; `AcceptedPermit` released at
  terminal delivery (or local retirement if cancelled before dispatch).

There is no "don't free a written query before `%begin`" rule. Under FIFO,
the queue head can be cancelled freely; the next `%begin` still maps to
it, its body is dropped, and only after its terminal does the next head
become active. Misrouting is structurally impossible because routing is
positional in the queue, not ownership-based (`[credit:ds4f §6]`).

### 4.6 Attach as a command-number barrier `[pick]` `[credit:gpt56t]`

gpt56t's state chain is the most detailed; adopt it:

```
Spawned
  -> AwaitingStartupBegin
  -> DrainingStartup(number = S)            // the startup block; records last_number = S
  -> ProbingCapabilities(number = S+1)      // one display-message -p "#{version}" query
  -> Live(next_submission = the ordinary FIFO queue, no prediction)
```

The startup block is an ordinary framed reply; it seeds `last_number`
(diagnostic). Application requests are not admitted until
`ProbingCapabilities` consumes its reply — so the catalog can truthfully
resolve `Unsupported` pre-write (`[wave contract 7]`). Any startup
framing error, startup `%error`, probe `%error`, EOF, or write failure
terminates attach; the session never exposes a submission-capable state
without a baseline and capability snapshot.

**Note on numbering:** the synthesis does NOT predict `S+1` for the
probe. The probe is the second thing submitted; under FIFO its reply is
the second block. The number on its `%begin` is recorded (diagnostic) and
verified at its `%end` (pairing). gpt56t's `S+1`/`S+2` notation is
descriptive of submission order, not a prediction invariant.

### 4.7 The catalog: one type with named facets now; decomposition at slice E `[pick]` `[syn:glm52 + k2-7]`

v1 (one type, facets):

```rust
[sketch]
pub struct SchemaCatalog {
    operations: Vec<OperationEntry>,
    events: Vec<EventEntry>,
    capability: CapabilitySnapshot,           // sibling, not keyed per-op
}

pub struct OperationEntry {
    pub id: OperationId,
    pub invocation: InvocationSpec,
    pub reply: ReplySpec,
    pub availability: VersionRange,
    pub projection: ProjectionFacet,          // completeness + effect
}

pub struct EventEntry {
    pub id: EventId,
    pub payload: PayloadSpec,
    pub scope: ScopeSpec,
    pub projection: ProjectionFacet,
    pub ordering: OrderingEvidence,
}
```

The facet names (`invocation`, `reply`, `availability`, `projection`,
`ordering`) ARE the boundaries of k2-7's `SchemaCatalog` /
`CapabilityCatalog` / `ProjectionCatalog` decomposition at slice E.
Designing them as named sub-structs now makes the slice-E split a
mechanical move, not a redesign.

### 4.8 The consumer surface: neither canonical `[pick]` `[credit:glm52, k2-7]`

The mailbox core is primary. Both consumer wrappers are equally thin
(`[credit:k2-7]` for the explicit reduction):

```rust
[sketch]
impl Session {
    pub fn execute<C: Command>(&self, cmd: C) -> Result<C::Reply, Error> {
        let handle = self.submit(cmd)?;       // submit + collect reduction [credit:k2-7]
        handle.collect()
    }
}
```

- `MailboxHandle<T>` owns the consumer side of `Arc<Mutex<MailboxCore<T>>>`
  plus its `NotifyHandle`. Exposes `recv()` (sync), `poll_next()` (async
  `Stream`), `try_recv()` (non-blocking, shared), `cancel()`.
- `execute_collect()` / `execute()` is a sync convenience over `recv()` to
  terminal.
- **Drop = cancel** (sets `cancel_requested`, notifies the runtime through
  the parallel seam; terminal observation survives drop).
- **Single-threaded multiplexing:** use the async wrapper with `select!`
  over multiple `Stream` handles (`[credit:glm52 §4.5]` — dissolves
  `SessionBus`). A daemon that refuses any async runtime can drive several
  sync handles with a manual `try_recv()` poll loop; document the pattern,
  do not build machinery for it.

**Build-order rule (`[credit:gpt56t]`):** do not expose a public
`MailboxHandle` or raw `Stream<String>` until slice F + A pass the replay
matrix. "A public raw `Stream<String>` would create a second API to
retract; do not add it as a bridge."

### 4.9 Module layout `[pick]` `[credit:gpt56t]`

```
src/control_mode/
  protocol/
    framing.rs       # FramingCore, FramingOutcome, header grammar
    notification.rs  # existing typed notification decoding (moved if useful)
  runtime/
    core.rs          # RuntimeCore, lifecycle, FIFO pending, dual permits
    request.rs       # PendingRequest, CancelState, delivery state
    mailbox.rs       # MailboxCore<T>, NotifyHandle, Terminal
    sync_driver.rs   # child process, bounded reader/writer, two-thread pump
  session.rs         # small compatibility facade: attach/new/execute/Drop
```

---

## 5. Build order

Restated under the synthesis's picks. The foundation slice (F) is the
gate; gpt56t's discipline that nothing in A–D is falsifiable until F
exists holds. A–D are the prior wave's contracts re-hosted on F; E is
unchanged.

| slice | proves | ships |
|---|---|---|
| **F — foundation** | the two sans-IO cores, `NotifyHandle`, the two drivers, lost-wakeup discipline, **FIFO demux + number verification** | `FramingCore`, `MailboxCore<T>`, `NotifyHandle`, sync reader/writer threads, one hard-coded op (`display-message`) |
| **A — framing + FIFO demux + dual permits + drain** | route by FIFO head; cancel-as-discard; free-at-submit; bounded ingress (items + bytes); dual permit accounting | `RuntimeCore` pending `VecDeque`, `Accepted`/`WirePermit` accounts, `MailboxLimits`, strict-framing `ProtocolError` path; **migration shim** so `execute()` works on the new core |
| **B — capability probe at attach** | `Spawned → AwaitingStartupBegin → DrainingStartup → ProbingCapabilities → Live`; catalog refuses work it declares `Unsupported` | `CapabilitySnapshot`, the attach command sequence, `Live` gate |
| **C — output demand + output gap** | `OutputDemand` SM; `%output`/`%extended-output`/`%pause`/`%continue` routing; `OutputGap` terminal; coalescing default; zero-copy `OutputRef` | `OutputDemand`, the local-view honesty docs |
| **D — projection evidence** | `ObjectState<T>` with `Complete`/`Partial`; refresh-fence tainting to `Stale`; the projection store; `OrderingEvidence` enforced | `ProjectionStore`, `ProjectionFacet`, "only Complete publishes Known" rule |
| **E — schema generation + catalog decomposition** `[defer]` | one declaration → typed struct + format + decoder + projection + availability; k2-7's 3-catalog split | the generator; the mechanical facet→catalog refactor |

**Slice F is the gate.** F's own falsification is the lost-wakeup replay
test (R9) and the FIFO demux routing test (R1, R5: free-at-submit,
reply-by-FIFO-head). The migration shim (§4.8) lands with A.

**Public handle exposure gate:** no public `MailboxHandle` or `Stream`
until F + A pass. `execute()` (the shim) is the only public surface in
the F+A window `[credit:gpt56t]`.

---

## 6. Falsification: the replay matrix

Merged and deduped from all five acts' trace tables. The traces marked
**(F/A gate)** must pass before slice B begins.

| # | trace | asserts | source |
|---|---|---|---|
| R1 | submit A, B (depth 2); feed A's block then B's | A's body → A's mailbox; B's → B's; two `Write`s in submission order; replies route by **FIFO head, not by number** | ds4f, gpt56t |
| R2 | feed `%begin <t> <N> <f>` then `%end <t> <M> <f>` (N≠M) | `ProtocolError` (intra-block number mismatch) | ds4f R2 |
| R3 | feed `%end` outside any block | `ProtocolError` | ds4f, gpt56t |
| R4 | feed `%begin` while `InBlock` | `ProtocolError` | ds4f R4, gpt56t |
| R5 | submit A, B (depth 2); cancel A; feed A's block then B's | A's body discarded; A gets `Terminal`; B's rows → B's mailbox; A's `WirePermit` freed only at A's terminator; A's `AcceptedPermit` freed at cancel | ds4f R5, gpt56t, glm52 |
| R6 | feed `%begin` with empty `pending` (beyond startup) | `ProtocolError` | ds4f R6 |
| R7 | startup attach request; feed its block; assert `last_number` set | attach block routed to management sink; baseline observable; `Live` exposes next submission | ds4f R7, gpt56t |
| R8 | feed `%exit` mid-block | `SessionClosed` delivered to every pending mailbox | ds4f R8 |
| R9 | **lost-wakeup:** consumer calls `recv()`, runtime pushes between empty-check and notify-install | "install-then-recheck" wakes anyway; no push ever missed — under adversarial scheduling | glm52, m3 |
| R10 | fill `accepted_budget`; submit | `SubmitError::Busy`; no `Write` emitted; `wire_budget` untouched | ds4f R10, gpt56t |
| R11 | long reply then short reply: B written while A's body open | A's entire block completes before B begins; both replies correctly owned | gpt56t |
| R12 | cancelled first reply (after `%begin`): A is `Discard` after write; B written and later delivered | A's rows never reach B; A's terminator frees only A's wire credit | gpt56t |
| R13 | pending cancellation: cancelled request with no assigned wire credit | never written; releases acceptance credit only | gpt56t |
| R14 | reply-body limit exceeded: reply > `max_reply_body_bytes` | becomes `Discard`; reports `ResponseTooLarge`; holds only wire credit until terminator | gpt56t |
| R15 | `%error … N …` terminates only entry N | frees N's credits; other entries unaffected | gpt56t |
| R16 | oversized line | capped scanning fails before allocating > max; closes session | gpt56t, `[wave contract 5]` |
| R17 | writer failure (before or during write) | closes session; terminalizes every ledger entry exactly once | gpt56t |
| R18 | `%output` with second client toggling its flag `[probe-needed]` | record what this client observes; the contract is *honest about whatever that is* | glm52 §3.4 |

**(F/A gate):** R1, R2, R5, R6, R9, R10. R1 and R5 are the ones the prior
positional runtime could not express: R1 because the number was thrown
away, R5 because `Draining` existed to hide the routing problem. R2/R3/R4
are the strict-framing grammar (contract 6). R9 is the lost-wakeup
invariant. R10 is the permit boundary.

**The replay driver must assert FIFO head position on routing, not only
decoded reply values** (`[credit:ds4f]`): otherwise a test can pass while
the queue head and the delivered mailbox have diverged. Concretely: R1
must assert that the *first* `%begin` pops the *first* `pending` entry,
not that "A's reply went somewhere." The FIFO mechanism is the thing
being proven; the assertion must match.

---

## 7. What this synthesis defers (`[defer]`, with triggers)

1. **Pipelining depth > 1 as a default.** *Trigger:* a measured consumer
   whose round-trip latency or cancellation responsiveness dominates. The
   knob exists; the proof matrix already exercises depth 2.
2. **Number prediction (diff = 1 as a `%begin`-time invariant).** *Trigger:*
   a probe proving the counter is per-client under multi-client
   contention (README Q-1). Until then, FIFO + verification.
3. **`Collection` subscription scope.** *Trigger:* a concrete consumer
   needing cross-pane-in-window scope where `Global` + client filter is
   measurably too lossy/late.
4. **Reattach.** *Trigger:* probe shows tmux preserves useful server
   state across control-client crash **and** we accept best-effort
   reattach with no correlation to the dead client's in-flight request.
5. **Schema generation + catalog decomposition (slice E).** *Trigger:* the
   facet surface (§4.7) is settled; hand-written builders' maintenance
   cost starts dominating.
6. **Write-side / bidirectional replay.** *Trigger:* a write-path bug
   read-side replay can't reproduce. v1 ships read-side replay only.
7. **Notify `Either` arm.** *Trigger:* a real cross-boundary consumer
   (sync + async on one mailbox) that can't be served by a second
   `Notify` or a typed error.

---

## 8. Cross-comparison of the five acts

### 8.1 [`design.glm52.md`](design.glm52.md) — the comprehensive target

**Characterization:** the broadest act. Picks within all eleven seams,
produces interface sketches for every component, and is the only act to
name a build order that includes a new foundation slice (F) the
reframing creates. Its instinct — "an act selects within the open seams"
— is the wave's discipline at its cleanest.

**Strengths:**

- **Zero-copy `OutputRef<'a>`** for the high-volume `%output` path. The
  namesake use case IS this path; the other four acts inherit the current
  parser's per-line allocation. This is the act's most original
  contribution and the synthesis adopts it.
- **Lock discipline:** reader driver is the single mutator of
  `RuntimeCore`; writer is a drain side-car. This keeps the runtime core
  free of internal locking while keeping read/write I/O on separate
  threads. The cleanest concurrency statement in the wave.
- **Slice F as gate.** Correctly identifies that the sans-IO reframing
  creates new substrate (the two cores + Notify) that didn't exist in the
  prior wave's A–E, and that A–D are contracts *on top of* F.
- **The 2×2 driver matrix** (sync/async runtime × sync/async consumer)
  and the observation that crossing works in both directions because
  `Waker` is runtime-agnostic — the clearest explanation of why the
  Notify seam is the keystone.

**Weaknesses:**

- **The demux key is wrong.** `pending: HashMap<u64, JobSlot>` keyed by
  command number, with `next_command_number` "learned from the first
  `%begin`" — ds4f's epistemic point applies: the map must be populated
  before `%begin`, so the number is predicted implicitly and undefended.
  The synthesis reverses this to FIFO.
- **`Option<NotifyHandle>` is right but the act doesn't address the
  `None` case** as clearly as m3 does (m3's `None` arm names the
  attach/probe window). The synthesis credits glm52 for the Option shape
  but m3 for identifying the case.

**Notable:** the `[defer]` list with named promotion triggers (§6) is the
discipline the whole wave should adopt; k2-7 and m3 have similar lists,
glm52's triggers are the most concrete.

### 8.2 [`design.gpt56t.md`](design.gpt56t.md) — the disciplined transport foundation

**Characterization:** the narrowest act, and the most operationally
disciplined. Explicitly a "transport act, not the whole redesign." Its
thesis: prove the wire ledger beneath the existing sync API *before*
adding the mailbox/Notify/projection surfaces, because coupling them
hides transport risk behind consumer-surface risk.

**Strengths:**

- **Dual-permit model (`AcceptedPermit` + `WirePermit`).** The wave's
  sharpest refinement. Every other act folds both into one counter;
  gpt56t shows that pending user work and wire-window entries have
  different release conditions and bounding them independently is
  strictly more expressive. The synthesis adopts this wholesale.
- **"One outgoing action = one reply-producing tmux command."** The
  correctness boundary that excludes `execute_raw` and compound commands
  from the same transport. This is a real boundary, not a missing
  convenience — and the other acts don't name it.
- **Attach as the most detailed state chain** (`Spawned →
  AwaitingStartupBegin → DrainingStartup → ProbingCapabilities → Live`).
  Every other act hand-waves the startup-block-to-Live transition;
  gpt56t's chain is the one the synthesis adopts.
- **Module layout** (`protocol/` + `runtime/` + `session.rs` facade).
  The cleanest organization by responsibility.
- **The replay proof table (13 traces)** is the most detailed
  falsification matrix in the wave. The synthesis merges it with the
  others (§6).
- **"Do not expose a public handle until the core passes replay."** The
  build-order rule that protects against retracting a premature API.

**Weaknesses:**

- **Predicts command numbers (`S+1, S+2, …`).** This is the explicit
  form of what the HashMap-by-number acts do implicitly. Under unprobed
  multi-client counter sharing, a discontinuity is a false
  `ProtocolError` that kills the session. ds4f's FIFO design is robust
  to this; gpt56t's is not. The synthesis keeps gpt56t's state chain but
  drops the prediction invariant.
- **Default depth 8 is an unnecessary v1 commitment.** The act's own
  proof matrix only needs depth 2. Ship-1-test-N reconciles the
  disagreement.
- **Defers MailboxCore and Notify entirely.** This is defensible as a
  build-order choice (and the synthesis honors it as sequencing), but as
  a *target* it leaves the consumer surface unspecified. The broad acts
  fill that gap.

**Notable:** the "Assessment" section's five-point enumeration of what
the references change is the best short statement of *why* the wave
exists. The "Consequences" closing — "it removes the central false
invariant from the current transport: that the next `%begin` must belong
to the one locally installed sink" — is the wave's thesis sentence.

### 8.3 [`design.ds4f.md`](design.ds4f.md) — the epistemically careful core

**Characterization:** the narrowest *substantive* act. Designs only the
runtime core, defers everything else — and in doing so, identifies the
wave's central error (the HashMap-by-number demux) and supplies the
correction (FIFO + verification). This is the single most important act
in the wave, because it changes the synthesis's demux pick from all four
others.

**Strengths:**

- **The FIFO argument (§1.2).** The wave's most important contribution.
  "A `HashMap` keyed by command number cannot be the demux structure,
  because the client does not know a command's number until tmux emits
  its `%begin`." This single observation reverses four acts' routing
  design. The synthesis adopts ds4f's FIFO demux as its central pick.
- **Identifies the multi-client counter question as `[probe-needed]`.**
  The observed ~480 base "suggests the counter may be server-global
  rather than per-connection." No other act names this risk. The design
  is robust either way (FIFO); prediction is not.
- **`CoreEvent` design** (`Write`, `Row`, `Terminal`, `Notification`,
  `SessionClosed`). The cleanest runtime-core output type. `Write` as a
  returned event makes the core pure and write-order replay-observable;
  `Notification` is opaque (the frame core routes only by "outside any
  block," deferring scope-routing to the subscription table).
- **"Depth N is a pure knob."** The cleanest argument for why 1-vs-8 is
  a default, not a design fork — because FIFO + single-`InBlock` is
  depth-invariant.
- **"The `Draining` state does not exist here"** (§4) — the clearest
  statement that FIFO + number-pairing is a *strictly stronger*
  guarantee than slot retention. "It detects the misrouting class even
  if order ever broke."
- **The replay matrix asserts FIFO head position**, not just decoded
  reply values. This is the testing-discipline corollary of the FIFO
  argument, and the synthesis adopts it as a rule (§6).

**Weaknesses:**

- **Defers the Notify shape, the catalog question, the subscription
  scope algebra, the consumer mailbox shape, migration, reattach, and
  the output-demand probe.** Each deferral is principled ("the control2
  discipline is narrow acts"), but the cumulative effect is that ds4f
  alone is not enough to build from — it needs a broad act (glm52 or
  k2-7) to fill the surfaces it leaves open.
- **`Write(Vec<u8>)` allocation per command.** ds4f acknowledges this
  (§12): "it adds a `Vec<u8>` allocation per command" and takes the pure
  route because "it costs nothing until measured." Defensible, but the
  high-volume path is `%output` (a notification, not a command), so the
  per-command allocation is on the low-frequency path — the concern is
  minor.

**Notable:** the "What I am unsure of" section (§12) is the most honest
uncertainty accounting in the wave, and directly produces the
synthesis's number-prediction deferral. The "multi-client counter
question" is the `[probe-needed]` item most likely to change the design
post-v1.

### 8.4 [`design.k2-7.md`](design.k2-7.md) — the complete spec

**Characterization:** the broadest act alongside glm52. Six explicit
selections, full state machines, sync and async driver pseudocode, a
migration path, and a SubmitError taxonomy. The most "implementation-
ready" document in the wave.

**Strengths:**

- **Catalog decomposition into three types** (`SchemaCatalog` +
  `CapabilityCatalog` + `ProjectionCatalog` in a `ProtocolCatalog`
  wrapper). The only act to actually address orientation §5 by splitting
  the catalog. The synthesis adopts this as the slice-E target and keeps
  glm52's facets as the pre-decomposition shape, with the facet names as
  the future boundaries.
- **The `execute = submit + collect` reduction** (§7.2). The most
  explicit statement of how the existing sync surface maps to the new
  streaming primitive. Two lines of code; the whole migration story.
- **Full sync and async driver pseudocode.** The two-thread sync driver
  (§8.1) and the `select!` async driver (§8.2) are the most concrete
  driver designs in the wave.
- **`SubmitError` taxonomy** (`SessionClosed`, `PipelineFull`,
  `UnsupportedByCapabilities`, `Serialization`). The only act to
  enumerate the submit-failure mode.
- **Migration steps** (§10): keep `ControlSession`, introduce
  `runtime::{RuntimeCore, Session, MailboxHandle}`, deprecate, remove.
  Concrete and ordered.

**Weaknesses:**

- **`HashMap<CommandNumber, Inflight>` keyed by number.** ds4f's
  epistemic point applies directly; k2-7 does not address it. The
  synthesis reverses this to a `VecDeque`.
- **`NotifyHandle::Waker(Arc<Mutex<Option<Waker>>>)`** — heavier than
  the bare `Waker` glm52 and m3 use. A stored `Waker` is already
  clone-cheap; the `Arc<Mutex<Option<…>>>` adds a lock the `Waker`
  doesn't need.
- **Does not engage with the FIFO-vs-prediction tension at all.** The
  act treats command-number demux as settled ("the parser stops
  discarding the command number and the runtime routes each `%end`/
  `%error` to the handle that owns its number") without examining
  *how* the handle is associated with a number before the number is
  observed. This is exactly the gap ds4f identifies.
- **Does not address the multi-client counter question.** Under
  ds4f's analysis, this is the `[probe-needed]` item that breaks
  prediction; k2-7 doesn't name it.

**Notable:** the "Open questions for cross-review" section (§12) is the
most useful follow-up list in the wave — particularly "should the
projection store be in the runtime core or a separate service?" (the
synthesis keeps it in the core, but the question is well-posed).

### 8.5 [`design.m3.md`](design.m3.md) — the Notify/mailbox specialist

**Characterization:** a medium-scope act that resolves exactly three
seams (§3 framing, §4 runtime/mailbox split, §7.8 Notify) and defers the
rest by name. The deepest treatment of the Notify seam and the
MailboxCore contract in the wave.

**Strengths:**

- **The MailboxCore contract is the most fully specified.** The
  `push`/`terminate`/`try_recv`/`recv`/`poll_recv`/`request_cancel`/
  `terminal_outcome`/`install_notify` surface (§3.1) is the clearest
  statement of what the consumer-side core does. The "what MailboxCore
  is NOT" section (§3.2 — not mpsc, not Stream, not VecDeque) is
  clarifying in a way no other act attempts.
- **`CancelState { None, Requested, Acknowledged }`** — the cleanest
  three-state cancellation lifecycle. The synthesis adopts it.
- **`TerminalRecord` with `tail` capture** for diagnostics on
  `MalformedTrailer`. A small real refinement; the other acts' terminal
  records lose the last body bytes.
- **The watch-scenario end-to-end walkthrough (§9).** The only act to
  trace the namesake use case ("watch pane %5") through its architecture
  step by step, proving the design serves the forcing function without a
  special-case path.
- **The honest-uncertainties section (§12).** Five named rough edges
  (the `Either` arm, the `Arc<Mutex<…>>` choice, `body_kind` in framing
  state, the `ToRuntime` placeholder, the body-budget-on-`Row(T)`
  problem). Each is the kind of thing a follow-up act should sharpen.

**Weaknesses:**

- **`BTreeMap<CommandNumber, InflightEntry>` keyed by number.** ds4f's
  epistemic point applies; the synthesis reverses to a `VecDeque`.
- **The `Either` arm of `NotifyInner`.** m3 includes it for the
  cross-boundary case and then admits it "may be over-engineering." The
  synthesis agrees with m3's doubt and rejects it from v1.
- **`body_kind` baked into `FramingState::InBlock { cmdnum, body_kind }`.**
  m3 acknowledges this "ties the framing to the catalog's notion of body
  shape." The synthesis keeps framing pure (`InBlock { command_number }`)
  and looks up `body_kind` from the inflight entry.
- **The `ToRuntime` route is a placeholder** for the attach/probe phase.
  m3 says "the attach act will replace it with a typed intake." This is
  honest about scope but leaves a seam that gpt56t's attach design fills
  more concretely.

**Notable:** the 8-step build order (§11) is the most granular in the
wave, and the observation that each step is "independently mergeable and
independently falsifiable" is the right discipline. The body-budget-on-
`Row(T)` problem (§12) is a real rough edge every act with a byte budget
inherits.

### 8.6 Characterization table

| act | scope | strongest contribution | weakest link | synthesis credits |
|---|---|---|---|---|
| **glm52** | broad (all seams) | zero-copy `OutputRef`; lock discipline; slice F; 2×2 driver matrix | HashMap-by-number demux (reversed) | output path, lock discipline, slice F, Option<NotifyHandle>, facet shape, consumer surface |
| **gpt56t** | narrow (transport) | dual-permit model; attach state chain; module layout; replay matrix; "one action = one command" | number prediction (reversed); depth-8 default (reconciled) | dual permits, attach chain, module layout, replay matrix, build-order rule, correctness boundary |
| **ds4f** | narrow (runtime core) | **FIFO demux argument; multi-client counter risk; CoreEvent; "Draining dissolves"** | defers every surface (needs a broad act to build from) | **demux model, number-as-verification, CoreEvent, depth-as-knob, replay-asserts-FIFO** |
| **k2-7** | broad (all seams) | catalog decomposition; `execute = submit + collect`; driver pseudocode; SubmitError taxonomy | HashMap-by-number; heavy Waker wrap; doesn't engage FIFO tension | catalog-decomposition target, execute reduction, driver pseudocode, SubmitError, migration steps |
| **m3** | medium (Notify + mailbox) | MailboxCore contract; CancelState 3-value; watch walkthrough; honest uncertainties | BTreeMap-by-number; Either arm; body_kind in framing | CancelState, TerminalRecord.tail, watch walkthrough, "MailboxCore is NOT", None-case identification |

---

## 9. The synthesis's one-line summary

> The five acts agree on the substrate (command-number demux, sans-IO,
> catalog/runtime split, honest projections) and disagree on one
> technical question (the demux key) that ds4f resolves correctly: FIFO
> order routes, the command number verifies. Around that, gpt56t's
> dual-permit model and attach chain, glm52's zero-copy output and lock
> discipline, k2-7's catalog decomposition and execute-reduction, and
> m3's MailboxCore contract and CancelState compose into a foundation
> (slice F) that gates everything the prior wave's contracts (A–D)
> require, with generation (E) last. Ship depth 1; test depth ≥ 2. Don't
> predict numbers. Don't expose a public handle until replay passes.

---

## 10. References

Orientation (this wave):

- [`lay-of-the-land.md`](lay-of-the-land.md) — the map of open seams.
- [`tmux-protocol.md`](tmux-protocol.md) — the wire facts.

The five acts under synthesis:

- [`design.glm52.md`](design.glm52.md) — the comprehensive target.
- [`design.gpt56t.md`](design.gpt56t.md) — the disciplined transport
  foundation.
- [`design.ds4f.md`](design.ds4f.md) — the epistemically careful core.
- [`design.k2-7.md`](design.k2-7.md) — the complete spec.
- [`design.m3.md`](design.m3.md) — the Notify/mailbox specialist.

Canonical prior wave (load-bearing):

- [`/.design/command/stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md)
  — catalog/runtime split, honest projections.
- [`/.design/command/stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md)
  — the load-bearing nine, catalog side, minimum slice.
- [`/.design/command/stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md)
  — cross-cutting fills.

Current crate grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current sans-IO line dispatcher; singleton sink, throws away the number
  at `:80`.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current sync transport; one in-flight slot, blocking `execute`,
  unbounded channel.
- [`/src/control_mode/notification.rs`](/src/control_mode/notification.rs)
  — the typed notification surface + interest mask.

Empirical basis:

- [`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) — the
  probe scripts and their README.
