---
type: Design proposal
title: The integrated control registry — typed intent over one ordered tmux stream
description: A forward-looking design for tmux-interface-control as a built-in streamed control runtime. One pump owns protocol I/O and an integrated registry owns the single active reply decoder, queued typed queries, object-scoped event subscriptions, lifecycle, and backpressure policy. Consumers declare query or subscription intent and receive typed streams; they never select reply decoders. The design treats decoder/invocation coupling, subscription liveness, cancellation, and overflow as explicit invariants rather than caller obligations.
resource: .design/command/stream2.glm.md
tags: [architecture, streaming, registry, subscriptions, async, control-mode, schema, type-safety]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: current-control-transport
    title: "Current control-mode session, parser, command, notification, and output implementations"
    author: tmux-interface contributors
  - id: stream-shift
    title: ".design/command/stream.md — streams, not batches"
    author: ai:glm
---

# The integrated control registry

## Typed intent over one ordered tmux stream

`tmux-interface-control` is an interface-control system, not a command runner
that happens to have notifications. Its central abstraction must therefore be a
**built-in control runtime**: one long-lived pump reads tmux's ordered control
stream, owns all protocol state, and routes every line through an integrated
registry.

The consumer declares **intent**:

- run a known typed query;
- run a dynamic, schema-declared projection;
- watch a pane, window, session, or client;
- subscribe to selected event kinds.

The runtime owns the operational machinery:

- command-line serialization;
- the one active reply decoder tmux's protocol permits;
- FIFO dispatch of queued queries;
- event fan-out to object-scoped subscriptions;
- cancellation, lifecycle, and backpressure;
- the codecs selected for an invocation and tmux version.

Consumers receive **typed stream handles**, not callback registrations and not
decoder knobs. They never choose a parser that can disagree with the invocation
or schema. This is the application of "make invalid states unrepresentable" at
the layer where interface control actually lives: the pump registry.

This document supersedes the direction in [`stream.md`](stream.md) where that
document implied a consumer might own or select a reply decoder. Consumers must
meet streams; they must **not** compose wire protocol and decoder internals.

**Provenance:** current-state claims are `[src]`; the target architecture is
`[inf]`.

---

## 1. The starting point: a registry already exists, accidentally `[src]`

The current synchronous control session is already a small registry, but its
shape is hidden in local variables and its surface is batched:

```text
Parser.inflight: Option<BodySink>       one reply parser
session.current_tx: Option<Sender<_>>   one waiting caller
session.pending: VecDeque<Msg>          queued commands
Handler: Box<dyn Handler + Send>         one recipient for every event
```

`Parser` has exactly one `inflight` sink (`src/control_mode/parser.rs:28-48`).
The session's pump holds one `current_tx`, queues later jobs in a FIFO
`VecDeque`, and starts the next only after `%end` / `%error`
(`src/control_mode/session.rs:197-201,275-289`). `execute()` sends a job and
blocks on `recv()` until that block completes (`:351-384`). Notifications and
pane output are instead delivered synchronously to one callback handler
(`src/control_mode/command.rs:120-135`).

The module documentation already names the split:

> Blocks are replies to commands; notifications and pane output are an
> unsolicited stream. Blocks are never surfaced as events.

The defect is not that the system lacks routing state. It is that it leaves the
routing state **implicit, fragmented, and untyped**:

- the reply route is a size-one local slot rather than a registered query;
- the event route is one global callback rather than a subscription table;
- the decoder is embedded in a caller-supplied `Command` value;
- all reply rows are accumulated before the consumer can see any;
- no registry represents object liveness, cancellation, or queue ownership.

The target makes this existing, unavoidable state explicit and gives it one
owner.

---

## 2. Non-negotiable protocol facts `[src]`

The architecture should be ambitious about the API and modest about what tmux's
wire protocol permits.

### 2.1 One active reply is protocol-forced

tmux control mode has ordered `%begin…%end` blocks but no request id that comes
back with a reply. The current source correctly correlates replies by *send
order*: its module doc calls this "FIFO + tmux's own block serialization"
(`src/control_mode/session.rs:6-9`). Therefore:

- a session may have **one active reply-producing command**;
- later queries must be queued locally;
- a reply is associated with the active registration positionally, not by a
  protocol token;
