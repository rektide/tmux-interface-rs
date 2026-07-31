---
type: Orientation document
title: "Lay of the land — where the control-mode design stands, and what is open"
description: A non-prescriptive review of the control-mode design work to date. Surfaces what the .design/command/ wave established worth keeping, what it got wrong (now empirically corrected by the protocol probe), and the opportunities that reshape the design space — chiefly sans-IO on both the runtime and consumer sides, and command-number-based reply demux. Written as a map of the territory, not a route through it: it names the open seams without selecting within them, so future waves can pick directions explicitly rather than inherit them by default.
resource: /.design/control2/lay-of-the-land.md
tags: [orientation, control-mode, sans-io, pipelining, catalog, runtime, consumer-surface, map]
status: stable
generated: { by: ai:glm-5-2, at: 2026-07-31T00:00:00Z }
verified: { by: human:rektide, at: 2026-07-31T00:00:00Z }
stale_after: 2027-01-31
sources:
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference (this directory)"
    author: ai:glm-5-2
  - id: wave-archive
    resource: /.design/command/
    title: "The .design/command/ wave — proposal, stream, stream2, stream3 families"
    author: ai:glm + ai:glm-5-2 + ai:gpt-5-6-terra + ai:m3 + ai:deepseek-v4-pro
  - id: current-crate
    resource: /src/control_mode/
    title: "The current control-mode implementation"
    author: project
---

# Lay of the land — where the control-mode design stands, and what is open

## 0. What this document is, and is not

This is an **orientation document** for the next wave of control-mode
design work. It records:

- where the crate stands today;
- what the `.design/command/` wave established that is worth carrying
  forward;
- what the wave got wrong, and how we now know;
- the opportunities that reshape the design space — chiefly **sans-IO on
  both runtime and consumer sides**, and **command-number reply demux**;
- the seams that remain genuinely open, with their competing pressures
  named but **not resolved**.

It is deliberately **not** a specification. It does not pick topologies,
state machines, type signatures, or build orders. The wave's recurring
failure mode was accreting specification around unexamined assumptions;
this document exists to surface the assumptions and leave selection to a
later, narrower act.

Where helpful, claims are tagged:

- `[src]` — verified against the current crate.
- `[probe]` — verified empirically against tmux 3.6; see
  [`tmux-protocol.md`](/.design/control2/tmux-protocol.md).
- `[wave]` — established by the `.design/command/` wave, with the
  specific doc cited.
- `[open]` — an unresolved seam; this document takes no position.

---

## 1. Where the crate stands today `[src]`

The crate today exposes two distinct surfaces sharing one codebase:

- **A process-execution surface** (`Tmux`, `TmuxCommand`, `NewSession`,
  `SplitWindow`, …) that builds tmux command lines and runs them via
  `std::process::Command`. One invocation = one fork+exec of `tmux`.
  Stateless; every command pays process startup.
- **A control-mode surface** (`control_mode/`) that holds a long-lived
  `tmux -C` child and exchanges the line protocol described in
  [`tmux-protocol.md`](/.design/control2/tmux-protocol.md).

The control-mode surface is the load-bearing one for interface control,
and is where all the wave's design work has happened. Its current shape,
read directly from source:

- **One in-flight slot.** `Parser` holds
  `inflight: Option<Box<dyn BodySink>>` (`parser.rs:30`). `inflight_free()`
  (`parser.rs:46`) gates whether a new job may start.
- **`execute()` blocks the caller thread** and parks on a channel until
  the whole `%begin…%end` block completes (`session.rs:354-384`). The
  caller observes nothing until `%end`.
- **A single callback `Handler`** (`command.rs:81-135`) receives every
  notification, set once at session creation. Not composable, not
  filterable by object id, not cancellable.
- **An unbounded `mpsc::channel`** between the reader thread and the pump
  (`session.rs:146`). Under `%output` load this grows without bound.
- **All-or-nothing output gating** via `refresh-client -f no-output`,
  queued as a discarded job at construction (`session.rs:148-157`).
- **No capability probe.** Version-dependent features are selected by
  `#[cfg(feature = "tmux_X_X")]` at compile time, not observed at attach.
