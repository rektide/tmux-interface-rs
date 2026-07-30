---
type: Architecture continuation
title: Stream3 - protocol contracts for a bounded, attach-ready control session
description: Continuation of the converged Stream2 architecture. Resolves the remaining operational contracts: attach and capability negotiation, strict framing, byte limits, canonical blocking handles, exact output-gap semantics, output-demand transitions, conservative projection freshness, deterministic fairness, and bidirectional replay conformance.
resource: /.design/command/stream3-continued.gpt-5-6-terra.md
tags: [architecture, continuation, control-mode, streaming, protocol, backpressure, replay, capabilities]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: glm-converged
    resource: /.design/command/stream2-syn2.glm-5-2.md
    title: Stream2 converged synthesis - catalog plus runtime, honest projections, request-response as collect
    author: ai:glm-5-2
  - id: terra-converged
    resource: /.design/command/stream2-syn2.gpt-5-6-terra.md
    title: Stream-native tmux control with catalog-resolved handles
    author: ai:gpt-5-6-terra
  - id: source-parser
    resource: /src/control_mode/parser.rs
    title: Current control-mode framing parser
    author: project
  - id: source-session
    resource: /src/control_mode/session.rs
    title: Current control-mode session
    author: project
  - id: source-events
    resource: /src/control_mode/notification.rs
    title: Current control-mode notification payloads
    author: project
---

# Stream3 - protocol contracts for a bounded, attach-ready control session

## Purpose

[`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md) and
[`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md)
now agree on the architecture:

```text
SchemaCatalog                       SessionRuntime
immutable protocol knowledge         one mutable owner per tmux -C child
----------------------------         --------------------------------------
operations, codecs, availability    positional request slot and draining
formats and reply plans              bounded handles and subscriptions
event layouts/effects                output demand and lifecycle
                                     fallible object projections
```

The remaining risks are not competing top-level architectures. They are
unwritten operational contracts. Leaving them as implementation details would
recreate the present library's problems in a more sophisticated shape: an
unbounded line before it reaches a bounded queue, a capability check that occurs
after a command is sent, a reply parser that loses framing after one malformed
line, or an object projection marked fresh despite an ambiguous refresh race.

This continuation makes those contracts explicit. It adopts the new GLM
synthesis's corrected backbone and invalid-states discipline, then resolves the
holes still open in both syntheses.

## Decisions

1. `ControlSession::attach` returns a usable session only after startup framing,
   capability probing, and baseline output configuration complete. Application
   operations do not race the capability probe.
2. Framing is a strict, state-indexed grammar. A malformed transition, truncated
   line, or exceeded line limit closes the session with `ProtocolError`; it is
   never reinterpreted as a reply row.
3. Resource bounds include bytes, not just item counts. Every retained string,
   decoded row, queue, collection, refresh buffer, and output chunk is subject to
   an explicit limit.
4. The initial public core is blocking: `recv` plus bounded `collect`. Async
   streams are adapters over the same handles, not a competing API.
5. Output loss has an exact typed representation. It reports dropped chunk and
   decoded-byte counts and preserves stream ordering around the gap.
6. Output activation is a runtime state machine. A pane-output watch becomes
   ready only after tmux output is confirmed enabled; output prior to that point
   is intentionally outside the watch's contract.
7. Projection freshness is conservative. A stale projection may lack a prior
   snapshot. Refresh observations that cannot be ordered against the snapshot
   make the result stale, not freshly merged.
8. Runtime fairness is deterministic and replay-tested. It has an explicit
   processing budget, with terminal wire frames given priority.

## What The New GLM Synthesis Contributes

The new GLM continuation is useful because it accepts the important corrections
to its first synthesis instead of defending them:

- It adopts `SchemaCatalog` and `SessionRuntime` as distinct types rather than
  two names for one registry.
- It retains the stream-native core and `collect` as the request/response
  projection.
- It keeps the invalid-states table as a design and test discipline.
- It withdraws the claimed authoritative object map once confronted with events
  that contain only a broad invalidation or an object ID.
- It withdraws request-to-event causality because tmux supplies no request ID or
  revision in a notification.
- It adopts global bounded ingress and rejects per-subscriber blocking.

Those choices are all retained. The additions below are intentionally narrower:
they turn the remaining probes into state machines, types, limits, and replay
traces.