- there is no useful goal called "out-of-order reply handling" for this socket.

The registry must model this honestly as `active_reply: Option<ReplyRegistration>`
instead of pretending that arbitrary concurrent query streams can be multiplexed.
The `Option` is a useful invariant: two active reply decoders are not merely
discouraged; the state cannot exist.

### 2.2 Events coexist with the active reply

The session carries both reply blocks and unsolicited output/notifications over
one ordered ingress stream. The current parser routes lines outside a block to
`Handler` and treats every line inside `%begin…%end` as a body line for the
in-flight sink (`src/control_mode/parser.rs:69-137`). The target must preserve
that ordered framing rather than assume it can route an event between arbitrary
body rows. A query and watches coexist on the same session; events are routed
whenever the protocol emits them outside the active body block. Thus the
meaningful concurrency is not "many replies at once." It is:

```text
one ordered reply stream
          +
many independent, long-lived event subscriptions
```

This is the interface-control shape. The registry must make it first-class.

### 2.3 Causality is not available for free

The stream has an ingress order, but tmux does not label an event as "caused by
query 41." A `split-window` reply and a `%window-pane-changed` notification may
be adjacent in ingress order; that is useful for diagnosis, but it is not proof
of causality. The API may attach a monotonic **local ingress sequence number**
to every routed item for tracing and ordering, but must never promise a causal
link the protocol does not provide.

---

## 3. The design call

> **The pump is built in. The registry owns decoders. Consumers declare intent
> and receive typed streams.**

This is deliberately not a framework in which callers pair an invocation with
an arbitrary `FromReply` implementation. That flexibility is a caller-created
protocol contract: it permits the exact invalid state the library exists to
prevent, such as sending a `list-panes` format whose second column is
`session_name` while decoding it as `window_index`.

The runtime instead makes one authoritative plan from declared intent:

```text
typed query or projection schema
                |
                v
        registered query plan
  invocation + schema + codec + decoder factory
                |
                v
  registry installs fresh decoder in active reply slot
                |
                v
        consumer receives Stream<Row>
```

No public operation accepts `(Invocation, Decoder)` as independent arguments.
The only way to receive `Stream<Pane>` is to declare a `Panes` query whose plan
the runtime knows produces panes. The only way to receive a dynamic projection
is to declare its schema, from which the runtime builds **both** the `-F`
format and its matching row codec.

This is not merely an ergonomic decision. It gives the compiler and registry
clear invariants to enforce.

---

## 4. The integrated registry

One pump owns one `ControlRegistry`. It is the protocol's single authority and
the only component allowed to touch a decoder or write an invocation to tmux.

```mermaid
flowchart LR
  tmux[tmux -C stdout] --> pump[Built-in pump]
  caller[Consumer intent] --> registry[ControlRegistry]
  registry --> queue[Queued query plans]
  registry --> active[Active reply registration]
  registry --> subscriptions[Subscription table]
  pump --> registry
  registry --> stdin[tmux -C stdin]
  active --> query_stream[Typed query stream]
  subscriptions --> event_streams[Typed event streams]
```

Conceptually:

```rust
struct ControlRegistry {
    // Protocol-forced single occupancy.
    active_reply: Option<ReplyRegistration>,
    queued_queries: VecDeque<QueuedQuery>,

    // Client-side fan-out and object affinity.
    subscriptions: SubscriptionTable,
    objects: ObjectIndex,

    // Session-wide controls derived from subscriptions.
    output_demand: OutputDemand,
    ingress_sequence: u64,
}

struct ReplyRegistration {
    query_id: QueryId,              // local diagnostic identity, not a tmux id
    plan: RegisteredQueryPlan,
    decoder: Box<dyn RegisteredDecoder>,
    delivery: QueryMailbox,
    disposition: ReplyDisposition,  // delivering | cancelling | draining
}
```

The actual implementation need not use these names or trait objects. The
important ownership boundary is fixed:

- **the registry**, not the caller, installs the decoder;
- **the registry**, not the caller, decides whether a line belongs to the active
  reply or to subscriptions;
- **the registry**, not the caller, keeps draining a cancelled block until
  `%end` restores the protocol slot;
- **the registry**, not the caller, tracks how output demand changes tmux's
  client flags.

### 4.1 Registry transitions

The pump is a small, explicit state machine. Its key transitions are:

| ingress or local action | registry transition |
|---|---|
| `query(Panes)` | validate/build plan; enqueue it; start immediately only if `active_reply` is `None` |
| query begins | install its fresh decoder in `active_reply`; write its internally encoded invocation |
| reply body line | drive the active decoder; publish its next typed row to that query's stream mailbox |
| `%end` | finish decoder; close query stream successfully; remove active registration; start next queued plan |
| `%error` | fail query stream; remove active registration; start next queued plan |
| consumer drops query stream | mark active registration cancelling; stop delivery; continue draining until `%end` or `%error` |
| event line | parse once; update object index; fan out only to matching subscriptions |
| subscription drops | unregister it; recompute output demand; disable output only when no output subscription remains |
| `%exit` / EOF | terminally close every query and subscription with one session-closed reason |

The result is a place where correctness can be audited. Today's equivalent
behavior is split among parser slots, session locals, an mpsc queue, and a
callback. The integrated registry makes the protocol contract visible.

---

## 5. Public surface: intent and handles, not decoders

The public API should read as an interface-control library. The caller names
what it wants; it receives an owned handle that is a stream and whose drop has a
defined cancellation meaning.

```rust
// Known fixed projection: the runtime selects the format and Pane decoder.
let mut panes = session.query(Panes::for_session(session_id));
while let Some(pane) = panes.next().await? {
    render_pane(pane);
}

// A watch is not a query and does not return a reply.
let mut output = session.watch(PaneOutputWatch::for_pane(pane_id));
while let Some(bytes) = output.next().await? {
    terminal.feed(bytes.data);
}

// General event subscription, filtered by kind AND affinity.
let mut layout = session.subscribe(LayoutChanges::for_window(window_id));
while let Some(change) = layout.next().await? {
    render_layout(change);
}
```

The methods may be named differently. The constraints matter:

- `query(Panes)` yields `QueryStream<Pane>`; it cannot yield window rows.
- `watch(PaneOutputWatch::for_pane(id))` yields `EventStream<PaneOutput>`; it
  cannot accidentally receive output from other panes.
- the query or subscription type determines the internal plan. A decoder type
  is never a caller concern.
- dropping a handle has a documented effect: unregister a subscription; or
  cancel delivery and drain an active reply.

### 5.1 A fixed query is an intent type

Illustrative only:

```rust
pub struct Panes {
    target: SessionId,
}

impl RegisteredQuery for Panes {
    type Row = Pane;

    // Crate-private: external callers cannot replace the schema or decoder.
    fn plan(&self, capabilities: &TmuxCapabilities) -> RegisteredQueryPlan;
}
```

`RegisteredQuery` should be sealed or its planning method crate-private. The
consumer owns the *intent value* and its eventual stream handle; the runtime
owns the plan, invocation encoding, row codec, decoder allocation, and
completion semantics.

This is the correct reading of "factored internally, integrated externally":
the machinery is separable *inside the runtime* so it is testable and reusable;
it is not a caller-side composition kit.

### 5.2 Dynamic projection is also intent

The raw/power-user path remains essential, but it is not `format(String)` on a
typed query. It is a schema declaration that the runtime can turn into matching
wire and decode behavior:

```rust
let projection = PaneProjection::fields([
    PaneField::Id,
    PaneField::SessionName,
    PaneField::Pid,
]);

let mut rows = session.query(ProjectedPanes::for_session(session_id, projection));
while let Some(row) = rows.next().await? {
    let id = row.get(PaneField::Id)?;
    let pid = row.get(PaneField::Pid)?;
}
```

The schema produces the format string and the decoder together. The caller has
selected a projection, but cannot select a decoder that disagrees with it. This
keeps the power-user and forward-compatibility use case without reopening the
format/decoder mismatch.

For a command or tmux format construct the crate genuinely does not understand,
the raw/untyped boundary must be visible in the type and name. Caller-supplied
decoding belongs **there**,
at the boundary of unknown behavior, not in the default path for known commands.

---

## 6. Schema is the type-safety bridge between typed and dynamic streams

The schema is the common source of truth for three things that must agree:

1. the requested tmux `#{…}` fields and their order;
2. the row codec (quoted fields, tabs, default output, or a future codec);
3. the typed fixed-row or dynamically projected value emitted to the consumer.