- **No object identity.** Notifications carry pane/window/session ids,
  but the API offers no way to subscribe to "pane %5 across its
  lifetime".
- **No projection store.** Every snapshot is a fresh query; no cache, no
  freshness, no `Gone`.
- **The parser itself is sans-IO.** Its module doc (`parser.rs:1`) opens
  with *"Sans-IO line dispatcher"*. The instinct is already there; it
  just hasn't been pushed through the rest of the stack.

The batching boundary this paints is the ceiling the wave correctly
identified: the pump already streams, the API batches it. Everything
above — types, catalogs, decoders — inherits the batch shape.

---

## 2. What the wave established that is worth keeping `[wave]`

The `.design/command/` wave ran five rounds (proposal → proposal2 →
stream → stream2 → stream3) across five models. It produced real
convergence. The parts below survived peer review across at least two
voices and are load-bearing for any successor.

### 2.1 The strategic split: catalog and runtime

Across stream2-syn2 (`.design/command/stream2-syn2.glm-5-2.md`,
`.design/command/stream2-syn2.gpt-5-6-terra.md`) the wave converged on a
bilateral architecture:

- **`SchemaCatalog`** — immutable protocol knowledge compiled into the
  crate: which operations exist, how to invoke them, what their reply
  shape is, what events tmux emits, what each event's effect on a
  projection is, what tmux versions support each entry.
- **`SessionRuntime`** — one mutable owner per attached `tmux -C` child:
  the positional reply slot, the bounded handles, the output-demand
  state, lifecycle, projections.

This split is settled. No subsequent doc reopened it.

### 2.2 Honest projections

The `ObjectState<T>` taxonomy established by syn2 and refined through
stream3:

```rust
enum ObjectState<T> {
    Unknown,                 // no retained complete snapshot
    Known(T),                // complete snapshot; no contradicting event since
    Stale { last_known: Option<T> },  // snapshot exists; freshness invalidated
    Gone,                    // explicit retained removal observation
}
```

The load-bearing rule: **only a catalog-declared `Complete` snapshot can
publish `Known`.** A dynamic-field row that selected 3 fields cannot
overwrite a 35-field pane snapshot's state. The catalog carries
`ProjectionCompleteness::{NotASnapshot, Partial, Complete}` to make this
decision mechanical.

The companion rule: **a relevant event observed during a refresh fence
taints the result to `Stale`.** The protocol offers no shared revision
across queries and notifications, so any merge of "snapshot plus later
event" cannot prove ordering. Conservatism is the only simple rule that
doesn't smuggle in an ordering claim.

### 2.3 The load-bearing nine

`stream3.glm-5-2.md §2` partitioned the wave's operational contracts
into a load-bearing nine and a defensible five. The nine, each with a
falsifying replay trace, are:

1. **Permit transfer admission** — accepted requests stay counted across
   API inbox → pending → active → terminal. A bounded channel is theater
   if `pending` is an unbounded `VecDeque`.
2. **`Draining` as a first-class state** — drop mid-block holds the slot
   until terminator so the next query's `%begin` cannot be misrouted.¹
3. **Monotonic cancellation as a shared fact** — `cancel_requested:
   AtomicBool` on a shared control record; drop survives a full inbox.
4. **Terminal control records separate from data queues** — a full data
   queue can still receive `ConsumerTooSlow`, `SessionClosed`, or an
   `OutputGap`.
5. **Byte budgets, not just item budgets** — every heterogeneous-size
   queue has both `items` and `bytes`; the reader enforces
   `max_line_bytes` *before* allocation.
6. **Strict framing grammar** — a malformed transition closes the
   session with `ProtocolError`; it is never reinterpreted as a row.
7. **Capability probe before any application operation** — `attach`
   returns `Live` only after the capability snapshot exists; the
   catalog cannot truthfully resolve `Unsupported` otherwise.
8. **Output demand as a state machine** — `refresh-client -f no-output`
   is client-global; two watchers with different lifetimes need
   `Disabled / Enabling / Enabled / Disabling` transitions.