## 1. Attachment Is A Protocol Phase

Availability cannot reject unsupported operations before write unless the session
has capabilities before it accepts application operations. The previous ordering
placed probing after the streaming core and, in some slices, after
catalog-backed queries. That is backwards: the catalog cannot resolve a request
truthfully without the runtime capability snapshot.

### 1.1 Attach state machine

```text
Spawned
  -> DrainingStartupBlock
  -> ProbingCapabilities
  -> EstablishingBaseline
  -> Live
  -> TearingDown
  -> Dead
```

| State | Permitted wire work | Application operation behavior |
|---|---|---|
| `DrainingStartupBlock` | Consume the control client's initial `%begin ... %end` block | Not accepted. |
| `ProbingCapabilities` | Send and consume only catalog-defined probe invocations | Not accepted. |
| `EstablishingBaseline` | Configure known-safe baseline such as output-disabled mode when supported | Not accepted. |
| `Live` | User requests and runtime management requests | Resolve and submit normally. |
| `TearingDown` | Drain the active block or close transport | Refused with `SubmitError::Closing`. |
| `Dead` | None | Refused with `SubmitError::SessionClosed`. |

The synchronous constructor waits through the first four states:

```rust
pub fn attach(target: &Target, limits: ResourceLimits)
    -> Result<ControlSession, AttachError>;
```

The returned `ControlSession` is `Live`, has a `Capabilities` snapshot, and has
no in-flight startup management request. This is an intentional improvement over
the current construction path, which queues `refresh-client -f no-output` behind
the startup block and returns while the operation remains pending
([`session.rs`](/src/control_mode/session.rs)).

An eventual asynchronous constructor may expose an `AttachHandle`, but it must
not expose a session that accepts catalog-validated application work before its
capability snapshot exists.

### 1.2 Capability snapshot

`SchemaCatalog` supplies a small, explicit `CapabilityProbe` rather than a
special hidden decoder. The probe yields a typed snapshot:

```rust
pub struct Capabilities {
    pub tmux_version: TmuxVersion,
    pub output_control: Capability,
    pub extended_output: Capability,
    pub pause_continue: Capability,
    // Only catalog-relevant capabilities belong here.
}

pub enum Capability {
    Supported,
    Unsupported { reason: UnsupportedReason },
}
```

The available catalog is the intersection of:

```text
catalog declarations compiled into this crate
                intersect
capabilities observed from this tmux session
```

`QueryIntent::resolve` uses this intersection. An unavailable field, flag,
event, or operation returns `Unsupported` before it reaches the writer. A failed
probe makes attachment fail with `AttachError::Probe`; it does not silently
proceed with guessed support.

The exact tmux probe invocation is a dedicated live-tmux experiment and replay
fixture. It must not be inferred from the old feature flags. Capability probing
belongs before the first catalog-backed query, not at a later generation/codegen
gate.

## 2. Strict Framing Grammar

The existing parser holds a boolean `in_block` and treats every non-terminator
line while true as body ([`parser.rs`](/src/control_mode/parser.rs)). That is an
efficient current implementation, but it leaves the next architecture unable to
name an illegal transition. The stream runtime needs an explicit grammar because
the reply slot, draining, and terminal-handle behavior depend on it.

### 2.1 Framing states

```rust
enum FrameState {
    OutsideBlock,
    InBlock { owner: BlockOwner },
    Dead,
}

enum BlockOwner {
    Startup,
    CapabilityProbe,
    BaselineConfiguration,
    Request(RequestId),
}
```

The parser emits an item only after validating the transition. `SessionRuntime`
then owns what that item means for a request, subscription, or lifecycle.

| State | Accepted input | Result |
|---|---|---|
| `OutsideBlock` | `%begin` for the expected owner | Enter `InBlock`. |
| `OutsideBlock` | Known notification/output | Emit event. |
| `OutsideBlock` | Unknown `%name` notification | Emit `UnknownEvent` and invalidate the conservative global projection scope. |
| `OutsideBlock` | `%exit` or EOF | Enter `Dead`. |
| `OutsideBlock` | `%end`, `%error`, plain body, duplicate control marker | `ProtocolError::UnexpectedFrame`; enter `Dead`. |
| `InBlock` | `%end` | Emit successful completion; enter `OutsideBlock`. |
| `InBlock` | `%error` | Emit error completion; enter `OutsideBlock`. |
| `InBlock` | Any other valid-size line | Emit body bytes exactly as received. |
| `Dead` | Any input | Ignore only while transport shutdown drains; never route it to a handle. |

