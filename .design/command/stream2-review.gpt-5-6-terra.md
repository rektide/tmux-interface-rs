---
type: Architecture review
title: Review of the Stream2 syntheses
description: A recommendation to adopt the catalog-plus-runtime design, with selected contributions from the stream-native registry synthesis and explicit rejections where tmux protocol semantics cannot support the claimed guarantees.
resource: /.design/command/stream2-review.gpt-5-6-terra.md
tags: [architecture, review, control-mode, streaming, request-response, schema, backpressure]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: catalog-runtime
    resource: /.design/command/stream2-syn.gpt-5-6-terra.md
    title: Streaming control sessions with a catalog and a runtime registry
    author: ai:gpt-5-6-terra
  - id: unified-registry
    resource: /.design/command/stream2-syn.glm-5-2.md
    title: Stream2 synthesis - one stream-native core, req/res as its projection
    author: ai:glm-5-2
  - id: runtime-registry
    resource: /.design/command/stream2.glm.md
    title: The session is a registry
    author: ai:glm
  - id: schema-substrate
    resource: /.design/command/stream2.m3.md
    title: The registry is the substrate
    author: ai:m3
  - id: transport-source
    resource: /src/control_mode/session.rs
    title: Current control-mode transport
    author: project
---

# Review of the Stream2 syntheses

## Recommendation

Adopt [`stream2-syn.gpt-5-6-terra.md`](/.design/command/stream2-syn.gpt-5-6-terra.md)
as the architecture baseline:

```text
immutable, reusable protocol knowledge     mutable, per-child coordination
---------------------------------------     --------------------------------
SchemaCatalog                              SessionRuntime
  operation/event schemas                    one reply slot and FIFO
  layouts, codecs, availability              stream handle routing
  generated format/decoder products          subscription table
  version/capability resolution               projection cache and lifecycle
```

Adopt selected mechanisms from
[`stream2-syn.glm-5-2.md`](/.design/command/stream2-syn.glm-5-2.md), but do
not adopt its claim that the static catalog and dynamic runtime are one
registry, nor its claims of an authoritative lossless object model or
request-to-event causal attribution.

This is not a choice between a request/response library and a streaming
library. The runtime primitive is a bounded row stream. A conventional request
and response is the bounded collection of that stream. That gives ordinary
callers a direct `Vec<Row>` convenience path while allowing large replies,
output watches, and object lifecycles to remain incremental.

## Why Terra Is The Base

The two syntheses agree on the important direction:

- Control mode permits one positional reply block at a time, but not one stream
  at a time.
- Reply body lines should reach callers before `%end`.
- Notifications and pane output require independently cancellable,
  object-scoped subscriptions.
- Registered operation, format, codec, and decoder are one contract and should
  not be independently selected by the caller.
- The existing unbounded reader-to-pump channel is not an adequate output policy.

Terra is the stronger baseline because it converts those principles into
enforceable boundaries and declines guarantees that the wire cannot provide.

### Separate concepts that have opposite lifetimes

GLM-5.2's static schema graph and dynamic runtime ledger have useful
relationships, but they are not one module merely because one consumes the
other.

| Property | `SchemaCatalog` | `SessionRuntime` |
|---|---|---|
| Lifetime | Build-time or process-shared | One `tmux -C` child session |
| Mutability | Immutable after construction | Mutated for every line and API operation |
| I/O | None | Owns the pump, writer, and lifecycle |
| Core tests | Catalog fixtures and generated layouts | Scripted reply/event traces and cancellation races |
| Failure | Unknown/unsupported operation | EOF, `%exit`, overload, decoder failure |
| Consumers | Code generation, docs, linting, runtime | One attached controller client |

Naming both `Registry` invites exactly the dependency mistakes the architecture
is intended to prevent: a code generator needing a tmux process, or a session
runtime exposing content identity and catalog update mechanics. Terra's
`SchemaCatalog` and `SessionRuntime` make the seam obvious.

The runtime can still hold an `Arc<SchemaCatalog>` and resolve every submitted
intent against its session capabilities. The relationship is composition, not
identity.

### Correct cancellation semantics

Dropping a query receiver cannot immediately free the next reply slot. Tmux will
continue to send body lines until `%end` or `%error`, and replies have no request
identifier. Releasing the slot early permits a remaining body line from request
A to be decoded as a row of request B.

Terra's explicit state is the right model:

```rust
enum ActiveRequest {
    Idle,
    AwaitingBegin(RequestState),
    Streaming(RequestState),
    Draining { request: RequestId, terminal: TerminalState },
}
```

The transition on cancellation or consumer overflow is:

```text
Streaming(A) -- receiver dropped or full --> Draining(A)
Draining(A) -- %end or %error --> Idle --> start next queued request
```

The decoder and row receiver are retired at the first transition. The framing
parser continues to consume the rest of the block, but those rows have no
delivery destination. This is stronger than saying an epoch "frees the slot":
the protocol slot is unavailable until the terminator arrives, irrespective of
what local delivery generation is current.

The current implementation already demonstrates why this matters. It keeps one
in-flight sink and starts the next pending job only after a completed block in
[`session.rs`](/src/control_mode/session.rs). The new architecture should retain
that wire discipline while exposing each decoded row incrementally.

### Bounded memory is a correctness requirement

Terra names three separate places that need bounds:

1. The reader-to-runtime wire inbox.
2. The submitted-request FIFO.
3. Every query and subscription handle queue.

These are independent limits with different owners and failure modes. A bounded
subscriber queue alone does not prevent an unbounded wire backlog. A bounded
wire queue alone does not prevent unlimited callers from queuing requests. A
bounded query queue alone does not protect the event fan-out.

The selected policy is deliberately fail-loud:

| Source | Full behavior | Why |
|---|---|---|
| Wire inbox | Stop reading and apply pipe backpressure | Prefer a bounded process over an unbounded allocation. |
| API inbox | Return `SubmitError::Busy` | A caller owns retry policy. |
| Query row queue | End with `QueryError::ConsumerTooSlow`, then drain | Blocking the pump would stall framing and all events. |
| Lifecycle/layout subscription | Close the subscription | An omitted state event invalidates the view. |
| Pane-output subscription | Emit typed `OutputGap` | Output loss is possible under overload, but never silent. |
| Replaceable telemetry | Keep `Latest` | Only valid where the type declares intermediate observations disposable. |

In particular, `Latest` is not a correct default for terminal byte chunks. A
dropped chunk can cut an escape sequence, line, or application protocol frame.
If a consumer accepts loss, it must receive a typed gap and decide whether to
reset its terminal emulator, redraw a view, or stop watching.

### Projection state must express uncertainty

The GLM designs make an attractive promise: snapshots plus all event deltas fold
into an authoritative, lossless object map. The current tmux notification
surface does not support that promise. Several events carry only an identifier
or broad invalidation; there is no shared revision that lets the client prove a
snapshot and subsequent events form one linearizable state.

The selected projection model is therefore:

```rust
enum ObjectState<T> {
    Unknown,
    Known(T),
    Stale(T),
    Gone,
}
```

This is not a weaker user experience. It lets applications distinguish:

- No snapshot has yet been obtained.
- A snapshot is known to remain valid under the events understood so far.
- A usable last value exists, but a refresh is needed before making a decision.
- The object is known to be removed.

`observe_pane` should install the local affinity filter before submitting a
snapshot query, buffer matching events until the reply finishes, and reconcile
them afterward. Any notification it cannot interpret, session restart, buffer
overflow, or ambiguous query/event ordering marks the projection `Stale`. It
must not label that state `Known` merely because it has a recent value.

This preserves the useful object-handle goal from GLM while avoiding a false
replica guarantee.

### No invented causal guarantees

GLM-5.2 proposes attaching a local epoch to an event and treating it as a
causal link to the request that caused it. That is useful observability metadata
but not evidence of server causality. Tmux notifications do not contain the
request ID, revision, actor, or causality token necessary to distinguish:

- an event caused by this client's command;
- an event caused by a different attached client; and
- a delayed consequence of an earlier server action.

The chosen design may record a local `RequestId` and monotonic observation
sequence in tracing. It must describe them as diagnostics only. A caller needing
certainty should issue and validate a subsequent query, or wait for a future tmux
capability that supplies a real revision/correlation token.

## Contributions To Take From GLM-5.2

The GLM-5.2 synthesis has several contributions that should become explicit
parts of the selected design rather than merely influences.

### 1. Make stream-native wording the product-level decision

Take the reframe that the row stream and event stream are the core product, and
that collection is a projection rather than a second request/response system.
This should be the opening premise and implementation test:

```rust
let stream = session.execute(ListPanes::all())?;
let panes = stream.collect(CollectLimit::default())?;
```

The two expressions must use the same `ResolvedQuery`, reply producer, request
slot, framing path, error model, and capacity limits. `collect` is not allowed to
call a legacy `execute() -> Vec<_>` path. Otherwise batch and stream behavior
will drift: one may apply a capability check, cancellation semantics, or decoder
fix that the other misses.

This contribution has a practical acceptance test: make a replay trace where the
first row arrives before `%end`; verify that a streaming client observes it
immediately and `collect` returns the exact same rows and terminal error.

### 2. Add a transport trait and replay transport

GLM-5.2 carries forward a valuable idea from the earlier command architecture:
the session runtime should be driven by a narrow control transport boundary, and
a replay transport should use the same boundary as live tmux.

The selected design should add this to its first vertical slice. The exact
surface need not be public initially, but it should support:

```rust
trait ControlTransport {
    fn send(&mut self, invocation: EncodedInvocation) -> Result<(), TransportError>;
    fn recv(&mut self) -> Result<TransportLine, TransportError>;
    fn close(&mut self);
}
```

`ChildTransport` owns tmux stdin/stdout. `ReplayTransport` returns a scripted
sequence of response lines, notifications, EOF, and write failures. The runtime,
framer, reply producer, queues, and handle terminal behavior must be identical
under both transports.

This is more than a test convenience. It gives the hard guarantees executable
without timing-sensitive live tmux tests:

| Replay trace | Required assertion |
|---|---|
| `%begin`, two rows, `%end` | The first row is observable before `%end`. |
| Query A cancellation, stale body lines, `%end`, query B body | No A row is ever delivered to B. |
| `%error` after a row | Query closes with the documented terminal error. |
| `%output` flood plus a reply | Slow watcher overflows locally; reply framing still progresses. |
| EOF with active and queued requests | Every handle gets exactly one terminal session error. |
| Unknown notification | Framing remains synchronized and projections become stale only when scope is identifiable. |

The transport remains an internal seam until a real alternate transport exists.
It should not become a premature public abstraction requiring downstream
implementations to satisfy undocumented protocol invariants.

### 3. Use a schema graph as the catalog's internal model

Take GLM-5.2 and M3's insight that commands, reply layouts, variables, options,
and event payloads are related declarations. `SchemaCatalog` should not be a
collection of unrelated per-module maps.

The graph needs only the relationships that make the protocol contract explicit:

```text
OperationSpec --produces--> ReplySpec --uses--> RowLayout
OperationSpec --requires--> Availability
EventSpec --has-payload--> EventLayout
EventSpec --affects--> ProjectionEffect
DynamicField --belongs-to--> RowLayout
```

This graph is how one definition generates a `-F` layout and the matching row
producer. It can also generate documentation, fixed typed query wrappers, and
dynamic field validation later. The graph must model codec and error policy, not
only names and Rust types:

- q/shlex output is not tab-delimited output.
- A default tmux report is not a generated `-F` record.
- A single buffer is not one row per line.
- Existing malformed-row behavior is semantic and must be captured deliberately.
- Version-sensitive rendering can be referenced by a schema entry, but remains a
  tested hand-authored hook when tmux changes flag meaning.

Do not require CIDs to ship the graph. A deterministic catalog digest is enough
to identify generated input and diagnose mismatched artifacts. Introduce content
addressing only when catalog distribution, external pinning, or cross-language
interoperability demonstrates a concrete need.

### 4. Progress toward version-as-data

Take the direction of replacing scattered version guards with data carried by
the catalog. A field, event, flag, or operation should have an availability
declaration and produce a typed unsupported result before an unsupported
invocation is written.

The transition must be incremental:

1. Retain the current build's compile-time maximum catalog. It establishes what
   typed code and decoders are actually present.
2. Add a small, independently tested tmux version/capability probe on attach.
3. Resolve `Availability` against the intersection of compiled and observed
   capabilities.
4. Move a single end-to-end operation, including its format fields and event
   availability, to catalog data.
5. Retire compile-time guard sites only after their availability has a tested
   catalog replacement.

Do not claim that version metadata can generate every renderer. Some tmux flags
change semantic interpretation across versions. Those differences belong in
explicit rendering functions selected through availability data, with fixtures
for every supported behavior.

### 5. Preserve the invalid-states catalog as executable specifications

