---
type: Architecture continuation
title: "Stream3 continued — the single-threaded multiplexing story, and the contracts Stream3 left implicit"
description: Peer continuation to terra's stream3-continued.gpt-5-6-terra.md. Affirms terra's eight operational contracts (attach-as-protocol-phase, strict framing, byte bounds, exact gap semantics, output-demand state machine, conservative Fresh/Stale, deterministic fairness, bidirectional replay) as correct and necessary — they are not re-derived. Fills the gaps that leave: (1) the single biggest one — terra's blocking-recv core makes the concurrent-streams thesis (the whole point) accessible only to multi-threaded or async consumers; a single-threaded reactive controller needs a session-level multiplexed receive (SessionBus); (2) a unified error taxonomy (the scattered ProtocolError/QueryError/SubscriptionError/SubmitError/AttachError need one composition shape); (3) a tracing/observability contract — the diagnostics surface for the very contracts Stream3 formalizes; (4) making terra's conservative-refresh rule enforceable via an ordering-evidence catalog annotation; (5) resource-limit ergonomics (layered defaults, not ten flat usize fields); (6) lifecycle forethought so re-attach is not foreclosed by a terminal Dead; (7) coalescing as the %output default, not a 'may'.
resource: .design/command/stream3-continued.glm-5-2.md
tags: [architecture, continuation, control-mode, streaming, multiplexing, session-bus, error-taxonomy, observability, tracing, resource-limits, reattach, backpressure]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: terra-stream3
    title: ".design/command/stream3-continued.gpt-5-6-terra.md — protocol contracts for a bounded, attach-ready control session"
    author: ai:gpt-5-6-terra
  - id: terra-review
    title: ".design/command/stream2-review.gpt-5-6-terra.md — review of the Stream2 syntheses"
    author: ai:gpt-5-6-terra
  - id: glm-syn2
    title: ".design/command/stream2-syn2.glm-5-2.md — converged synthesis (catalog + runtime, honest projections)"
    author: ai:glm-5-2
  - id: terra-syn2
    title: ".design/command/stream2-syn2.gpt-5-6-terra.md — stream-native tmux control with catalog-resolved handles"
    author: ai:gpt-5-6-terra
  - id: stream-md
    title: ".design/command/stream.md — the batching-boundary finding (the concurrent-streams thesis)"
    author: ai:glm
  - id: transport-source
    title: "Direct reads of the live transport: control_mode/{session,parser,notification}.rs"
    author: ai:glm-5-2
---

# Stream3 continued — the single-threaded multiplexing story, and the contracts Stream3 left implicit

