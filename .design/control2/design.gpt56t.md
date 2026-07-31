---
type: Draft design act
title: "Demux-first control runtime: a bounded, protocol-correct transport core"
description: Selects the next control-mode act: replace positional reply ownership with a bounded command-number ledger, preserve strict framing and the catalog/runtime split, and prove the transport beneath the existing synchronous API before adding the independent async-mailbox and projection surfaces.
resource: /.design/control2/design.gpt56t.md
tags: [control-mode, runtime, command-number, pipelining, framing, sans-io, bounded, draft-act]
status: draft
generated: { by: ai:gpt56t, at: 2026-07-31T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-31
sources:
  - id: orientation
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land - where the control-mode design stands, and what is open"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol: what we actually work with"
    author: ai:glm-5-2
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: "Current single-slot sans-IO line dispatcher"
    author: project
  - id: current-session
    resource: /src/control_mode/session.rs
    title: "Current synchronous control-mode transport"
    author: project
  - id: prior-runtime-contracts
    resource: /.design/command/stream3.glm-5-2.md
    title: "Stream3 load-bearing operational contracts and minimum slice"
    author: ai:glm-5-2
---

# Demux-first control runtime

## Mandate

Build the next control-mode slice around tmux's command number. A reply is
owned by the command number on its `%begin`/`%end`/`%error` framing, not by the
one request which happens to be at the front of a local queue. The runtime may
therefore have a bounded number of written commands awaiting replies.

This is a **transport act**, not the whole control-mode redesign. It establishes
the protocol-correct routing core under the current synchronous `execute` API,
with a deliberately small internal handle seam. The schema catalog, typed row
streams, subscriptions, output demand, and projections build on this core; they
do not need to be rebuilt before it exists.

The first implementation must remain usable by current command types. Breaking
the public API before the protocol core is replay-proven would combine an
unnecessary consumer migration with transport risk.

## Assessment

The two control2 references change the priority of the work.

1. The existing `Parser` deliberately discards the correlation token tmux
   supplies, then `ControlSession` reproduces that limitation as one
   `inflight` sink and an unbounded `pending` queue
   ([`parser.rs`](/src/control_mode/parser.rs#L25-L63),
   [`session.rs`](/src/control_mode/session.rs#L197-L217)). This is a local
   implementation choice, not a protocol restriction.
2. The protocol proof is sufficient to use the number as a ledger key: the
   startup block establishes a baseline; every submitted protocol command has
   one ordered reply block; notifications do not occur inside one
   ([`tmux-protocol.md`](/.design/control2/tmux-protocol.md#L78-L145),
   [`tmux-protocol.md`](/.design/control2/tmux-protocol.md#L147-L173)).
3. The older operational contracts survive, but their mechanism changes.
   Cancellation after write must retain a wire entry until its terminator, but
   it is no longer a session-wide `Draining` state which prevents all later
   writes. It is one ledger entry whose body is discarded.
4. The proposed two-sided sans-IO model is useful, but it is a separate
   decision from correct reply routing. A waker/condvar mailbox creates a
   second concurrency protocol with lost-wakeup and ownership obligations. It
   should not delay, or be hidden inside, the command-number correction.
5. Likewise, an immutable `SchemaCatalog` and honest projections remain the
   destination. The first transport slice only needs an internal
   `ReplyPlan`/`BodySink` boundary compatible with today's `Command` trait.
   Catalog-generated plans can replace that compatibility boundary later.

The appropriate next act is therefore neither "add async" nor "generate the
catalog." It is **make the wire ledger real, bounded, and replayable**.

## Decisions

### 1. Assign command numbers locally, after the startup block

The runtime learns the startup block's number `S` from its `%begin`. After its
matching `%end`, the next protocol command it emits is assigned `S + 1`, then
`S + 2`, and so on. It inserts the ledger entry **before** exposing the command
to the driver for writing.

```rust
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct CommandNumber(u64);

struct ReplyEntry {
    delivery: ReplyDelivery,
    sink: Box<dyn BodySink + Send>,
    accepted_permit: Option<AcceptedPermit>,
    wire_permit: WirePermit,
    body_bytes: usize,
}

enum ReplyDelivery {
    Live,
    Discard { reason: DiscardReason },
}
```

`CommandNumber` is not a caller-visible request ID and must never be reused
after a process restart. It is an internal connection-local correlation key.

The invariant is simple:

```text
for every command written to this control client,
there is exactly one ReplyEntry keyed by its expected command number
until its matching %end or %error is consumed.
```

A `%begin` for a number absent from the ledger, a terminator whose number does
not equal the current block's number, an arithmetic overflow, or a command
number discontinuity is a `ProtocolError` and terminates the session. There is
no safe local resynchronization rule.

### 2. Bound the written-command window, but do not serialize it

`SessionLimits::max_wire_blocks` limits the number of commands that have been
assigned a command number and handed to the driver but have not reached
`%end`/`%error`. It defaults to **8** and may not be zero. Eight is not a claim
that tmux processes eight commands concurrently; tmux processes one control
client serially. It is a finite latency-hiding window that is large enough to
exercise the real protocol mechanism while remaining easy to reason about.

The remaining transport limits are explicit rather than accidental properties
of allocation or channel implementation:

```rust
struct SessionLimits {
    max_pending_requests: usize,
    max_wire_blocks: NonZeroUsize,
    max_line_bytes: usize,
    max_reply_body_bytes: usize,
    reader_inbox: ByteQueueLimit,
}
```

Every body line is charged to its `ReplyEntry` before its `BodySink` sees the
line. Exceeding `max_reply_body_bytes` terminalizes that request with
`ResponseTooLarge`, changes its delivery to `Discard`, and retains its
`WirePermit` through the matching terminator. With the wire-window limit, this
also bounds aggregate retained reply-body input. The cap is necessary even for
the synchronous compatibility API: many current typed commands collect body
rows into a `Vec`.

The scheduler may write while:

```text
written_and_unterminated < max_wire_blocks
```

It preserves FIFO order among accepted user commands. The driver preserves the
order of `WriteCommand` actions it receives. Internal attach commands use the
same ledger, but attach is a barrier: no application command is admitted until
the probe has finished.

The window is a wire-resource limit, not the entire admission limit. Two
separate credits prevent cancellation from creating an accounting hole:

| Credit | Held from | Released at | Purpose |
|---|---|---|---|
| `AcceptedPermit` | successful API admission | normal terminal result, or local retirement on cancellation/overflow before reply completion | bounds pending user work and live consumer state |
| `WirePermit` | command number allocation just before driver dispatch | matching `%end` or `%error`, or session death | bounds ledger entries and discarded reply bodies |

When a written query is dropped, its consumer may be terminalized immediately
and release `AcceptedPermit`; its `ReplyEntry` stays `Discard` and retains the
`WirePermit` until tmux's terminator. Thus dropped callers cannot leak memory
or let an arbitrary number of reply bodies accumulate, yet they do not block
unrelated commands merely because the old positional model had one slot.

The total accepted-pending queue is independently bounded. Moving a request
from the API inbox to `pending` transfers, rather than releases, its
`AcceptedPermit`. A bounded inbox followed by an unbounded `VecDeque` remains
forbidden.

### 3. Preserve the one active block, separate from many pending replies

Tmux serializes reply blocks even when commands are pipelined. The runtime has
many ledger entries but exactly one currently framed body:

```rust
enum FramingState {
    AwaitingStartup,
    OutsideBlock,
    InBlock { command_number: CommandNumber },
    Dead,
}
```

On `%begin`, look up the entry by its number and enter `InBlock`. Body lines go
only to that entry's sink. On `%end` or `%error`, finish that entry, remove it,
release its `WirePermit`, and return to `OutsideBlock`.

The important distinction is:

```text
one active reply block     -- tmux wire fact
many awaiting reply blocks -- bounded local ledger fact
```

The former does not imply the latter must be one.

### 4. Replace global draining with per-entry discard

Cancellation has two cases.

| Cancellation point | Runtime action |
|---|---|
| Before a command number is allocated | remove it from `pending`; report local cancellation; release `AcceptedPermit`; write nothing |
| After allocation or after a `%begin` | mark its `ReplyEntry::delivery` as `Discard`; terminalize its consumer once; retain the entry and `WirePermit`; discard body through the matching terminator |

`Discard` is not an error-recovery mode, and it is not a parser state. It is
the delivery policy of one known command number. Other ledger entries may be
written or completed while it awaits its own reply block.

This preserves the old design's safety intent: a late reply never reaches a
different caller. It removes only the false consequence that a cancelled reply
must monopolize the entire session.

### 5. Make the runtime core sans-IO; defer a generic consumer mailbox

`SessionCore` owns protocol lifecycle, permits, the command-number ledger, and
the routing of framing events. It performs no reads, writes, sleeps, thread
creation, or channel waiting. A driver supplies input and drains actions:

```rust
impl SessionCore {
    fn submit(&mut self, request: PendingRequest) -> Result<(), SubmitError>;
    fn cancel(&mut self, request: RequestKey);
    fn push_line(&mut self, line: &[u8]);
    fn writer_result(&mut self, result: WriterResult);
    fn transport_closed(&mut self, error: TransportError);
    fn take_action(&mut self) -> Option<RuntimeAction>;
}

enum RuntimeAction {
    WriteCommand {
        command_number: CommandNumber,
        bytes: Vec<u8>,
    },
    Deliver { request: RequestKey, item: DeliveryItem },
    Diagnostic { event: ProtocolDiagnostic },
    Close { error: SessionError },
}
```

The exact names are illustrative. The ownership boundary is not: only the core
mutates the ledger, and only a driver owns the child stdin/stdout.

The first driver is synchronous and may retain a reader thread plus a
state-owning pump. It must use bounded communication and capped line scanning;
the current unbounded channel and `BufRead::lines()` are not carried forward
([`session.rs`](/src/control_mode/session.rs#L146-L184)). A writer failure is a
session failure. A partial command line leaves the remote command sequence
unknowable, so it is not a per-request error.

This act deliberately does **not** define a `Notify` trait, store
`std::task::Waker`, or publish an async `Stream` implementation. The future
mailbox layer receives `Deliver` actions and can be designed independently
against an already-correct core. The blocking `execute` compatibility adapter
continues to use a bounded per-request channel and `collect` semantics.

### 6. Parse framing structurally and preserve protocol bytes until the sink

The current parser mixes framing, reply routing, and notification dispatch.
Split those responsibilities:

```text
line bytes
  -> FramingDecoder (syntax and OutsideBlock/InBlock grammar)
  -> SessionCore (ledger lookup, delivery, lifecycle)
  -> reply sink or notification dispatcher
```

`FramingDecoder` parses `%begin`, `%end`, and `%error` as complete headers,
including timestamp, command number, and flags. It treats all other lines in a
valid block as body bytes, including lines beginning with `%`. Outside a block,
it delegates notification decoding. It does not own a reply sink and cannot
silently discard a framing violation.

The parser rejects:

- `%end` or `%error` while outside a block;
- a syntactically valid nested `%begin`;
- a terminator with a different command number from the open `%begin`;
- malformed framing header fields; and
- EOF with an open block, through the core's terminal transport path.

Unknown notifications become `RuntimeAction::Diagnostic` values outside a
block, which the first synchronous driver records through `tracing`. They are
not reply rows. A syntactically non-framing line that happens to start with `%`
inside a block remains a body line.

### 7. Treat attach as an explicit command-number barrier

The startup reply is a real framed reply but has no local ledger entry before
its `%begin`. The attach state is:

```text
Spawned
  -> AwaitingStartupBegin
  -> DrainingStartup(number = S)
  -> ProbingCapabilities(number = S + 1)
  -> Live(next_command_number = S + 2)
```

`ProbingCapabilities` begins with one version query, such as
`display-message -p "#{version}"`, using the ordinary ledger and framing path.
The capability snapshot is available before `Live`, so catalog availability can
later be resolved as compiled declarations intersected with observed
capabilities. The first implementation may use the snapshot only for tracing
and feature selection, but it must establish the barrier now.

Any startup framing error, startup `%error`, probe `%error`, malformed version,
EOF, or write failure terminates attach. The session never exposes a
submission-capable state without a command-number baseline and capability
snapshot.

### 8. One outgoing action means one reply-producing tmux command

The ledger's arithmetic depends on this unit. An internal `Invocation` must
represent exactly one control-mode command with exactly one reply block. It is
encoded by trusted command builders or catalog entries, not by accepting an
arbitrary compound tmux command line.

`execute_raw` and command-sequence syntax are out of this act. They need a
separate grammar and reply-count contract before they can enter the same
transport. This is a correctness boundary, not a missing convenience method.

## Public transition

The first code slice retains:

```rust
session.execute(command) -> Result<Command::Reply, Error>
```

Concurrent callers of `execute` may now have up to
`max_wire_blocks` commands pending remotely. Each still receives precisely its
own typed reply, in tmux's submission order. Existing `Handler` notification
delivery remains available during the migration.

The implementation introduces an internal request control record so a future
`QueryHandle` can cancel and stream rows without changing transport ownership.
It is not necessary to expose that handle until the catalog provides a typed
row plan. A public raw `Stream<String>` would create a second API to retract;
do not add it as a bridge.

## Implementation boundary

Organize the replacement by responsibility rather than extending
[`session.rs`](/src/control_mode/session.rs) into another all-knowing pump:

```text
src/control_mode/
  protocol/
    framing.rs       # header grammar and FramingDecoder
    notification.rs  # existing typed notification decoding, moved only if useful
  runtime/
    core.rs          # SessionCore, lifecycle, permits, ledger, RuntimeAction
    request.rs       # request control and reply-entry delivery state
    sync_driver.rs   # child process, bounded reader/writer plumbing
  session.rs         # small compatibility facade: attach/new/execute/Drop
```

Moving the current notification module is optional; its public path must not
change merely to satisfy this layout. `parser.rs` becomes a compatibility shim
only if that materially eases migration; otherwise it is replaced by the
`protocol` module in the same change.

## Proof sequence

The act is accepted only after replay and live-tmux evidence cover the following
traces. No projection or subscription work starts before the core passes them.

| Trace | Required observation |
|---|---|
| Startup baseline | startup `%begin S` and `%end S` make the probe expect `S + 1`; `Live` exposes `S + 2` as next |
| Two pipelined typed commands | the driver receives two writes before either terminator; replies route to their original sinks |
| Long reply then short reply | command B is written while A's body is open; A's entire block completes before B begins; both replies remain correctly owned |
| Cancelled first reply | A is `Discard` after write; B is written and later delivered; A's rows never reach B; A's terminator frees only A's wire credit |
| Pending cancellation | a cancelled request with no assigned number is never written and releases its acceptance credit |
| Reply error | `%error ... N ...` terminates only entry N with the tmux error and frees its credits |
| Reply-body limit | a reply exceeding `max_reply_body_bytes` becomes `Discard`, reports `ResponseTooLarge`, and holds only its wire credit until its terminator |
| Unknown command number | `%begin` for an absent N closes the session and fails all remaining requests once |
| Mismatched terminator | `%end` for M while block N is open closes the session; it is not delivered as a body row |
| Notification boundary | a notification outside a block reaches the existing handler; a percent-prefixed non-frame line inside one reaches the active body sink |
| Bounded admission | when both accepted and wire limits are saturated, new work receives `Busy`; no hidden unbounded pending queue exists |
| Writer failure | failure before or during write closes the session and terminalizes every ledger entry exactly once |
| Oversized line | capped scanning fails before allocating more than the configured maximum and closes the session |

The replay driver records both actions and inbound lines. It must assert command
numbers on outbound actions, not only decoded reply values; otherwise a test can
accidentally pass while the ledger has assigned an incorrect key.

Run the existing protocol probes from
[`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) against the
supported tmux range before claiming that the command-number assumptions hold
beyond tmux 3.6. Add the command-number and midstream cases as integration tests
that use the crate's driver, rather than retaining them only as Python evidence.

## Deferred work

This act has sharp edges on purpose. The following remain explicitly deferred:

- The generic sync/async mailbox and its waker/condvar notification protocol.
- Public row-stream and subscription handles.
- Dynamic output demand and `%output` coalescing policy.
- Object-scoped subscription algebra.
- Projection storage, `ObjectState`, and refresh-fence evidence.
- Schema catalog generation and replacement of compatibility `BodySink`s.
- Re-attach semantics after `Dead`.
- Any performance claim for a window larger than one; benchmark window sizes
  after correctness is established.

The decision to defer does not discard these requirements. It removes them from
the critical path of proving the protocol foundation they all require.

## Consequences

This design accepts a modest amount of new internal state: a framing decoder,
a command-number ledger, two distinct resource credits, and a synchronous
driver boundary. In return, it removes the central false invariant from the
current transport: that the next `%begin` must belong to the one locally
installed sink.

It also produces a clean next decision point. Once the runtime core can accept
and discard independently keyed reply blocks under bounded replay, the next act
can design consumer mailboxes and typed row streams without also needing to
answer how the wire is correlated. That is the correct seam between transport
truth and consumer ergonomics.

## References

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) - orientation,
  carried-forward contracts, and the open sans-IO seam.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) - framing,
  command-number, pipelining, and notification guarantees.
- [`parser.rs`](/src/control_mode/parser.rs) - current single-slot parser which
  discards command numbers.
- [`session.rs`](/src/control_mode/session.rs) - current unbounded FIFO pump
  and blocking compatibility surface.
- [`stream3.glm-5-2.md`](/.design/command/stream3.glm-5-2.md) - the surviving
  bounded-resource, strict-framing, and replay contracts.