```text
PaneProjection / PaneSchema
      |                 |
      |                 +--> decoder factory
      +--> -F format --> encoder --> tmux
```

This is a stronger formulation than "do not let callers set `.format()` on a
typed query." It makes the invalid state impossible by coupling the two things
that must agree, rather than by amputating the long-tail use case.

### 6.1 Why `.format()` is real, and where it belongs

Users need arbitrary format capability for valid reasons:

- tmux exposes a long tail of format variables the crate has not modeled;
- a consumer may need three fields, not a 35-field diagnostic projection;
- tmux formats can compute values with conditionals and modifiers;
- a new tmux may expose a useful variable before the crate has a named query.

Those are not reasons to permit `.format("…")` on `QueryStream<Pane>`. That
would say "this stream yields `Pane`" while letting its field contract be
overridden from below. They are reasons to expose **dynamic projections** and,
at the true edge, **raw blocks**. The path is:

```text
fixed named schema      -> Stream<Pane>
dynamic declared schema -> Stream<ProjectedPaneRow>
arbitrary tmux text     -> Stream<RawLine>
```

Each capability has a type whose promise matches what it can know. No API lies
about a fixed `Pane` while accepting an arbitrary string that defines some other
row.

### 6.2 Streaming makes this mechanism primary

In a batch API, a named `Vec<Pane>` feels like the normal path and a dynamic
projection looks like an advanced exception. In an interface-control system,
the primitive is instead a **row stream governed by a schema**. The named
`Pane` query is the convenient fixed-schema projection; dynamic projection is
the same mechanism with a runtime field set; `collect` is merely a convenience
consumer of either stream.

This unifies the typed and flexible paths without exposing decoder composition.

---

## 7. Subscriptions, affinity, and object identity

The existing `Interest` type knows only event *kinds* (`output: bool` plus a
`NotificationSet`, `src/control_mode/command.rs:81-118`). Interface control
needs subscriptions that know both kind **and object affinity**.

```rust
// A client-side filter, applied by the registry after parsing an event once.
enum EventFilter {
    PaneOutput { pane: PaneId },
    PaneLifecycle { pane: PaneId },
    WindowLayout { window: WindowId },
    SessionRoster { session: SessionId },
    ClientLifecycle { client: ClientId },
    All(NotificationKinds),
}
```

The registry parses an incoming event exactly once, gives it an ingress
sequence, updates relevant object state, then fans it out to the matching
subscription mailboxes. A global `Handler` callback disappears from the public
surface; it is replaced by many independently owned stream handles.

### 7.1 Object handles are lifecycle-aware, not magic references

`PaneId`, `WindowId`, and `SessionId` are stable identifiers, but a `PaneId`
does not prove the pane exists at a later instant. tmux is concurrent with this
library; no Rust type can eliminate that remote race. The design must distinguish
what can be unrepresentable locally from what is a runtime fact:

- the registry must not retain a live subscription for an object it has already
  observed close — it terminates that stream with `Closed`;
- creating a watch for a known-closed object returns a typed
  `WatchError::AlreadyClosed` rather than a handle that silently receives
  nothing;
- creating a watch for an unknown object may be valid (the object can appear
  later) or may require an explicit `ExistingPaneId` established by a query;
  choose one policy deliberately rather than pretending `PaneId` proves
  liveness;
- a remote close after registration is communicated as a terminal lifecycle
  event / stream end, not a type error.

That is the honest application of "make invalid states unrepresentable" to a
distributed system: make local registry contradictions impossible; represent
remote races as typed runtime outcomes.

### 7.2 Output demand is derived from subscriptions

Current setup uses one global `refresh-client -f no-output` command when
`Interest::output` is false (`session.rs:124-157`). In the target, output demand
is a registry-derived reference count / set:

- first output subscription enables output before its stream is considered live;
- last output subscription disables it, where supported;
- an output subscription never accidentally affects unrelated notification
  subscriptions;
- capability differences are represented in the session capability model.

This is a small example of why subscriptions belong in the registry: session
configuration is a consequence of active consumer intent, not an immutable
constructor flag.

---

## 8. Delivery, cancellation, and backpressure

The registry controls an unbounded external producer (tmux). These policies are
part of the public contract, not transport trivia.

### 8.1 Query rows: never silently drop