A peer continuation to [`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md).
Terra's Stream3 is strong: it converts syn2's shared architecture into eight
written operational contracts (attach-as-protocol-phase, strict framing grammar,
byte+item resource limits, a canonical blocking core, exact output-gap semantics,
an output-demand state machine, conservative projection freshness, deterministic
fairness, and bidirectional replay). **Those contracts are correct and necessary;
this doc does not re-derive them.** Read terra's Stream3 first.

What this doc does is fill the gaps terra's Stream3 leaves open. The largest is
structural, not operational: **terra's "blocking `recv` is the canonical core"
decision, taken alone, makes the concurrent-streams thesis — the entire reason
the architecture exists — accessible only to multi-threaded or async consumers.**
A single-threaded reactive controller (the project's namesake use case) cannot
meet a row-stream *and* an event-stream concurrently by blocking on one handle.
That needs a session-level multiplexed receive. The rest of the gaps are smaller
but each recreates a hidden failure mode if left implicit: a scattered error
taxonomy, no observability contract, an aspirational-but-unenforceable freshness
rule, a configuration-hostile limit struct, a terminal lifecycle, and a "may"
where a "should" belongs.

**Provenance legend:** `[src]` verified against source; `[inf]` projection;
`[probe-needed]` needs an experiment.

---

## 0. The gap that matters most: single-threaded concurrency

The whole wave rests on `stream.md`'s thesis: **the consumer must meet the
row-stream and the event-stream concurrently.** The watch scenario — a query
streaming rows *while* a `%output` watcher flows — is the load-bearing use case
that a req/res session could never serve. Every synthesis, including terra's,
affirms this.

Terra's Stream3 §4 then chooses the canonical core API:

```rust
impl<Row> QueryHandle<Row> {
    pub fn recv(&mut self) -> Result<Option<Row>, QueryError>;
}
impl<E> SubscriptionHandle<E> {
    pub fn recv(&mut self) -> Result<Option<E>, SubscriptionError>;
}
```

A blocking `recv()` on `QueryHandle` parks the calling thread until a row or a
terminal arrives. **While parked, the same thread cannot `recv()` on a
`SubscriptionHandle`.** So a single-threaded consumer that wants a query *and* a
watch — the defining scenario — cannot do it with this core. The options become:

1. **Spawn a thread per handle.** This is exactly the ambient-concurrency-on-
   another-thread disease the redesign escaped (today's accidental concurrency
   between a caller parked on `rx.recv()` and a `Handler` on the pump thread,
   `[src session.rs:265-295]`). Reintroducing it for the consumer defeats the
   purpose.
2. **Use the async adapter + `select_all`.** But terra made async "optional/
   later" and the blocking path canonical. Forcing async to achieve the core
   use case contradicts that.
3. **A session-level multiplexed receive** — a single blocking `recv()` that
   yields deliveries from *all* of one consumer's handles, tagged with their
   source. This is the principled missing primitive.

**Contribution: `SessionBus`.** The third option. It is not a second transport;
it is a delivery-routing mode over the same runtime. The consumer opts in, opens
handles *through* the bus, and receives a tagged stream:

```rust
let bus = session.bus();                         // SessionBus — one blocking consumer
let q   = bus.execute(query::ListPanes::all())?; // QueryHandle registered with the bus
let out = bus.watch_output(pane_id)?;            // SubscriptionHandle registered with the bus
let pane = bus.observe_pane(pane_id)?;

loop {
    match bus.recv()? {                          // blocks; wakes on ANY registered handle
        Delivery::Query { handle, row }        => render_row(handle, row),
        Delivery::QueryDone { handle, outcome } => { /* terminal for that query */ }
        Delivery::Output { handle, item }      => consume(item),   // OutputItem::Chunk | Gap
        Delivery::Event { handle, event }      => on_event(event),
        Delivery::Object { handle, state }     => render_state(state),
        Delivery::SessionClosed(err)           => break,
    }
}
```

The runtime already has one event loop and one fan-out point. When a consumer
drives via the bus, the runtime routes each delivery into the **bus's single
bounded queue** tagged with its destination `HandleId`, instead of (or, for
multi-consumer cases, in addition to) a per-handle queue. The bus is the
single-threaded consumer's fair multiplexer; per-handle `recv()` remains for the
multi-threaded or async consumer. **Same runtime, two delivery skins.**

This is load-bearing for three reasons:

- **It makes the thesis reachable for the common consumer.** A status bar, a
  REPL, a controller — the interface-control use cases are overwhelmingly
  single-threaded reactive loops. Without the bus, they either pay threads or
  pay async; both contradict "blocking core, runtime-neutral."
- **It composes with terra's fairness (§8) rather than competing.** Terra's
  `wire_batch_limit` governs the *runtime's* internal fairness between wire and
  API work. The bus governs the *consumer's* fairness between handles — a
  concern terra's §8 does not address. They are orthogonal; both are needed.
- **It keeps cancellation uniform.** Dropping a handle registered with the bus
  cancels it through the same RAII path (catalog row 6); the bus simply stops
  tagging deliveries to that id. No new cancellation story.

> `[inf]` The bus does not change `execute_collect` — a batch caller still calls
> `session.execute_collect(...)` and never touches the bus. The bus is for the
> consumer that wants concurrency without threads.

**This is the one place terra's Stream3 needs a structural addition, not just an
operational one.** I'd add a `Delivery`/`SessionBus` slice to Gate 1 (§9).

---

## 1. Affirming terra's Stream3 (compact, not re-derived)

For the record, and so §2–§8 can reference them: terra's eight contracts are
endorsed, with the one-word refinements noted.

| terra Stream3 contract | verdict | refinement |
|---|---|---|
| §1 attach is a protocol phase (`DrainingStartupBlock → ProbingCapabilities → EstablishingBaseline → Live …`), probe before any app op | **adopt** | the capability probe is itself a catalog-resolved operation, not a hidden decoder (terra says this; affirm) |
| §2 strict framing grammar (`FrameState` + `BlockOwner`; body-lines-starting-with-`%` stay body; unframed bytes → `ProtocolError`) | **adopt** | the current `in_block: bool` (`[src parser.rs:29]`) is the loose state being replaced |
| §3 byte+item resource limits (limited `read_until`, `max_wire_line_bytes`) | **adopt**, reshape ergonomics | the flat 10-field `ResourceLimits` needs layered defaults (§5) |
| §4 blocking `recv`+`collect` canonical, async is adapter | **adopt the core**, **add the bus** | blocking-per-handle alone forecloses single-threaded concurrency (§0) |
| §5 exact `OutputItem::Gap { dropped_chunks, dropped_decoded_bytes }`, ordered `Chunk → Gap → Chunk` | **adopt** | coalescing should be the `%output` default, not a "may" (§7) |
| §6 output demand as a generation-stamped state machine; `PendingOutputWatch::wait_ready` | **adopt** | `wait_ready` must terminate on session death — call out the lifecycle-broadcast test (§3) |
| §7 `ObjectState` rename `Known→Fresh`; `Stale { last_known: Option<T>, reason }` handles stale-before-snapshot | **adopt**, make enforceable | the conservative refresh rule needs an ordering-evidence catalog annotation to be more than aspirational (§4) |
| §8 deterministic fairness (`wire_batch_limit`, terminal-frame priority, cancel-before-submit) | **adopt** | it governs runtime fairness; consumer fairness is the bus (§0) |
| §9 bidirectional replay (expect-writes + feed-lines) | **adopt** | add the merged-bus and the bus-cancellation traces (§9) |

None of the above is re-litigated. The rest of this doc is the additions.

---

## 2. Error taxonomy — one composition shape

Terra's Stream3 (and syn2) scatter error types: `ProtocolError`, `QueryError`,
`SubscriptionError`, `SubmitError`, `AttachError`, `SubscribeError`,
`TransportError`, plus the per-`ObjectState` freshness. Each is well-motivated,
but **how they compose is never stated.** A consumer writing a `match` over "what
went wrong with my session" faces an unstructured crowd of enums. Left implicit,
this becomes the usual Rust error maze where every layer wraps differently.

The composition rule (a sketch, not a final type):

```rust
// One root for anything that ends a handle's stream or refuses a submission.
pub enum SessionError {
    // The transport itself is gone: %exit, EOF, ProtocolError, writer failure.
    // This is the lifecycle-broadcast terminal (catalog row 8). Carries the cause
    // and is delivered to EVERY active/pending/subscribed handle exactly once.
    Closed { cause: CloseCause },

    // The operation was resolved away before any write (capability, availability).
    Unsupported { reason: UnsupportedReason },

    // Per-stream terminal conditions, each scoped to one handle:
    Query(QueryTerminal),        // Tmux(%error) | Decode | ConsumerTooSlow | Incomplete
    Subscription(SubTerminal),   // ConsumerTooSlow | Closed(local policy) | Gone
}

pub enum CloseCause { Exit(Option<String>), Eof, Protocol(ProtocolError), Transport(TransportError) }
```

Three principles, stated so they are enforceable:

1. **One terminal per handle, ever.** Session death is *broadcast* — every handle
   gets `SessionError::Closed` exactly once (catalog row 8). A handle that already
   terminated normally (e.g. `%end`) does not get a second terminal. This is
   terra's lifecycle-broadcast rule; it belongs in the *type* as a "these
   variants are mutually exclusive per handle" discipline.
2. **`Unsupported` is pre-write, never a terminal mid-stream.** Capability/
   availability resolution happens at attach (terra §1) and at intent resolution,
   *before* the writer. An `Unsupported` returns from `execute`/`attach`, never
   from `recv`. This keeps the "fail before write" invariant (catalog row 9) in
   the type's data flow.
3. **The "Let It Fail" boundary is the transport.** Per AGENTS, don't wrap a
   transport error just to print it — `ProtocolError`/`TransportError` propagate
   as `CloseCause` with their detail intact; the stack trace shows what broke.
   The taxonomy structures *delivery*, not *diagnostics* (diagnostics is §3).

This isn't more machinery than terra's enums; it's the one composition rule that
makes them navigable. `[inf]`

---

## 3. The observability contract — diagnostics for the contracts themselves

Terra's Stream3 formalizes eight state machines but is silent on **how anyone
diagnoses them under load.** The current session.rs already emits `tracing`
spans (`control_session::execute`, `tmux_control_pump`, `tmux_control_reader`,
`[src session.rs:13-18,130,164,191]`). A stream-capable runtime under realistic
`%output` volume *needs* a stated tracing vocabulary, because "why is my query
stuck in `Draining`?" and "is the fairness scheduler starving my cancel?" are
operational questions only tracing answers.

**Contribution: the tracing spans the runtime MUST emit.** These are the
diagnostics surface for terra's very contracts — without them the contracts are
testable-in-CI but opaque in production.

| span/event | fields | the contract it diagnoses |
|---|---|---|
| `attach` (per-session) | target, final state, `tmux_version`, probe duration | terra §1 — did probe run before any app op? |
| `request` (per accepted request) | `request_id`, `kind` (app/management), resolved codec | terra §1/§2 — management vs app routing |
| `block` (per `%begin..%end`) | `request_id`, `owner` (Startup/Probe/Baseline/Request) | terra §2 framing — the `BlockOwner` |
| `block.terminal` | outcome (`end`/`error`/`drained`/`incomplete`) | catalog rows 5, 7 — drain-to-terminator |
| `output_mode` (transition) | from→to, generation, waiter count | terra §6 — stale-generation rejection |
| `output.gap` | pane_id, dropped_chunks, dropped_decoded_bytes | terra §5 — gap semantics |
| `fairness.yield` (debug) | wire_batch consumed, api_pending | terra §8 — starvation diagnosis |
| `projection.freshness` | object, from→to (`Fresh`→`Stale`), `StaleReason` | terra §7 — what invalidated freshness |
| `session.close` | `CloseCause` | catalog row 8 — the broadcast |

Two notes:

- **The local monotonic sequence / `RequestId` lives here, as terra allows
  (Stream3 ADR-6 / review §"No invented causal guarantees").** It is a tracing
  field, *not* a public causal API. The catalog-row-12 retraction stands; this
  just says where the diagnostics-only sequence is emitted.
- **With no subscriber installed these are no-ops** (`[src session.rs:16-18]`
  already notes this). The contract is the *vocabulary*, not a runtime cost.

This is small but it is the difference between a library whose contracts are
auditable only via the replay harness and one a human can debug live. `[inf]`

---

## 4. Making the conservative-refresh rule enforceable

Terra's Stream3 §7.1 is *intentionally stricter* than an attractive merge
algorithm: a complete-replacement event during a refresh defaults to `Stale`,
and "may be promoted to a safe post-snapshot `Apply` effect only after a recorded
tmux trace establishes the ordering property being relied on." This is the right
call (no shared revision → can't prove snapshot/event order). **But as written it
is aspirational**: nothing in the catalog *enforces* the "recorded trace" gate, so
a future catalog author can flip a `ProjectionEffect` to `Apply` on intuition.

**Contribution: an ordering-evidence annotation in `EventSpec`.** Make terra's
rule data, and make promotion an auditable change:

```rust
pub enum OrderingEvidence {
    /// Default: event ordering vs a snapshot is UNPROVEN. A refresh that observes
    /// this event publishes Stale, never Fresh-from-merge. (terra §7.1 default)
    Unproven,
    /// Promoted: a recorded tmux trace proves this event's effect composes
    /// safely after a snapshot. Carries the trace id for audit.
    ProvenPostSnapshot { trace: TraceId },
}
// in EventSpec:
pub ordering: OrderingEvidence,
```

`ProjectionStore`'s refresh reconciliation then consults `event.ordering`:
`Unproven` ⇒ `MarkStale`; `ProvenPostSnapshot { .. }` ⇒ `Apply` (with the trace
id logged in the `projection.freshness` span, §3). Promotion is a one-line
catalog change *gated on a committed trace* — exactly terra's intent, but now the
type refuses an unmotivated `Apply`. `[inf]`

This closes the loop between terra's §7 (the rule) and the catalog (the data the
rule consults). Without it, "conservative by default" is a convention a contributor
can silently violate.

---

## 5. Resource-limit ergonomics — layered defaults, not ten flat numbers

Terra's `ResourceLimits` (Stream3 §3) is ten `usize` fields:

```rust
max_wire_line_bytes, max_decoded_row_bytes, max_query_rows, max_query_bytes,
max_wire_inbox_items, max_api_inbox_items, max_handle_items, max_handle_bytes,
max_refresh_events, max_refresh_bytes
```

A consumer constructing this picks ten numbers. Get one too small and you get
spurious `ConsumerTooSlow`/`CollectionLimit` failures with no guidance. This is
the kind of configuration surface that makes a library feel hostile, and it
pushes the bounded-memory correctness goal into "users will copy a cargo-example
and hope." `[inf]`

**Contribution: derived-from-characteristics + named presets.** The caller names
a few *characteristic* quantities; the derived bounds are computed; presets cover
the common shapes.

```rust
pub struct SessionProfile {
    pub expected_panes: usize,        // characteristic: how big is a typical server?
    pub terminal_bytes_per_chunk: usize, // characteristic: output chunkiness
    pub patience: Patience,           // Minimal | Interactive | BulkExport
}
impl SessionProfile {
    pub fn minimal() -> Self;        // small server, lossy output ok
    pub fn interactive() -> Self;    // the controller default
    pub fn bulk_export() -> Self;    // one-shot enumerations; no watches
    pub fn limits(&self) -> ResourceLimits; // derive the ten fields
}
```

Two invariants the derivation preserves (so the caller cannot accidentally
construct an incoherent set):

- `max_handle_bytes ≥ terminal_bytes_per_chunk` (else every chunk overflows).
- `max_query_bytes ≥ max_query_rows × max_decoded_row_bytes` (else the row limit
  is unreachable and misleading).

`CollectLimit` remains a *tightening* of the session limits (terra §3), now
expressed as `CollectLimit::within(profile)` or an explicit row/byte cap that the
constructor clamps to the session's budgets. `[inf]`

This isn't a relaxation of terra's bounds — every limit stays finite and
declared. It's making the ten numbers *derivable* so the correctness property is
actually reachable by a normal caller.

---

## 6. Lifecycle — don't bake terminal death into the type

Terra's `Lifecycle { Attaching, Live, TearingDown, Dead }` is terminal at `Dead`,
matching today's `ControlSession::Drop`, which *kills the tmux child*
(`[src session.rs:388-403]`). That is correct for v1. **But it forecloses
re-attach**, and re-attach is a foreseeable interface-control need: a long-running
controller (status bar, daemon, LSP-like server) that survives a control-client
crash without losing the tmux session — because the tmux *server* outlives any
one `-C` client.

I am **not** proposing to design re-attach here (that is a Stream4 concern, and
it needs a probe into what tmux guarantees across re-attach). The contribution is
narrower and cheap: **don't make the type forbid it.**

```rust
pub enum Lifecycle {
    Attaching,
    Live,
    TearingDown,
    Dead { recoverable: Recoverability },   // was: just `Dead`
}
pub enum Recoverability {
    /// The tmux child died; the server may still exist. A future Reattaching
    /// phase is not precluded by this type. (v1 still treats this as terminal.)
    ControlClientGone { server_target: Option<Target> },
    /// Genuinely gone (server shut down, user declined reconnect). No re-attach.
    SessionGone,
}
```

v1 still treats `Dead` as terminal and `ControlSession` as single-use — no
behavior changes. But the type now *records* whether re-attach is conceivable,
so a later `Reattaching { target }` phase slots in without rewriting the enum's
callers. This is the same "make the foreseeable extension not impossible"
discipline the wave applied to streaming vs the batching boundary. `[inf]`

> `[probe-needed]` What tmux guarantees across a `tmux -C` re-attach (does it
> replay state? re-emit a startup block? preserve subscription/output config?)
> is an open experiment. Until probed, `recoverable` is informational only.

---

## 7. Coalescing is the `%output` default, not a "may"

Terra's Stream3 §5: "Adjacent retained chunks for the same pane may be coalesced
only before they are enqueued…". For the one genuinely high-volume, byte-heavy
stream, per-chunk `recv()`/`Delivery::Output` overhead is the dominant cost. A
controller rendering terminal output does not want a wake per tmux write; it wants
batched byte runs within its byte budget. "May" under-weights this.

**Contribution: coalescing is the `%output` default policy**, stated as a
contract:

- Adjacent retained chunks for the same pane, before enqueue and within the
  handle's byte budget, are coalesced into one `OutputItem::Chunk`. This is the
  common path, not an optimization a consumer opts into.
- Coalescing never crosses a `Gap`, a pane-id boundary, or another event type
  (terra's rule — affirmed and promoted to default).
- A consumer that wants per-write granularity (rare — a recorder/replayer) opts
  *out* via `SubscriptionSpec::coalesce(false)`. The opt-out is the exception.

This keeps the exact gap semantics (§5) intact — gaps still report
`dropped_decoded_bytes` — while making the hot path cheap by default. `[inf]`

---

## 8. The contracts this adds to the invalid-states catalog

Building on the converged 10-row catalog (`stream2-syn2.glm-5-2.md` §7), these
continuations make three more invalid states unrepresentable / enforceable:

| # | invalid state | mechanism (this doc) |
|---|---|---|
| 11 | single-threaded consumer cannot meet concurrent streams | `SessionBus` provides one multiplexed `recv()` over all handles (§0) — concurrent delivery does not require threads or async |
| 12 | a freshness rule violated silently | `OrderingEvidence::Unproven` defaults to `MarkStale`; promotion to `Apply` requires a committed trace id (§4) |
| 13 | an unbounded/illusory limit configured by accident | `SessionProfile` derives a coherent `ResourceLimits` preserving cross-field invariants (§5) |

(Terra's Stream3 already enforces several more — strict framing, byte limits,
exact gaps — via its own mechanisms; those are affirmed in §1, not duplicated
here. The original syn2 catalog row on causation stays *retracted*: the tracing
sequence in §3 is diagnostics-only, not a revival of the causal claim.)

---

## 9. Revised build sequence — the additions

Terra's Gate 0–5 (Stream3 §10) is adopted. This doc inserts the merged-bus into
Gate 1 (it is load-bearing for the thesis, §0) and adds acceptance lines.

- **Gate 0 (unchanged):** protocol observation fixtures; framing grammar accepts/rejects intentionally.
- **Gate 1 (add bus + taxonomy):** strict framing, attach phase, bounded reader/inboxes, blocking `recv`/`collect`, `Draining`, **`SessionBus` with `Delivery`**, the **unified `SessionError`** shape, one hand-authored reply plan.
  - *Add acceptance:* a single-threaded replay consumer observes a query row *and* an output chunk via `bus.recv()` with no threads spawned; `bus.recv()` terminates with `Delivery::SessionClosed` on `%exit`; a dropped bus-registered handle stops receiving deliveries (cancel via bus).
- **Gate 2 (add tracing + coalescing):** subscriptions, exact `Gap`, `OutputMode`, fairness; **`%output` coalescing on by default**; **the §3 tracing spans emitted**.
  - *Add acceptance:* a replay flood coalesces adjacent chunks within byte budget and never crosses a gap; the `output.gap` and `output_mode` spans carry the documented fields.
- **Gate 3 (unchanged):** catalog-backed pane schema; `MalformedRowPolicy`; availability resolved post-attach.
- **Gate 4 (add ordering-evidence):** `ObjectState::Fresh/Stale` with `StaleReason`; **`OrderingEvidence` annotation** gating `Apply` vs `MarkStale`.
  - *Add acceptance:* an `Unproven` complete-replacement event during refresh yields `Stale`; only a `ProvenPostSnapshot { trace }` event yields `Apply`; window-close does not overclaim pane-gone (terra §7.2).
- **Gate 5 (add lifecycle forethought):** catalog/availability expansion; generation; **`Lifecycle::Dead { recoverable }`** recorded (still terminal in v1); async adapter reuses blocking semantics.

---

## 10. Open questions

- **`[probe-needed]` tmux re-attach guarantees.** What state survives a `tmux -C`
  client death and re-attach? Does the new client get a startup block, and does
  it replay pane state? Gates §6's `recoverable` until this is known.
- **`[probe-needed]` `SessionBus` backpressure interaction with terra's §8.** The
  bus has one bounded queue; if the single-threaded consumer is slow, its bus
  queue fills. The per-handle overflow policies (Close/ReportGap/Latest) must
  apply *per source* even when deliveries share the bus queue — i.e. a slow
  consumer's `%output` should gap while its lifecycle subscription closes. The
  bus is a routing target, not a policy override; needs a prototype to confirm
  the per-source policy still holds under shared-queue delivery.
- **`[probe-needed]` bus + `execute_collect`.** A `collect` inside a bus-driven
  loop is awkward (it parks on one query). Likely the bus consumer uses
  per-row `Delivery::Query`, and `collect` is for the non-bus batch caller. Confirm
  the two skins don't need to compose.
- **Error taxonomy stability.** The §2 sketch is a shape, not a final enum; it
  needs the slice-1 prototype to confirm `CloseCause` carries enough and
  `QueryTerminal`/`SubTerminal` aren't lossy.

---

## 11. What explicitly not to do (additions)

- **Don't ship a blocking-per-handle core without the bus** (§0) — it forecloses
  the thesis for the common consumer.
- **Don't leave the error taxonomy implicit** (§2) — a scattered crowd of enums
  is the Rust maze the redesign should avoid.
- **Don't omit the tracing vocabulary** (§3) — the contracts are otherwise
  debuggable only via replay.
- **Don't let `OrderingEvidence` default to `Apply`** (§4) — that recreates the
  false-freshness bug terra's §7 exists to prevent.
- **Don't hand callers ten flat `usize` limits** (§5) — derive them.
- **Don't make `Lifecycle::Dead` silently terminal across the type** (§6) — record
  recoverability so re-attach isn't precluded by the type.
- **Don't make `%output` coalescing opt-in** (§7) — the hot path is the default.

(All of terra's Stream3 non-goals — concurrent queries, consumer-visible CIDs,
lossless object log, causal attribution, mandated async, decoder plug-in — remain
non-goals here too.)

---

## 12. References

**Source verified this session (`[src]`):**

- `ControlSession::Drop` kills the child (terminal death, no re-attach):
  `control_mode/session.rs:388-403`.
- Loose framing state `in_block: bool` (the thing terra §2 strict grammar
  replaces): `control_mode/parser.rs:29`.
- Existing `tracing` spans the observability contract (§3) builds on:
  `control_mode/session.rs:13-18,130,164,191`.
- The accidental consumer/pump concurrency the bus (§0) makes principled:
  `control_mode/session.rs:265-295`.

**Continuation artifacts:**

- [`stream3-continued.gpt-5-6-terra.md`](stream3-continued.gpt-5-6-terra.md) —
  terra's Stream3; the eight contracts this doc affirms (§1) and builds on.
- [`stream2-syn2.glm-5-2.md`](stream2-syn2.glm-5-2.md) /
  [`stream2-syn2.gpt-5-6-terra.md`](stream2-syn2.gpt-5-6-terra.md) — the converged
  syn2 architecture this continues.
- [`stream2-review.gpt-5-6-terra.md`](stream2-review.gpt-5-6-terra.md) — terra's
  review selecting the catalog+runtime baseline.

**Foundational:**

- [`stream.md`](stream.md) — the concurrent-streams thesis the `SessionBus` (§0)
  exists to make reachable single-threadedly.
- [`proposal2-syn.glm-5-2.md`](proposal2-syn.glm-5-2.md) — the transport-trait +
  replay idea terra's Stream3 §9 and this doc's §9 both assume.