Two rules matter:

1. An event-looking line inside a block remains a body line. The current parser
   already has this behavior. Reclassifying it opportunistically would corrupt a
   reply whose data begins with `%`.
2. A line outside a block that is neither a known/unknown notification nor a
   legal block/lifecycle marker is not a row. Treating it as one would silently
   desynchronize positional request ownership.

Unknown `%name` notifications are distinct from arbitrary unframed bytes. The
former are a forward-compatible tmux extension point; they are surfaced for
diagnostics and conservatively stale relevant projections. The latter violate the
control-mode grammar and terminate the session.

### 2.2 Framing failure

The terminal error is typed and fan-outs once:

```rust
pub enum ProtocolError {
    UnexpectedFrame { state: FrameStateName, line: TruncatedLine },
    LineTooLong { observed_at_least: usize, limit: usize },
    TruncatedBlock,
    InvalidControlSyntax { line: TruncatedLine },
}
```

On a protocol error, the runtime enters `Dead`, closes the transport, and resolves
the active request, every pending request, and every subscription with a terminal
session/protocol error. It must not continue reading in hope that a future `%end`
will make positional routing safe again.

## 3. Resource Limits Bound Bytes And Items

An item-count-bounded queue is not memory bounded when one `String` can be
arbitrarily large. The current reader uses `BufRead::lines`, which constructs the
entire line before it enters the unbounded channel ([`session.rs`](/src/control_mode/session.rs)).
The next reader must enforce a line limit while reading.

```rust
pub struct ResourceLimits {
    pub max_wire_line_bytes: usize,
    pub max_decoded_row_bytes: usize,
    pub max_query_rows: usize,
    pub max_query_bytes: usize,
    pub max_wire_inbox_items: usize,
    pub max_api_inbox_items: usize,
    pub max_handle_items: usize,
    pub max_handle_bytes: usize,
    pub max_refresh_events: usize,
    pub max_refresh_bytes: usize,
}
```

The reader uses a limited `read_until(b'\n', ...)` implementation. It must abort
as soon as `max_wire_line_bytes` is exceeded, before allocating an unbounded line
or sending it to the wire inbox. The limit applies to encoded input bytes before
octal output decoding; decoded output and parsed rows receive their own limits.

| Resource | Bound | Full behavior |
|---|---|---|
| Wire line | `max_wire_line_bytes` | `ProtocolError::LineTooLong`; session dies. |
| Decoded row/output chunk | `max_decoded_row_bytes` | Registered reply: fail/drain query. Output: close/gap according to stream contract. |
| Query collection | row and byte budgets | `QueryError::CollectionLimit`; drain if still active. |
| Wire/API inbox | item capacities | Reader applies pipe backpressure; submitter gets `Busy`. |
| Handle queue | item and byte capacities | Run the handle's declared overflow policy. |
| Refresh buffer | event and byte capacities | Mark projection stale and stop buffering its refresh. |

`CollectLimit` is a caller-selected tightening of the session limits, never a
way to exceed them. Defaults should be intentionally finite. A caller with an
explicit bulk-export need chooses an appropriate session configuration rather
than receiving an accidental unlimited allocation.

## 4. Canonical Core Handle API

Earlier documents show `.next().await` examples while also proposing a blocking
core with optional async adaptation. That is two public APIs competing for the
same semantics. Choose one core now.

```rust
impl<Row> QueryHandle<Row> {
    pub fn recv(&mut self) -> Result<Option<Row>, QueryError>;
    pub fn collect(self, limit: CollectLimit) -> Result<Vec<Row>, QueryError>;
}

impl<Event> SubscriptionHandle<Event> {
    pub fn recv(&mut self) -> Result<Option<Event>, SubscriptionError>;
}

impl ControlSession {
    pub fn execute<Q: QueryIntent>(&self, query: Q)
        -> Result<QueryHandle<Q::Row>, SubmitError>;

    pub fn execute_collect<Q: QueryIntent>(
        &self,
        query: Q,
        limit: CollectLimit,
    ) -> Result<Vec<Q::Row>, QueryError> {
        self.execute(query)?.collect(limit)
    }
}
```