9. **Only complete snapshots create `Known`** — see §2.2.

> ¹ Contract 2 is qualified by the protocol finding in §3 below. With
> command-number demux, the *spirit* of contract 2 (no misrouting) is
> preserved by a different mechanism (route by command number); the
> specific implementation (hold the slot until terminator) is no longer
> the only way to satisfy it. The contract as stated is correct under
> the no-demux design choice; under demux it dissolves into a different
> mechanism.

### 2.4 The catalog side, completed

`stream3.glm-5-2.md §4` shaped the six pieces of catalog data that
`stream3.gpt-5-6-terra.md` had named but left undeveloped:

- `OutputControlPlan { enable, disable, availability, reply_framing }`
- `CapabilityProbe { version_probe, version_parse, feature_probes }`
- `ProjectionCompleteness::{NotASnapshot, Partial, Complete}`
- `ProjectionEffect::{ReplaceFields, Remove, Invalidate, InvalidateScope, None}`
- `MalformedRowPolicy::{Skip, Fail}`
- `EndPolicy::{Standard, Custom}`

Each shape is grounded in line citations to
[`/src/control_mode/notification.rs`](/src/control_mode/notification.rs)
or [`/src/control_mode/session.rs`](/src/control_mode/session.rs). These
shapes are independently useful regardless of runtime choices.

### 2.5 The cross-cutting fills

`stream3-continued.glm-5-2.md` named six gaps in the runtime-only
treatment and offered fills:

- **A unified error taxonomy** — the scattered
  `ProtocolError`/`QueryError`/`SubscriptionError`/`SubmitError`/`AttachError`
  need one composition rule, both for consumer ergonomics and for the
  "one terminal per handle" invariant.
- **An observability contract** — a tracing vocabulary for the runtime's
  own state machines (attach, block, output-mode transition, fairness
  yield, projection freshness, session close). Without it the contracts
  are testable-in-CI but opaque in production.
- **Enforceable conservative refresh** — `OrderingEvidence { Unproven,
  ProvenPostSnapshot { trace } }` on `EventSpec`, so terra's
  "conservative by default" rule becomes data the type refuses to
  silently violate.
- **Layered resource limits** — `SessionProfile { expected_panes,
  terminal_bytes_per_chunk, patience }` derives the flat ten-`usize`
  `ResourceLimits`; presets cover common shapes.
- **Lifecycle without terminal death baked into the type** —
  `Dead { recoverable: Recoverability }` doesn't foreclose re-attach.
- **Coalescing as the `%output` default**, not a "may".

These survive any runtime redesign.

### 2.6 Capability resolution as attach

`stream3-continued.gpt-5-6-terra.md §1` made attach a protocol phase:
`Spawned → DrainingStartupBlock → ProbingCapabilities →
EstablishingBaseline → Live`. The catalog cannot truthfully resolve
`Unsupported` until the capability snapshot exists. The available
catalog is `compiled declarations ∩ observed capabilities`. This is the
gate that makes §2.3 contract 7 enforceable.

### 2.7 The watch scenario as load-bearing

`stream.md §3` established the design forcing function: "watch pane %5"
has no reply. It's a subscription, indefinite, scoped by id. No
refinement of `execute(query) -> Reply` serves it. Subscriptions are a
first-class concept or the design fails the namesake use case.

### 2.8 Schema as the unifying substrate

`stream.md §6` and `stream2-syn.glm-5-2.md §3`: one schema declaration
emits the format string, the row decoder, and (for fixed schemas) the
typed convenience struct. The format/decoder mismatch that the
batch-world defended by hiding `.format()` is instead dissolved by
coupling. The typed `Vec<Pane>` is `stream.collect()` over a fixed
schema; the dynamic `PaneSchema::fields(&[…])` is the same mechanism
parameterized.

### 2.9 Replay conformance as the falsification discipline

Every wave after stream2 agreed: the runtime is real when a replay
transport can feed recorded wire traces and the runtime's behavior
matches the expected per-source terminal outcomes. This is the
discipline that lets design converge without a live tmux in CI for
every claim.

---

## 3. What the wave got wrong, and how we now know `[probe]`