A query stream's rows are its reply. Dropping one silently turns a successful
tmux command into a corrupt answer. Therefore a query mailbox must choose a
lossless-or-explicit-failure policy:

- use bounded delivery per query;
- if the consumer falls behind its declared bound, terminate its stream with a
  typed `QueryStreamError::ConsumerLagged`;
- mark the active registration draining, discard subsequent body lines, and keep
  reading until `%end` / `%error` restores the one active reply slot;
- never silently skip a row and continue as if the reply were complete.

An implementation may offer a deliberately blocking/lossless mode for a caller
that accepts stalling the entire ingress pump. That effect must be explicit:
because the transport is one ordered stdout stream, applying backpressure to the
active query can delay event dispatch too. There is no magical implementation
that is lossless, bounded, non-blocking, and immune to a non-reading consumer.

### 8.2 Events: isolate slow subscribers

Events are fan-out, so one slow watcher must not stall every other watcher or
the active reply. Each subscription has its own bounded mailbox and an explicit
overflow policy, for example:

```rust
enum EventOverflow {
    TerminateWithLagged,
    DropNewestWithMarker,
    DropOldestWithMarker,
    CoalesceLatest, // valid for state-like layout/roster changes, not terminal bytes
}
```

`PaneOutput` is terminal byte data and normally must not be coalesced. A lossy
policy must yield an explicit gap/lag marker so an emulator can resynchronize;
state-like notifications may be coalesced deliberately. The policy belongs to
the subscription intent, not as a global switch.

### 8.3 Cancellation has two meanings

- **Subscription cancellation:** dropping the handle unregisters it immediately.
  No future event may enter that mailbox.
- **Active query cancellation:** dropping the handle stops delivery immediately,
  but cannot free `active_reply` until tmux's `%end`/`%error` arrives. The
  registry enters `draining` state and consumes the remaining block. Only then
  may it start the next queued query.

This distinction is forced by the protocol and should be visible in state and
tracing. Treating both as "drop a receiver" is how late rows leak into the wrong
consumer or a cancelled reply steals the next query's block.

---

## 9. Invalid states and their homes

The point of this design is not that every runtime fact can be encoded in a Rust
type. The point is to give every invalid state one honest home:
unrepresentable local state, typed runtime outcome, or explicit raw escape
hatch.

| bad state | treatment |
|---|---|
| two reply decoders consume the same block | unrepresentable: `active_reply: Option<_>` has single occupancy |
| caller pairs a known invocation with the wrong decoder | unrepresentable: public API accepts typed intent / schema, never an arbitrary decoder |
| format order disagrees with its row parser | unrepresentable: one schema produces both format and decoder |
| `Stream<Pane>` contains a window row | unrepresentable: plan and stream row type are coupled inside the registry |
| a dropped subscription later receives an event | unrepresentable locally: unregister removes its mailbox before routing resumes |
| a cancelled query's late body row reaches the next query | unrepresentable locally: active registration stays draining until block terminator |
| consumer cannot keep up with output | typed runtime outcome: configured overflow policy yields lag/gap/termination, never silent loss |
| pane closes after a valid watch begins | typed runtime outcome: terminal lifecycle event / closed stream |
| caller needs unknown tmux syntax or unmodeled format computation | explicit raw boundary: `RawLine` / `RawBlock`, never a falsely typed `Pane` |

This table is the registry's test plan. If an implementation cannot point to
where a row or event is registered, routed, cancelled, or terminally closed, it
has an implicit state machine and has not met this design.

---

## 10. What this changes about command architecture

The command/reply work is not discarded; it gets a new ordering and a narrower
role.

### 10.1 Keep the useful separations, internalize them

The runtime still needs separable modules for:

- **invocation construction and safe control-line encoding**;
- **projection schema and version-aware field codecs**;
- **row decoder factories**;
- **framing and event parsing**.

But those are *runtime implementation modules*. A caller does not compose them.
The built-in pump creates a `RegisteredQueryPlan` from query intent and installs
its decoder. This preserves testability and code reuse without exporting the
wrong flexibility.

### 10.2 `execute_collect` becomes convenience, not foundation

There is still room for the simple API:

```rust
let panes: Vec<Pane> = session.query(Panes::for_session(id)).collect().await?;
```