`recv` returns `Ok(None)` only for normal stream completion. Every error is
returned explicitly, and a handle is non-cloneable/single-consumer. Dropping a
handle queues cancellation; it does not immediately make the protocol slot free.

An optional feature may implement `futures_core::Stream` for an adapter around
these handles. That adapter has no independent queue, decoder, cancellation, or
terminal-error behavior. It only turns `recv` readiness into a pollable API.

This makes the primary Rust API usable by the crate's current synchronous users,
keeps `execute_collect` familiar, and prevents async support from forcing a
second transport design.

## 5. Exact Output Delivery Contract

`ReportGap` must specify what was dropped. "Gap" without units is not usable by a
terminal controller or recorder.

```rust
pub enum OutputItem {
    Chunk(PaneOutput),
    Gap {
        pane_id: PaneId,
        dropped_chunks: u64,
        dropped_decoded_bytes: u64,
    },
}
```

The runtime maintains one pending gap counter per output subscription and pane.
When its bounded queue cannot accept a chunk:

1. It increments `dropped_chunks` and `dropped_decoded_bytes`.
2. It does not retain the dropped payload.
3. Before the next retained chunk for that pane, it enqueues one `Gap` containing
   the accumulated count, then resets the counter.
4. If it cannot enqueue the gap and next chunk under the declared capacity, it
   closes the subscription with `SubscriptionError::ConsumerTooSlow`.

This preserves observation order:

```text
Chunk(A) -> Gap(dropped B, C) -> Chunk(D)
```

It does not claim byte continuity between A and D. Consumers can reset terminal
state, redraw from a snapshot, log the loss, or close themselves. The decoded
byte count, rather than wire-octal length, tells consumers how much terminal data
was lost.

Adjacent retained chunks for the same pane may be coalesced only before they are
enqueued and only if their combined decoded size stays within the queue's byte
budget. Coalescing must not cross a `Gap`, pane ID, lifecycle boundary, or order
relative to another event type.

`Latest` remains forbidden for byte output. It is valid only for an event type
whose documentation says that replacing intermediate values preserves its meaning.

## 6. Output Demand Is A State Machine

Pane-output subscriptions have tmux-level side effects, because the current
transport controls global output using `refresh-client -f no-output`
([`session.rs`](/src/control_mode/session.rs)). A counter alone does not define
the races. Use this state machine:

```rust
enum OutputMode {
    Disabled,
    Enabling { generation: u64, waiters: Vec<SubscriptionId> },
    Enabled,
    Disabling { generation: u64 },
}
```

| Event | `Disabled` | `Enabling` | `Enabled` | `Disabling` |
|---|---|---|---|---|
| First output watch | Submit enable; add waiter | Add waiter | Create ready subscription | Add waiter; schedule enable after disable completes |
| Additional watch | Not possible until enable starts | Add waiter | Create ready subscription | Add waiter |
| Watch dropped | No-op | Remove waiter; if empty, mark transition obsolete | Remove local subscription; if last, submit disable | Remove waiter; do not change wire transition |
| Enable succeeds | N/A | Create ready subscriptions if waiters remain; otherwise submit disable | N/A | Ignore obsolete generation |
| Enable fails | N/A | Fail waiters with `SubscribeError::OutputUnavailable` | N/A | Ignore obsolete generation |
| Disable succeeds | N/A | N/A | N/A | `Disabled`; if waiters arrived, immediately enable next generation |

An output watch has a distinct readiness boundary:

```rust
pub struct PendingOutputWatch { /* cancellation-safe setup handle */ }

impl PendingOutputWatch {
    pub fn wait_ready(self) -> Result<SubscriptionHandle<OutputItem>, SubscribeError>;
}
```

`watch_output` returns `PendingOutputWatch`. `wait_ready` completes only after
the enable management request has a successful reply and the local subscription
is installed. Output produced before that boundary is intentionally not captured.
This is more honest than returning a handle that looks live while tmux still has
output disabled.

The management requests use the same positional slot and `Draining` rules as
application requests. Every transition has a generation so a late response to an
obsolete enable/disable does not overwrite newer demand. `pause`/`continue`
notifications are observed and surfaced, but do not become flow-control semantics
until a live protocol experiment establishes exactly what tmux promises.