The wave's foundational document,
[`stream.md`](/.design/command/stream.md), carries this claim at §9:

> Don't pursue pipelining/concurrent queries as a goal. The protocol
> forbids it (no request-id); client-side serialization is forced. The
> win is not more concurrent *queries*, it is concurrent *streams*.

The empirical claim — "the protocol forbids it (no request-id)" — is
**false**. `man tmux` documents the command number; probes against tmux
3.6 confirm it. Full evidence in
[`tmux-protocol.md`](/.design/control2/tmux-protocol.md). The short
form:

- Every `%begin`/`%end`/`%error` carries a per-command number.
- The number is globally monotonic across the connection, diff = 1 per
  command.
- tmux accepts arbitrary pipelining (50 commands in one write → 50
  ordered replies).
- tmux accepts commands submitted mid-stream of another reply.
- The current parser at `parser.rs:80` matches the `%begin` prefix and
  **throws the number away**.

Everything the wave built on top of that false claim is now suspect.
Specifically:

- **The positional-slot state machine** in
  `stream3.gpt-5-6-terra.md §5` (`AwaitingWrite / AwaitingBegin /
  Streaming / Draining`) exists because the parser demuxes by position,
  not by number. With number-demux, those states collapse.
- **The capacity-1 writer inbox** in
  `stream3.gpt-5-6-terra.md §4` ("the scheduler never selects a second
  positional operation while one is pending") is a self-imposed limit.
- **The writer-acknowledgement-race rules** in
  `stream3.gpt-5-6-terra.md §4.2` (accept `%begin` as proof of write;
  treat late `WriteFailed` as diagnostics-only) exist because there can
  be only one outstanding reply; with demux, any writer failure can
  simply terminate the session as terra's v1 fallback already proposed.
- **The "don't free a written query when its handle drops before
  `%begin`" rule** in `stream3.gpt-5-6-terra.md §11` exists to prevent
  the next query's `%begin` being misrouted to a stale consumer. With
  demux, free at submission; route the reply by number when it arrives.
- **The `Draining` state itself** dissolves. Cancellation marks the
  request cancelled; when the reply arrives, drain to terminator and
  discard.

What this does **not** falsify:

- The catalog-side work in §2.4 is untouched.
- The cross-cutting fills in §2.5 are untouched.
- The load-bearing nine in §2.3 are mostly untouched, with contract 2
  (`Draining`) reformulated by mechanism rather than discarded by
  intent.
- The watch scenario, the schema substrate, capability resolution, and
  replay conformance are untouched.
- Strict framing (§2.3 contract 6) is *more* load-bearing, not less:
  even with number-demux the parser still needs the `OutsideBlock` /
  `InBlock` switch to route notifications vs body. The state's *type*
  changes (`InBlock { command_number }` rather than singleton sink);
  the *need* for the state does not.

The correction is to the runtime state machine, not to the architecture.

---

## 4. The opportunity: sans-IO on both sides

The crate's parser is already sans-IO. The wave did not push that
discipline through the rest of the stack. Doing so opens a design space
the wave couldn't reach.

### 4.1 The picture, briefly

Sans-IO means the core state machine exposes queries and mutations but
performs no I/O and schedules no waits. The caller feeds input, takes
output, and decides how to wait. A sans-IO core can be driven by a
blocking thread or by an async task without changing the core.

Applied to control mode, this surfaces **two** sans-IO cores, not one:

- **The runtime core** — the framing state machine, reply routing,
  permit accounting, output-demand state, projection store. Driven by
  whatever reads tmux stdout and writes tmux stdin.
- **The mailbox core** — the per-handle queue, terminal record, and a
  notify slot. Shared between the runtime and the consumer; the
  consumer installs a notification mechanism, the runtime pushes items
  and triggers it.

The wave discussed the runtime side implicitly (the parser is already
sans-IO; the rest is implicitly coupled to a sync thread). It discussed
the consumer side explicitly only to choose "blocking `recv` is
canonical; async is an adapter" (stream3-continued.gpt-5-6-terra.md §4).
That choice closes off the polymorphic seam.

### 4.2 The notification seam

The decoupling mechanism is a runtime-neutral **Notify** type. Two
implementations cover the design space:

- A **condvar-backed Notify** for sync consumers — `recv()` parks the
  thread; the runtime's push signals the condvar.
- A **waker-backed Notify** for async consumers — `poll_next` registers
  `cx.waker()`; the runtime's push calls `wake()`.

`std::task::Waker` is runtime-neutral by construction (it's a vtable).
Either side can install either; the mailbox doesn't know which side is
which. The same seam runs in reverse for cancellation: the consumer's
`Drop` notifies the runtime through a parallel slot.

### 4.3 What this dissolves

Two artifacts in the wave exist only because the consumer side was
fixed to blocking:

- **`SessionBus`** (`.design/command/stream3-alt.md`) was proposed to
  let a single-threaded *sync* controller multiplex multiple blocking
  handles. With a sans-IO mailbox core and an async wrapper, the same
  controller writes one async task with `select!` over multiple handle
  Streams. No bespoke bus.
- **The "blocking recv canonical" decision** (stream3-continued.gpt-5-6-terra.md
  §4) is replaced by "neither is canonical; both are wrappers around a
  shared core." The `Stream` adapter and the blocking `recv` share the
  same queue, decoder, terminal, and cancellation path; only the wait
  differs.

### 4.4 The 2×2 driver matrix

With two independent cores wrapping independently, all four
combinations of (sync runtime | async runtime) × (sync consumer | async
consumer) work. The interesting cases are the cross-boundary ones:

- **sync runtime, async consumer** — the runtime thread pushes a row
  and calls `waker.wake()` on a stored async Waker. Works because
  Waker is runtime-agnostic.
- **async runtime, sync consumer** — the async task pushes a row and
  calls `condvar.notify_all()`. The sync consumer's thread wakes from
  `condvar.wait()`.

The asymmetry people miss: crossing works in both directions because
the notification is abstracted. The mailbox doesn't know which side is
which; it just calls `.notify()` on whatever was registered.

### 4.5 What it costs

- Two cores, not one. More types, more interfaces.
- A `Notify` type and its two default impls. Small but real; one source
  of subtle bugs if the wake protocol is wrong (lost wakeups under
  race).
- The mailbox is `Arc<Mutex<MailboxCore<T>>>`. Locking overhead per
  push and per recv. Same constraint the wave called the
  "lost-wakeup rule"; just stated sans-IO.
- `std::task::Waker` for sync needs care. `futures_task::ArcWake`
  avoids the unsafe; a tiny `RawWaker` vtable works too. Easy to get
  wrong.

These costs are independent of any specific runtime or consumer design
choice. They are the cost of *having* the option, whether exercised or
not.

---

## 5. The catalog question, reopened

The wave's catalog work converged on six pieces of catalog data (§2.4)
plus a capability snapshot plus an `OrderingEvidence` field. Across
four documents, four different **philosophies** of what the catalog is
for accrued without being named:

| philosophy | source | what the catalog is |
|---|---|---|
| **runtime annotation** | stream3.gpt-5-6-terra | data the runtime consults; the runtime is the contract |
| **bilateral architecture** | stream3.glm-5-2 §4 | co-equal with the runtime; each entry a design decision with a source |
| **live availability gate** | stream3-continued.gpt-5-6-terra §1 | carries the capability snapshot; runtime refuses work the catalog says is unavailable |
| **rule enforcer** | stream3-continued.glm-5-2 §2, §4 | carries evidence fields (`OrderingEvidence`) so wave rules can't be silently violated |

These don't contradict; they stack. A mature architecture would have
all four. What's disorienting is that each was written against a
different target without naming the philosophy shift.

The catalog has become a **dumping ground** for "anything we want to
enforce but don't want in runtime code." Schema rows, capability
observations, ordering-evidence annotations, and (proposed) the
composition shape of `SessionError` all live under one name. The open
question is whether the catalog is one thing or several, and what is
*not* catalog data.

Candidate kinds of catalog data, named so they can be designed
independently:

- **Schema declarations** — operation, invocation, reply shape,
  event payload. Pure protocol knowledge; what the wire looks like.
- **Capability probes** — how to discover what this server supports.
  Compiled-in guesses reconciled against live observation.
- **Version availability** — the version/feature range under which
  each schema declaration is valid. The `compiled ∩ observed`
  intersection.
- **Projection metadata** — `ProjectionCompleteness`,
  `ProjectionEffect`, `OrderingEvidence`. How replies and events
  affect the projection store.
- **Rule evidence** — fields that make a wave-adopted rule
  un-silently-violable. (Currently only `OrderingEvidence`; could grow.)

Whether these are sub-types of one `SchemaCatalog`, or separate
catalogs that compose, is `[open]`. Naming them is the prerequisite to
deciding.

---

## 6. The consumer surface, reopened

The wave committed early to "blocking `recv` is canonical; async is an
adapter." That closed off questions worth reopening.

### 6.1 The single-threaded multiplexing problem

`stream3-continued.glm-5-2.md §0` raised the structural critique: a
single-threaded reactive controller — the project's namesake use case —
cannot meet a row-stream and an event-stream concurrently by blocking
on one handle. The wave's answer was `SessionBus` (an additive
readiness multiplexer). The sans-IO opportunity (§4) dissolves that
answer: an async task over multiple `Stream` handles serves the same
need without a bespoke bus.

The question left open is whether sync single-threaded multiplexing is
a use case worth serving directly, or whether the answer is "use the
async wrapper." The answer is not obvious — a daemon that doesn't want
a tokio dependency is a real prospect.

### 6.2 What the handle owns

The handle in the wave is a thin typed wrapper around a mailbox. With
the sans-IO framing, the handle's relationship to the runtime needs to
be re-stated:

- The **mailbox core** is shared (`Arc<Mutex<…>>`) between runtime and
  consumer.
- The **handle** owns the consumer side of that shared state, plus the
  notify mechanism.
- **Cancellation** is the handle's `Drop` setting `cancel_requested`
  and notifying the runtime through the parallel seam.
- **Terminal observation** survives handle drop: a closed handle's
  mailbox retains its terminal record so a late `terminal_outcome()`
  works.

This is consistent with the wave's design; what changes is that the
handle is no longer tied to a specific scheduling model.

### 6.3 `execute_collect` as a projection

The wave agreed `execute_collect` is a convenience over the streaming
handle. Under sans-IO, the relationship sharpens: `collect` is a
*consumer-side* operation (drive the mailbox core until terminal,
materialize the rows). The runtime doesn't know about it. This is the
right boundary — the runtime is the same regardless of whether the
consumer is collecting or streaming.

---

## 7. Open seams and questions `[open]`

This section names the unresolved design questions. It does not answer
them. The point is to make future selection explicit.

### 7.1 Worker topology

The wave disagreed (stream3.gpt-5-6-terra §4 three-worker;
stream3.glm-5-2 §3.1 two-worker v1) and never closed. Under sans-IO +
command-number demux, the question re-phrases: how many *drivers* does
the runtime core need? A sync driver could be one thread or two; an
async driver could be one task or several. The core doesn't care.

What would settle it: measurement of stdin-write delay vs stdout-read
throughput under realistic load. The wave's "promote when measured"
discipline applies; nothing about the sans-IO recasting changes the
measurement question.

### 7.2 Pipelining depth

If the runtime pipelines (and the protocol permits it), the question
becomes *how much*. Unbounded is a memory liability; bounded requires
permit accounting and a backpressure decision when permits are
exhausted. The wave's permit-transfer admission (§2.3 contract 1)
applies directly; what's open is whether permits default to 1
(serialization, equivalent to today's behavior but reading the command
number) or to N.

### 7.3 Subscription scope and routing

The wave established that subscriptions are object-scoped (pane X,
window Y, session Z) and routed by `EventSpec.FreshnessScope`. What's
open is the **scope algebra**: can a subscription express "%output for
any pane in window @3"? "any %layout-change"? A bare invalidation
once? The wave's `FreshnessScope::{Object, Collection, Global}` is a
starting point; whether it covers real interface-control use cases is
empirical.

### 7.4 Output demand and multi-client races

`refresh-client -f no-output` is client-local; a second control client
on the same server toggling its own flag cannot be observed by this
client. The wave flagged this as the contract most likely to falsify
(`stream3.glm-5-2.md §6.1`). It is `[probe-needed]`: does a second
client's toggle produce observable inconsistency in this client's
`%output` stream? If yes, the output-demand state machine is correct
for the local view but the local view does not predict server behavior.

### 7.5 Lifecycle and re-attach

`stream3-continued.glm-5-2.md §6` introduced `Dead { recoverable:
Recoverability }` so the type doesn't foreclose re-attach. Re-attach
itself is a `[probe-needed]` question: what does tmux guarantee across
a control-client crash? The protocol gives no re-attach correlation
(`tmux-protocol.md §6`), so a re-attaching client starts the command
counter over and has no way to refer to "the request that was in
flight when I died."

This is genuinely open. The type can be made to permit re-attach; the
protocol doesn't help.

### 7.6 The catalog generation leverage (slice E)

The wave agreed schema generation is the leverage that follows the
minimum slice, not a prerequisite. One schema declaration emits the
typed struct, the format string, the row decoder, the projection
metadata, the availability range. This is a large surface; it's where
the crate's existing `commands/`, `variables/`, `formats/` modules
would converge under one generation mechanism. The design of the
generator is `[open]`; the prerequisite is that the catalog surface
(`§5`) is settled enough to generate against.

### 7.7 Migration

The crate is below 1.0 (breaking changes are fine), but real consumers
exist. The current sync surface (`ControlSession::execute -> Reply`)
is comfortable; a successor that exposes streaming + sans-IO needs a
migration story. Options include: keep `execute_collect` as the
ergonomic default so most call sites don't change; provide a
compatibility shim; or accept the break and document the upgrade path.
`[open]`.

### 7.8 The sans-IO seam's exact shape

The `Notify` type (§4.2) could be:

- A `trait Notify: Send + Sync` with two impls and a `Box<dyn Notify>`
  in the mailbox.
- An `enum NotifyHandle { Condvar(Arc<(Mutex<()>, Condvar)>), Waker(Waker) }`.
- A `std::task::Waker` everywhere, with sync building its own Waker
  via `ArcWake`.

Each has tradeoffs in generics, allocation, and `unsafe` surface.
`[open]`.

### 7.9 The "command" abstraction above the catalog

The crate today has rich command-builder types (`NewSession`, `SplitWindow`,
…). The wave's catalog treats operations as
`{ invocation, reply_spec, availability }`. How do those two relate? Is
the catalog a runtime data structure that the command builders feed, or
do the command builders become generated from catalog declarations
(§7.6)? `[open]`.

---

## 8. What survives from each doc in the wave

A doc-by-doc accounting of what to carry forward.

| doc | what to keep | what to drop |
|---|---|---|
| `proposal.glm.md` | the framing of "Layer C is a less-severe case of the same disease"; parser-off-command | superseded by later waves |
| `proposal2.*.md` (four) | the four parallel elaborations; `Invocation` + tested encoder; version-as-data | superseded by syn |
| `proposal2-syn.*.md` | the consensus Layer-0 foundation | superseded by syn2 |
| `stream.md` | §1 transport contract; §2 the three streams (rows, events, objects); §3 the watch scenario; §6 schema as unifying substrate; §8 streaming as load-bearing constraint on type design | **§9's "Don't pursue pipelining" claim is false** (see `tmux-protocol.md`); the rest of §9 stands |
| `stream2.glm.md`, `stream2.m3.md` | parallel elaborations feeding syn | superseded by syn2 |
| `stream2-syn.*.md` | the first-order syntheses | superseded by syn2 |
| `stream2-review.gpt-5-6-terra.md` | the lifetime/mutability boundary; the three-queue-domain model | stands |
| `stream2-syn2.glm-5-2.md`, `stream2-syn2.gpt-5-6-terra.md` | the converged architecture: catalog/runtime split, honest projections, req-res-as-collect, bounded ingress | stands; the canonical baseline |
| `stream3.gpt-5-6-terra.md` | the load-bearing nine (most); byte budgets; monotonic cancellation; terminal control records; output demand state machine; strict framing; capability probe before app ops; projection evidence rules | the positional-slot state machine (§5); the capacity-1 writer inbox (§4); the writer-ack race rules (§4.2); the "don't free a written query before %begin" rule (§11) — all dissolved by command-number demux |
| `stream3.glm-5-2.md` | the load-bearing nine partition; the defensible five prune (still valid pruning under demux); the catalog side §4; the minimum slice A+B+C+D; falsification criteria | the implicit acceptance of the positional-slot premise; the prune of three-worker topology is now subsumed by the sans-IO seam |
| `stream3-continued.gpt-5-6-terra.md` | attach as protocol phase; strict framing grammar; byte+item limits; exact output delivery contract; conservative projection freshness; deterministic fairness; bidirectional replay | the canonical-blocking-core decision (§4) is one choice among several under sans-IO |
| `stream3-continued.glm-5-2.md` | the structural critique (single-threaded multiplexing); error taxonomy; observability; enforceable conservatism; layered ergonomics; lifecycle reattach; coalescing default | the `SessionBus` answer dissolves under sans-IO; the question it answered stands |
| `stream3-alt.md` | the readiness-vs-payload-queue insight; the falsification traces | the proposed `SessionBus` machinery is unnecessary if the consumer side is sans-IO |

---

## 9. What this document deliberately does not do

To break the wave's failure mode (accreting specification around
unexamined assumptions), this document explicitly does **not**:

- Pick a worker topology (§7.1).
- Pick a pipelining depth (§7.2).
- Pick a subscription scope algebra (§7.3).
- Specify the `Notify` type's exact shape (§7.8).
- Decide whether the catalog is one type or several (§5).
- Decide whether sync single-threaded multiplexing is a direct-served
  use case or an async-wrapped one (§6.1).
- Specify the migration path (§7.7).
- Define state machines, type signatures, or build order.

Each of those is a real decision; the point is to make them
**separately**, against the framing this document establishes, rather
than implicitly by default.

---

## 10. Suggested reading order for someone catching up

1. This document, for orientation.
2. [`tmux-protocol.md`](/.design/control2/tmux-protocol.md), for what
   the wire actually gives us.
3. [`stream.md`](/.design/command/stream.md) §1–3, for the watch
   scenario and the streaming requirement (carrying the awareness that
   §9's pipelining claim is corrected).
4. [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md),
   for the converged architecture.
5. [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md), for
   the load-bearing nine and the catalog-side completion.
6. [`stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md),
   for the cross-cutting fills.

The other docs in `.design/command/` are worth reading for context but
are superseded at the points noted in §8.

---

## 11. References

Foundational:

- [`/src/control_mode/`](/src/control_mode/) — the current crate.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the
  protocol reference.
- [`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) — the
  probe scripts and their README.

From the wave (canonical-baseline tier):

- [`stream.md`](/.design/command/stream.md) — the streaming shift.
  Note §9's pipelining claim is corrected by `tmux-protocol.md`.
- [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md)
  — converged catalog/runtime split, honest projections.
- [`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md)
  — parallel converged synthesis.
- [`stream2-review.gpt-5-6-terra.md`](/.design/command/stream2-review.gpt-5-6-terra.md)
  — the lifetime/mutability boundary.

From the wave (contracts tier):

- [`stream3.gpt-5-6-terra.md`](/.design/command/stream3.gpt-5-6-terra.md)
  — operational specification (runtime side; partly dissolved by the
  command-number finding).
- [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) — the
  load-bearing nine, the catalog-side completion, the minimum slice.
- [`stream3-continued.gpt-5-6-terra.md`](/.design/command/stream3-continued.gpt-5-6-terra.md)
  — attach, strict framing, output demand, replay conformance.
- [`stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md)
  — the cross-cutting fills and the single-threaded multiplexing
  critique.
- [`stream3-alt.md`](/.design/command/stream3-alt.md) — the SessionBus
  alternative; machinery dissolved by sans-IO, insight preserved.