GLM-5.2's table of invalid states is a strong review tool. Terra's invariants
should be organized as a conformance suite that tests the following promises:

| Promise | Mechanism | Minimum test |
|---|---|---|
| One active request | `ActiveRequest` state machine | Two submitted queries are written in FIFO block order. |
| No wrong parser pairing | Catalog creates invocation layout and reply plan together | Reordered dynamic fields decode by selected field identity, never position alone. |
| No late-row leak | `Draining` before slot reuse | Cancel A, feed A rows and end, then B; B receives only B rows. |
| No use after session exit | Lifecycle terminal transition | `%exit` wakes active, pending, and subscribed handles. |
| No silent event loss | Explicit per-stream overflow result | Force every policy's queue overflow in replay. |
| No false fresh projection | `Stale` state | Incomplete event and reconciliation overflow both invalidate freshness. |
| No hidden unbounded queue | Capacity is constructor input | Test every queue's full behavior. |

The table should never say a state is "unrepresentable" where it is merely
unlikely. For example, a projection can be stale; the type should represent that
fact rather than pretend the runtime eliminated it.

### 6. Keep lazy, object-scoped observation

Take GLM-5.2's rejection of an eager list-everything model. `observe_pane(%5)`
should not require enumerating every pane, window, session, option, and client at
attach time. Lazy targeted snapshots make a watcher of one pane proportional to
one pane.

This remains compatible with an optional explicit `session.refresh_all()` for a
UI that wants a broad baseline. The difference is that full discovery is a caller
choice, not an unavoidable attach cost.

### 7. Retain raw access at the edge

Keep the GLM-5.2 raw-line escape hatch:

```rust
let mut lines = session.execute_raw(invocation)?;
while let Some(line) = lines.next()? {
    application_specific_decode(line)?;
}
```

This preserves the useful flexibility of caller-selected decoding without
offering `execute(invocation, decoder)` for registered operations. The latter
permits a known invocation and an incompatible parser to be joined silently. Raw
lines make the boundary explicit: the library guarantees framing and lifecycle;
the application owns semantic decoding.

## Contributions Not To Take

### One name for static and dynamic registries

Do not use a single `Registry` type or describe both modules as one registry in
the public architecture. The relationship is meaningful, but the lifetime and
ownership split is more important than the shared word.

### Lossless and unbounded internal object state

Do not rely on an unbounded event history or call a partial notification fold
authoritative. State transitions may be small, but the evidence for those
transitions is still incomplete. `Stale` is the correct bounded-memory,
truthful-state answer.

### Local epochs as tmux causality tokens

Do not claim that a local request epoch proves that an observed event resulted
from that request. It establishes only client observation order. Retain it for
diagnostics if useful, not as a public semantic guarantee.

### `Latest` for pane output

Do not describe terminal output as telemetry whose old chunks are worthless.
Output is a byte sequence. Its loss semantics must be a gap or explicit closure,
not an invisible replacement of old bytes by new bytes.

### CIDs, remote catalog updates, and schema subscriptions as prerequisites

Do not let content-addressing or remote registry synchronization delay the
streaming core. They are possible future catalog affordances, not dependencies
of query draining, bounded queues, or object-scoped subscriptions.

## Final Shape

The selected architecture is therefore:

```text
typed query / dynamic schema / raw invocation / subscription intent
                              |
                              v
                         SchemaCatalog
                  validates availability and resolves
                  Invocation + ReplyPlan + EventPlan
                              |
                              v
                         SessionRuntime
       single reply slot | FIFO | draining | lifecycle | queue bounds
       subscription table | output demand | staleable projections
                              |
                  +-----------+-----------+
                  |                       |
                  v                       v
            QueryHandle<Row>      SubscriptionHandle<Event>
                  |
                  v
     collect(limit) for ordinary request/response callers
```

This retains GLM-5.2's central product insight, stream-native control with
request/response as a first-class convenience. Terra supplies the sharper
engineering boundaries: separate immutable knowledge from mutable session
state, make overload observable, drain before reuse, distinguish cache freshness
from truth, and avoid claims tmux cannot substantiate.

The first implementation gate should therefore include the replay transport,
one streaming `list-panes` query, bounded collection, one pane-output
subscription with an overflow gap, and cancellation-draining verification. The
catalog graph, availability expansion, and object projections can then grow on a
runtime whose protocol behavior is already proven.