## 7. Conservative Projection Freshness

The previous `Unknown | Known(T) | Stale(T) | Gone` type cannot represent a stale
object before a first successful snapshot, because `Stale` requires a `T`. It
also makes a stale reason invisible. Replace it with:

```rust
pub enum ObjectState<T> {
    Unknown,
    Fresh(T),
    Stale {
        last_known: Option<T>,
        reason: StaleReason,
    },
    Gone,
}

pub enum StaleReason {
    Invalidation(EventKind),
    RefreshRace,
    RefreshOverflow,
    UnknownEvent,
    SessionInterrupted,
    CacheEvicted,
}
```

`Fresh` means only this:

> The last complete snapshot or complete replacement effect was observed without
> a subsequently observed ambiguous/invalidation event for this object scope.

It does not mean linearizably current tmux state. The name changes from `Known`
to `Fresh` to prevent callers from reading an unjustified distributed-systems
guarantee into the type.

### 7.1 Refresh reconciliation

Refresh uses subscription-before-query to avoid a blind local interval:

```text
install local object filter
        -> issue snapshot query
        -> buffer matching observations
        -> snapshot completes
        -> classify observations
        -> publish Fresh, Stale, or Gone
```

There is no tmux revision shared by the query reply and event stream. Therefore
the default rule is conservative:

| Observation during refresh | Published state after snapshot |
|---|---|
| No matching observation | `Fresh(snapshot)` |
| Direct confirmed removal for the object | `Gone` |
| Any invalidating, unknown, or incomplete event | `Stale { last_known: Some(snapshot), reason }` |
| Refresh buffer capacity exceeded | `Stale { last_known: Some(snapshot), RefreshOverflow }` |
| Session interruption | `Stale { last_known: current, SessionInterrupted }` |
| Complete replacement event | Default to `Stale` unless a live protocol test proves this event's order can be composed with this snapshot |

The last row is intentionally stricter than an attractive merge algorithm. A
complete event payload alone does not prove whether its state precedes or follows
the snapshot at the server. An event type may be promoted to a safe
post-snapshot `Apply` effect only after a recorded tmux trace establishes the
ordering property being relied on.

### 7.2 Gone is evidence-based

`Gone` is not a response to an unknown ID. An object becomes gone only with
direct evidence:

- A refresh returns a typed not-found result for that exact object.
- A notification explicitly identifies removal of that exact object kind.

`%window-close @window` makes the cached `WindowHandle(@window)` gone. It does
not prove each pane previously associated with that window is gone, because the
current event payload contains only the window ID. Associated pane projections
become stale or are invalidated until a query supplies evidence. An uncached or
never-refreshed ID remains `Unknown`, not `Gone`.

## 8. Deterministic Runtime Fairness

"Fairly service wire and API work" needs a schedulable meaning. Define two
classes:

- **Wire work:** parsed lines from tmux. `%end`, `%error`, `%exit`, and protocol
  errors are terminal frames.
- **API control work:** cancellation, handle drop, subscription changes,
  output-demand changes, shutdown, and new query submission.

The default scheduling contract is:

1. Process terminal wire frames immediately when dequeued; they break any normal
   wire batch.
2. Process at most `wire_batch_limit` non-terminal wire items consecutively.
3. If API control work is pending, process at least one item before accepting the
   next non-terminal wire batch.
4. Process cancellation before new submission when both are pending, so a
   dropped active request can enter `Draining` promptly.
5. Do not write a new request while the framing state owns any block.

`wire_batch_limit` has a finite default and a test-only override. It need not be
part of the stable public API. The replay suite drives it with a very small value
to prove that a sustained output flood cannot starve cancellation, and with a
larger value to prove behavior is independent of batching.

## 9. Bidirectional Replay Conformance

`ReplayTransport` is mandatory from the first streaming slice. Its scripts must
contain both inbound wire observations and expected outbound encoded invocations.
Testing inbound lines alone cannot prove that capability probes, output-mode
transitions, and FIFO routing were written in the correct order.

```text
expect write: capability probe
feed: %begin ... probe row ... %end
expect write: baseline output configuration
feed: %begin ... %end
expect write: list-panes invocation
feed: %begin ... first pane row ... %end
```

The replay conformance matrix adds these traces to the existing row-stream,
draining, EOF, and flood tests:

| Area | Required trace assertion |
|---|---|
| Attach | Startup block drains, probe writes before every application operation, failed probe returns `AttachError`. |
| Capabilities | Unsupported catalog intent performs no application write. |
| Framing | Duplicate begin, end while outside, body while outside, malformed control syntax, EOF in every block state, and overlong line all terminate deterministically. |
| Limits | Wire line, decoded row, collection byte budget, API inbox, wire inbox, handle queue, and refresh buffer limits all trigger their documented result. |
| Fairness | A flood of non-terminal output cannot starve active-query cancellation or a pending subscription change. |
| Output mode | First watch enables, last watch disables, enable failure fails waiters, final drop during enable creates no ready watcher, and stale enable responses cannot override a newer generation. |
| Output gap | Retained chunks appear in order around one accumulated gap with correct decoded-byte counts. |
| Refresh | Event before/during/after snapshot, direct removal, unknown event, and refresh overflow publish the documented freshness state. |
| Lifecycle | EOF, `%exit`, writer failure, and protocol error complete every active/pending/subscription handle exactly once. |

Replay does not replace live tmux fixtures. The live suite establishes the
control-mode behavior that replay encodes: actual capability probe syntax,
startup blocks, output activation, interleaving, and tmux-version differences.
Replay then makes every discovered invariant deterministic and cheap to regress.

## 10. Revised Build Sequence

The converged Stream2 gates remain right in broad order. This continuation
changes their prerequisites and acceptance criteria.

### Gate 0: protocol observation fixtures

Before public streaming APIs, record live tmux traces for startup, capability
probe, unknown notifications, output enable/disable, `%pause`/`%continue`, and
reply/event interleaving. Define `MaxWireLineBytes` behavior in the reader.

Pass only if every observed trace is replayable and the framing grammar accepts
or rejects it intentionally.

### Gate 1: attach-ready, replayed request stream

Implement strict framing, capability probing, bounded reader/inboxes, canonical
blocking query handles, `Draining`, and one hand-authored reply plan.

Pass only if attach returns `Live`; a row arrives before `%end`; `collect` uses
the same handle; cancellation drains before reuse; every terminal/error path
wakes every affected handle; and every byte/item limit is enforced.

### Gate 2: output watches under bounded demand

Implement subscription filtering, exact `OutputItem::Gap`, `OutputMode`, and
fairness scheduling. Keep normal event subscriptions immediately ready; make
output watches explicitly pending until output is enabled.

Pass only if output demand races, gap ordering, and slow-watcher isolation are
proven by replay and a live tmux fixture.

### Gate 3: catalog-backed pane schema

Model `ReplySpec`, `EventSpec`, availability, codec, malformed-row policy, and
projection effect for one pane reply family. Resolve typed and dynamic queries
only after the attach capability phase.

Pass only if unsupported intent writes nothing, changing fields cannot desync
format/decoder order, and existing malformed-row semantics are preserved by a
declaration and test.

### Gate 4: conservative object observation

Implement `ObjectState::Fresh/Stale` with stale-before-snapshot representation,
evidence-based `Gone`, and the conservative refresh table.

Pass only if every ambiguous refresh observation produces `Stale`, never `Fresh`,
and window removal does not overclaim pane removal.

### Gate 5: expand catalog and generated products

Migrate additional operations, options, events, and documentation generation.
Introduce canonical catalog serialization and a deterministic digest before
considering content-addressed graph identity. Async adapters remain optional and
must reuse the blocking handle semantics.

## Consequences

The Stream2 architecture is now operationally complete enough to begin a
prototype without hiding its most dangerous choices in implementation code:

- A session cannot be used before it knows what it supports.
- A malformed or overlong wire sequence fails loudly rather than silently
  reassigning rows.
- Bounded queues also bound memory per message.
- A gap tells output consumers exactly that continuity was lost.
- An object handle can be stale even when it has no snapshot, and can be gone
  only with evidence.
- Output activation and fairness are testable state machines, not informal
  background-thread behavior.

These decisions intentionally prefer visible uncertainty and explicit failure to
plausible but false guarantees. That is what lets a stream-capable control-mode
library stay correct under slow consumers, malformed input, multiple tmux
clients, and the high-volume terminal-output cases it is meant to support.