It is useful, especially for short replies. The direction changes only its
place: `collect` consumes the primary row stream; it is not the primitive that
forces every consumer to wait for `%end`.

### 10.3 Raw commands remain, visibly raw

The catalog can retain a raw invocation / raw output path for tmux coverage and
future compatibility. It is not an alternative typed-query architecture. Its
return type marks the boundary (`RawLine`, `RawBlock`, raw status/error), and
caller-owned parsing is allowed only because the system has no semantic plan to
offer. The default known-command path is registry-resolved.

---

## 11. First design experiment

Do not start by porting 91 commands or by replacing every callback. Prove the
registry on the smallest slice that exercises all its claims:

1. Start one built-in pump with the new registry.
2. Register one fixed `Panes` query. It produces `QueryStream<Pane>` row by row;
   the caller receives the first pane before `%end`.
3. Register one `PaneOutputWatch` at the same time. Its output events continue
   while the query is active and are filtered to its pane id.
4. Drop the query stream before `%end`. Verify that the registry drains its
   block, sends no late rows to the dropped handle, and only then begins the
   next queued query.
5. Give the watcher a deliberately tiny mailbox. Verify its explicit lag policy
   does not block the query or an independent notification subscriber.
6. Exercise one dynamic `PaneProjection`, proving the schema emits matching
   format and decoder behavior without caller-selected decoders.

### Decision gate

Advance only if the prototype proves all of the following:

- the pump can deliver a query row before block completion;
- events and reply rows coexist without callback side channels;
- one active query is enforced without pretending to multiplex tmux replies;
- dropping/cancelling cannot misroute a late body line;
- a slow event consumer is isolated with a visible overflow outcome;
- fixed and dynamic schemas cannot produce a format/decoder mismatch;
- the caller never selects a decoder for a known query.

If any fails, revise the registry state machine before expanding query coverage.
Do not paper over a failed invariant with a bigger trait or an unbounded queue.

---

## 12. Deferred choices

These matter, but they should not obscure the direction:

- **Async runtime integration.** The public handles should be async-capable;
  whether the first implementation uses tokio, futures channels, or a runtime-
  neutral adapter is a packaging choice after the registry state machine works.
- **Object model depth.** Start with id-affine watches and lifecycle terminals.
  A cached live `Pane`/`Window` model is a later layer, not required to prove
  routing.
- **Code generation.** A generator should emit query plans, field schemas, and
  version metadata into this proven model. It must not choose the model.
- **Command catalog migration.** Keep raw catalog compatibility until enough
  registered query plans demonstrate the seam. Do not rewrite coverage as the
  first experiment.
- **Upstreaming posture.** Architectural direction comes first; compatibility
  strategy follows a working streaming slice.

---

## 13. What not to do

- Do not expose `(command, decoder)` composition as the normal API.
- Do not retain `execute() -> Reply` as the primary primitive; make it a stream
  collector convenience.
- Do not retain a global `Handler` callback as the public event surface.
- Do not allow typed queries to accept arbitrary `.format(String)`.
- Do not solve `.format()` by deleting dynamic projection or raw escape hatches.
- Do not claim a pane id proves remote liveness; model remote races as typed
  outcomes while making local registry contradictions impossible.
- Do not silently drop query rows or pane bytes under pressure.
- Do not chase multiplexed/out-of-order queries; tmux's ordered untagged reply
  protocol does not support them.
- Do not postpone this registry design until after a batch command refactor.
  The registry is the constraint the command architecture must serve.

---

## 14. References

Current control transport and event model, verified for this proposal:

- One mpsc-fed pump, FIFO correlation, one current reply sender, queued jobs,
  blocking `execute`: [`src/control_mode/session.rs`](/src/control_mode/session.rs)
- One in-flight body sink; line dispatch between reply body and handler:
  [`src/control_mode/parser.rs`](/src/control_mode/parser.rs)
- Current command/reply-plus-unsolicited-stream split, `Interest`, and one
  callback `Handler`: [`src/control_mode/command.rs`](/src/control_mode/command.rs)
- Parsed notification variants and kind-only interest mask:
  [`src/control_mode/notification.rs`](/src/control_mode/notification.rs)
- Pane output as raw terminal bytes keyed by pane id:
  [`src/control_mode/output.rs`](/src/control_mode/output.rs)
