---
type: Operational architecture design
title: "Stream3 - executable session runtime: permits, transitions, and evidence"
description: Defines the operational contract left open by the converged Stream2 design: finite resource accounting, admission and cancellation linearization, reader/writer ownership, output-demand transitions, terminal delivery, and the evidence required before a projection can claim Known.
resource: /.design/command/stream3.gpt-5-6-terra.md
tags: [architecture, control-mode, streaming, runtime, state-machine, backpressure, cancellation, projections, replay]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: converged-synthesis
    resource: /.design/command/stream2-syn2.glm-5-2.md
    title: Stream2 converged synthesis - catalog + runtime, honest projections, req/res as collect
    author: ai:glm-5-2
  - id: parallel-converged-synthesis
    resource: /.design/command/stream2-syn2.gpt-5-6-terra.md
    title: Stream-native tmux control with catalog-resolved handles
    author: ai:gpt-5-6-terra
  - id: stream2-review
    resource: /.design/command/stream2-review.gpt-5-6-terra.md
    title: Review of the Stream2 syntheses
    author: ai:gpt-5-6-terra
  - id: command-foundation
    resource: /.design/command/proposal2-syn.glm-5-2.md
    title: Command architecture - make the code a projection of the metadata
    author: ai:glm-5-2
  - id: current-session
    resource: /src/control_mode/session.rs
    title: Current synchronous control-mode session
    author: project
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: Current control-mode framing parser
    author: project
  - id: current-notifications
    resource: /src/control_mode/notification.rs
    title: Current typed notification surface
    author: project
---

# Stream3 - executable session runtime: permits, transitions, and evidence

The two [`stream2-syn2` designs](/.design/command/stream2-syn2.glm-5-2.md) converge on the
strategic architecture: immutable `SchemaCatalog`, session-owned
`SessionRuntime`, row streams with bounded collection, subscriptions, explicit
`Draining`, and fallible projections. That decision is sound and is **not
re-litigated here**.

This document specifies the operational behavior that the converged design
names but does not yet fully pin down:

- what "bounded" means across the whole session rather than per queue;
- exactly when a request is accepted, cancelled, written, and retired;
- who owns blocking stdout and stdin, including wake-up and shutdown behavior;
- how output enable/disable coexists with the single positional reply slot; and
- the evidence that permits `ObjectState::Known` rather than merely `Stale`.

The result is intended to be executable against a replay transport. It is a
state-machine specification for the first `SessionRuntime` slice, not a new
schema or code-generation proposal.

**Provenance legend:**

- `[src]` is verified against the current crate source.
- `[inf]` is a design decision.
- `[probe-needed]` needs a focused tmux experiment before its protocol plan is
  encoded.

---

## 1. Decision in one screen

1. **An accepted request owns a finite permit until it is terminal or is
   cancelled before writing.** A bounded channel by itself is not enough: work
   moved from the API inbox into `pending` must remain counted. `[inf]`
2. **The runtime is a three-worker topology:** a stdout reader, a stdin writer,
   and one state-owning runtime loop. The reader and writer may block; the
   runtime never blocks on either one. All inter-worker paths are bounded.
   `[inf]`
3. **Cancellation is a monotonic shared fact, not only an inbox message.** A
   dropped handle cancels a request even when the runtime has not yet dequeued
   its submit message. A wake-up merely makes that fact prompt. `[inf]`
4. **Terminal delivery has a reserved control slot.** A full data queue cannot
   prevent `ConsumerTooSlow`, `SessionClosed`, or an output gap from reaching
   the handle. `[inf]`
5. **`Known` means a complete snapshot with no contradictory locally observed
   event during its refresh fence.** It is not linearizable server truth. Any
   relevant event observed while refreshing, or after a snapshot, makes the
   value `Stale` unless it is an explicit removal, which makes it `Gone`.
   `[inf]`
6. **Output demand is a coalesced internal state machine, not a refcount plus a
   pair of ad-hoc commands.** A watcher becomes live only after the enable
   operation succeeds, and its first delivered output is after an explicit
   local observation boundary. `[inf]`

The existing implementation already has one positional command/reply slot,
but it uses an unbounded `mpsc::channel`, puts blocking stdin writes in the
pump, and gives the current `VecDeque` no capacity. It therefore establishes
the protocol ordering but not these resource or cancellation guarantees
([`session.rs`](/src/control_mode/session.rs#L146-L217),
[`session.rs`](/src/control_mode/session.rs#L265-L318)). `[src]`

---

## 2. Scope and non-claims

This design retains these settled constraints:

- `SchemaCatalog` resolves registered intent to an invocation and a fresh reply
  plan. Callers never pair a known operation with an arbitrary decoder.
- Tmux reply blocks are positional. At most one operation that expects a block
  may be written at a time.
- Body rows arrive incrementally; `collect` is a convenience over the public
  query-handle path.
- Events and pane output are independent of the reply block, but are not
  independent of resource limits.
- No local request ID or observation sequence proves that an event was caused
  by a request.

In particular, this document does **not** promise any of the following:

- concurrent control-mode reply blocks;
- a lossless in-memory history of pane output;
- remote cancellation of an invocation that tmux has already begun to process;
- a linearizable replica of tmux state; or
- an async-runtime mandate.

The current parser confirms the wire constraint: it has one `inflight`
`BodySink`, directs body lines to it while in a block, and completes it only at
`%end` or `%error` ([`parser.rs`](/src/control_mode/parser.rs#L25-L64),
[`parser.rs`](/src/control_mode/parser.rs#L117-L138)). `[src]`

---

## 3. One finite session budget

"Every queue is bounded" is insufficient. It permits an unbounded aggregate
when a request leaves one bounded queue for another, or when one event is copied
to many per-handle queues. `SessionRuntime` therefore receives one immutable
budget at construction.

```rust
pub struct SessionBudget {
    pub api_inbox: QueueBudget,
    pub wire_inbox: QueueBudget,
    pub writer_inbox: QueueBudget,
    pub accepted_requests: usize,
    pub subscriptions: usize,
    pub delivery: QueueBudget,
    pub projection_entries: usize,
    pub projection_bytes: usize,
    pub tombstones: usize,
    pub max_line_bytes: usize,
}

pub struct QueueBudget {
    pub items: usize,
    pub bytes: usize,
}
```

`QueueBudget` limits both entries and charged bytes. An item-only capacity is
not enough for `%output`; one queued item can hold an arbitrarily large byte
array. The reader uses capped scanning: it holds at most `max_line_bytes + 1`
uncommitted bytes while looking for a newline and emits a line-limit fault as
soon as that bound is crossed. An oversized line therefore never becomes an
unbounded `String` or runtime message. The fault closes the session. The present
`BufRead::lines()` reader has no such limit
([`session.rs`](/src/control_mode/session.rs#L159-L184)). `[src]` + `[inf]`

### 3.1 Budget ownership

| Resource | Owner | Full behavior |
|---|---|---|
| API inbox | submitting caller | `SubmitError::Busy`; no handle is returned |
| Accepted-request permits | request lifecycle | no more submissions are accepted; a request remains counted in `pending`, active work, or drain |
| Wire inbox | stdout reader | reader blocks, applying OS-pipe backpressure |
| Writer inbox | scheduler | contains at most the one selected positional operation; scheduling waits |
| Handle delivery | runtime and each mailbox | the declared query/subscription overflow policy runs, using the terminal control slot if needed |
| Aggregate delivery | runtime | per-handle policy runs before an event can make total queued delivery exceed the session budget |
| Projection store | projection store | evict inactive nonterminal entries to `Unknown`; never silently retain an unbounded history |
| Tombstones | projection store | evict oldest inactive tombstone to `Unknown`; `Gone` is scoped to retained session evidence, not eternal identity truth |

The global delivery budget matters because an event matched by 100 subscriptions
is 100 allocations. A per-subscription maximum only bounds each recipient, not
the session total. `[inf]`

### 3.2 Admission is permit transfer

Before it publishes a request message, `ControlSession::execute` performs the
following linear sequence:

1. Resolve the intent against `SchemaCatalog` and session capabilities. An
   unsupported operation fails before reserving resources or writing tmux.
2. Acquire one `RequestPermit` from `accepted_requests`. If unavailable, return
   `SubmitError::Busy`.
3. Construct the handle mailbox, shared `RequestControl`, and a `SubmitQuery`
   message that owns the permit.
4. `try_send` that message to the bounded API inbox.
5. If sending fails, return the permit and report `Busy` or `SessionClosed`.
   If it succeeds, return the handle.

The request is **accepted** at step 4, not when it later reaches the wire. Its
permit is moved intact from API inbox to `pending`, active work, and finally
terminal cleanup. There is no uncounted `VecDeque` behind a bounded channel.

The FIFO guarantee is the order in which the single runtime consumes accepted
messages, not wall-clock order among simultaneous calls from multiple threads.
That is the only ordering the channel can actually establish. `[inf]`

`subscribe` follows the same protocol, using a `SubscriptionPermit` from the
`subscriptions` budget and a `RegisterSubscription` message. If registration
cannot enter the API inbox, it returns its permit and reports `Busy` or
`SessionClosed`; no handle is returned. If the handle drops before registration
is consumed, its shared cancellation fact makes the runtime discard the message
without inserting a subscription. If it drops after insertion, the runtime
removes the entry, releases its permit and delivery credit, and no later event
may enter its mailbox. Output subscriptions add the demand transitions in §7,
but do not get a different admission or cancellation contract. `[inf]`

### 3.3 Cancellation before and after writing

Every query has a shared monotonic control record:

```rust
enum RequestDisposition {
    Accepted,
    CancelledBeforeWrite,
    Written,
    DeliveryRetired,
    Terminal,
}

struct RequestControl {
    cancel_requested: AtomicBool,
    disposition: AtomicU8,
    // A bounded/coalesced runtime wake is separate from this fact.
}
```

Dropping `QueryHandle` sets `cancel_requested` before attempting a best-effort
runtime wake. It must not depend on enqueueing another unbounded cancellation
message. A coalesced cancellation set has at most one entry per accepted
request; an already-full control inbox is itself evidence that the runtime will
wake and inspect that set. `[inf]`

`SubscriptionHandle` uses the same shape: `cancel_requested` is visible before
the runtime receives a deregistration wake. This covers ordinary event
subscriptions as well as output watches; it is not an output-only rule.

The writer atomically claims a `WriteRequest` and samples `cancel_requested`
before its first byte. If cancelled, it reports `NotWritten`; otherwise it first
publishes `RequestDisposition::Written` and only then starts the write. This
partitions cancellation exactly: cancellation before the claim is local,
cancellation after `Written` may not stop tmux, and no interval is left
ambiguous between those two cases. `[inf]`

The observable rule is deliberately asymmetric:

| Moment cancellation is observed | Runtime action | Remote side-effect claim |
|---|---|---|
| Before writer takes the work | remove from `pending`, complete locally, release permit | invocation is never written |
| In writer inbox, before bytes are written | writer reports `NotWritten`; runtime completes locally | invocation is never written |
| After any bytes are submitted to stdin, before `%begin` | retire delivery but retain positional ownership in `AwaitingBegin` | tmux may execute it; no cancellation claim |
| During a reply block | terminalize local delivery, enter `Draining`, discard to terminator | tmux may already have completed side effects |
| After `%end` or `%error` | handle is already terminal | no additional effect |

This rule is material for `execute_raw`: raw invocation is allowed to be
effecting. A caller that needs completion evidence must retain its handle until
the normal terminator. Even then it learns that tmux completed its reply block,
not that a later event was caused by that command. `[inf]`

---

## 4. Worker ownership and bounded transport topology

The current pump owns both parser state and stdin; a slow stdin write prevents
it from consuming its unbounded input channel. Stream3 separates blocking I/O
from state mutation while retaining exactly one state owner.

```mermaid
flowchart LR
    Caller[ControlSession clones] -->|bounded API inbox| Runtime
    Reader[stdout reader worker] -->|bounded WireItem inbox| Runtime
    Runtime -->|capacity 1 WriteRequest| Writer[stdin writer worker]
    Writer -->|bounded WriteResult inbox| Runtime
    Runtime -->|capacity 1 shutdown latch| Supervisor[child supervisor]
    Tmux[tmux -C] --> Reader
    Writer --> Tmux
    Supervisor -->|kill / wait| Tmux
    Runtime --> Mailboxes[query and subscription mailboxes]
```

### 4.1 The three owners

- **Reader worker:** owns `ChildStdout` and is the only blocking reader. It uses
  capped scanning rather than `BufRead::lines()`: `fill_buf`/`consume` scans
  incrementally, copies at most `max_line_bytes + 1` bytes into an in-progress
  buffer, and faults before appending byte `max_line_bytes + 1`. It then frames a
  bounded-size line into `WireItem` and blocks on the bounded wire inbox when
  necessary. EOF, read failure, and line-limit failure are terminal wire items
  followed by reader closure.
- **Writer worker:** owns `ChildStdin` and is the only blocking writer. Its
  inbox has capacity one because the scheduler never selects a second positional
  operation while one is pending. It reports `Written`, `NotWritten`, or
  `WriteFailed` with the operation ID.
- **Runtime worker:** owns lifecycle, framing state, permits, `pending`, active
  work, subscription table, output demand, and projections. It never calls a
  blocking `read` or `write`.
- **Child supervisor:** owns the remaining `Child` process handle after stdout
  and stdin are transferred to the reader and writer. It waits on one bounded,
  idempotent shutdown latch. On `Terminate` it kills the child when needed,
  waits for it, and drops worker endpoints so blocked read/write workers unwind.
  The runtime's `Dead` transition uses `try_send`; a full latch means shutdown
  is already in progress.

The runtime, rather than the reader, runs the sans-I/O framing state machine.
This retains the current parser's useful one-pass routing boundary while making
the output a typed `WireItem` that can be replayed. The current parser treats
only lines *outside* a reply block as notifications; while `in_block`, every
non-terminator is body text ([`parser.rs`](/src/control_mode/parser.rs#L69-L77),
[`parser.rs`](/src/control_mode/parser.rs#L117-L137)). Stream3 preserves that
protocol interpretation and does not claim notification interleaving inside a
block. `[src]`

### 4.2 Writer acknowledgement races

Writer acknowledgement and stdout are separate OS streams. Tmux can emit a
`%begin` that the reader forwards before the runtime processes the writer's
`Written` acknowledgement. The state machine therefore accepts a `%begin` while
in `AwaitingWrite` as proof that the one selected operation reached tmux; it
moves directly to `Streaming` and treats a later `Written` acknowledgement as
confirmation.

`WriteFailed` before a begin is a terminal **session** fault, not merely a
request error. A partial write may have corrupted the positional protocol; the
safe response is to close the child and fail every outstanding handle. If a
begin already proves the operation ran, a late writer failure must not reassign
the active reply block; it is recorded for diagnostics and then takes the same
terminal session-shutdown transition. `[inf]`

### 4.3 Terminal process shutdown

On EOF, `%exit`, reader failure, writer failure, invalid block framing, or a
line-limit failure, the runtime performs one idempotent `Dead` transition:

1. stop accepting API work and close the writer inbox;
2. request child termination when it remains alive;
3. complete every active and pending query exactly once;
4. close every subscription exactly once;
5. mark projection entries stale except retained explicit tombstones; and
6. release all permits.

The current pump does notify `current_tx` on EOF, then drops `pending`; dropping
their reply senders wakes each blocked caller with its existing session-closed
error ([`session.rs`](/src/control_mode/session.rs#L201),
[`session.rs`](/src/control_mode/session.rs#L311-L318),
[`session.rs`](/src/control_mode/session.rs#L371-L373)). Stream3 makes this
delivery explicit, uniform across query and subscription handles, and
independent of channel-drop side effects. `[src]` + `[inf]`

---

## 5. The runtime transition system

The following state is the complete owner of positional reply routing. The
names are illustrative; the states and transitions are the contract.

```rust
enum Lifecycle {
    Attaching,
    Running,
    Stopping,
    Dead,
}

enum ActiveWire {
    AwaitingStartupBegin,
    StartupDraining,
    Idle,
    AwaitingWrite(Work),
    AwaitingBegin { work: Work, delivery: Delivery },
    Streaming { work: Work, delivery: Delivery },
    Draining { work: Work, reason: DrainReason },
}

enum Work {
    User(RequestId),
    OutputTransition(OutputTarget),
    AttachProbe,
}

enum Delivery {
    Live,
    Retired,
}

enum DrainReason {
    Cancelled,
    ConsumerTooSlow,
    DecodeFailed,
    InternalFailure,
}
```

`AwaitingBegin { delivery: Retired }` is intentional. A caller can cancel after
its line has been written but before tmux starts the reply. Releasing the slot
then would allow the cancelled request's later block to contaminate the next
request. Only a terminator frees a written positional operation.

`Attaching` starts as `AwaitingStartupBegin`. Tmux emits an initial reply block
for the attach/new-session command; the runtime transitions
`AwaitingStartupBegin -- %begin --> StartupDraining`, discards startup body
lines, and transitions `StartupDraining -- %end --> Idle`. It then schedules the
internal `AttachProbe`. A successful probe stores the immutable capability
snapshot and transitions `Attaching -> Running`; probe error, EOF, `%exit`, or
malformed startup framing transitions to `Dead` and fails attachment. This is
the explicit counterpart of the current startup-block drain
([`session.rs`](/src/control_mode/session.rs#L220-L263)). `[src]` + `[inf]`

`ControlSession::attach` does not return a submission-capable session until
that transition reaches `Running`. An optional asynchronous attach API returns
a future with the same completion point; it does not expose `execute` while
capabilities are absent. Thus capability resolution in §3.2 never races an
uncompleted attach. `[inf]`

### 5.1 State transitions

| Current state | Input | Required action | Next state |
|---|---|---|---|
| `AwaitingStartupBegin` | initial `%begin` | begin startup drain; no user work is eligible | `StartupDraining` |
| `StartupDraining` | body row | discard startup output | `StartupDraining` |
| `StartupDraining` | `%end` | schedule `AttachProbe` | `Idle` |
| `StartupDraining` | `%error` | fail attachment and terminate the child | `Dead` |
| `Idle` | scheduled work | transfer one work item to writer inbox | `AwaitingWrite` |
| `AwaitingWrite(User)` | writer claims cancelled request before its first byte | `NotWritten`; terminalize locally, release permit | `Idle` |
| `AwaitingWrite` | `Written` | record `Written` disposition | `AwaitingBegin` |
| `AwaitingWrite` | `%begin` | stdout proves write occurred; sample cancellation before creating a live producer | `Streaming(Live)` or `Draining` |
| `AwaitingBegin(Live)` | cancellation | terminalize handle but keep protocol ownership | `AwaitingBegin(Retired)` |
| `AwaitingBegin` | `%begin` | initialize fresh reply producer if delivery is live; otherwise discard | `Streaming` or `Draining` |
| `Streaming(Live)` | valid body row | decode and offer it to the query mailbox | `Streaming(Live)` |
| `Streaming(Live)` | cancellation, mailbox overflow, or decode error | set terminal if needed, retire producer | `Draining` |
| `Streaming(User)` | `%end` | finish successful producer, terminalize work | `Idle` |
| `Streaming(User)` | `%end` and reply-plan finish error | terminalize with `QueryTerminal::Decode`, release permit | `Idle` |
| `Streaming(User)` | `%error` | terminalize work with tmux error | `Idle` |
| `Streaming(AttachProbe)` | valid body row | accumulate capability evidence | `Streaming(AttachProbe)` |
| `Streaming(OutputTransition)` | body row | discard or validate against its internal reply plan | `Streaming(OutputTransition)` |
| `Streaming(OutputTransition)` | `%end`, `%error`, or plan finish error | apply success or failure result to §7 output state before scheduling again | `Idle` |
| `Streaming(AttachProbe)` | `%end` | validate capabilities, then transition `Attaching -> Running` | `Idle` |
| `Streaming(AttachProbe)` | `%end` and capability decode error | fail attachment and terminate the session | `Dead` |
| `Streaming(AttachProbe)` | `%error` | fail attachment and terminate the session | `Dead` |
| `Draining` | body row | discard without decoding | `Draining` |
| `Draining` | `%end` or `%error` | retire wire ownership and release permit | `Idle` |
| any non-`Dead` state | EOF, `%exit`, write failure, invalid framing | perform terminal session shutdown | `Dead` |

`%end` received in `AwaitingBegin`, a nested `%begin`, or a body frame with no
active block is invalid framing and takes the last transition. A parser that
quietly drops such a structural error cannot safely preserve positional routing.
Unknown **non-framing** notifications remain observable diagnostics; they do not
reclassify a reply body. `[inf]`

### 5.2 Scheduler policy

`pending` contains accepted user work in FIFO order. Output configuration and
attach probes are internal positional work and use the same active slot, never a
side channel.

At every transition to `Idle`, the scheduler does this:

1. discard any cancelled, not-yet-written user request at the FIFO head,
   terminalizing it without a writer operation;
2. materialize at most one coalesced output transition if remote output state
   differs from current demand;
3. choose work fairly: at most one internal transition may run ahead of the
   oldest runnable user request; then choose that user request;
4. if no user request is runnable, run the required internal transition.

This prevents watcher churn from starving a queued query while still allowing a
first watcher to become live. It also means output control is serialized with
every user command exactly as the control protocol requires. `[inf]`

### 5.3 Fair receive loop

The runtime must make framing progress under an output flood without making
cancellation wait forever. A runtime-neutral implementation can use any select
primitive, but its behavior must be equivalent to this loop:

```text
repeat while lifecycle is Running:
    consume at most W wire items in FIFO order
    consume all coalesced cancellation/terminal control facts
    consume at least one API message when available
    if ActiveWire is Idle, schedule at most one operation
    block waiting for a wire, writer, or API/control wake when no work arrived
```

`W` is a tested finite configuration constant. The reader's bounded inbox
applies global backpressure if the runtime cannot keep up. The API inbox is not
allowed to bypass that inbox and grow an unbounded `pending` list. `[inf]`

---

## 6. Mailboxes and terminal algebra

Each public handle has a bounded data mailbox plus fixed-size control state. The
mailbox is a mutex-protected sequence with a condition variable for blocking
consumers and a registered waker for an optional async adapter. Every data,
gap, terminal, and cancellation write increments its notification generation
and wakes waiters after releasing the mutex; `next` always rechecks that
generation and state under the mutex. There is therefore no lost wake when a
terminal record arrives while the consumer is parked on an empty data queue.

The terminal control record is not charged as queued data and is always
writable. For a terminal query failure it clears undelivered data, so the next
observation is the terminal value rather than a false normal continuation.

For a `Close` subscription overflow or any subscription terminal error, the
runtime first removes the entry from `SubscriptionTable`, releases its
`SubscriptionPermit` and queued-delivery credit, writes the terminal control
record, and wakes the handle. `Latest` replaces the prior queued value and
returns that value's delivery credit before charging the replacement. `ReportGap`
uses the ordered, coalesced record below. Thus a terminal subscription remains
observable to its handle without remaining live or holding session capacity.
[inf]

```rust
enum QueryTerminal {
    End,
    Tmux { message: String },
    Decode { source: DecodeError },
    ConsumerTooSlow,
    Incomplete,
    SessionClosed { reason: SessionCloseReason },
}

enum SubscriptionTerminal {
    ClosedByOverflow,
    OutputControl { source: OutputControlError },
    SessionClosed { reason: SessionCloseReason },
}

enum SubscriptionItem<E> {
    Event(E),
    OutputGap(OutputGap),
}
```

When a query data mailbox overflows, the runtime clears its undelivered data,
writes `ConsumerTooSlow` to the terminal control record, and enters `Draining`.
It never blocks the runtime. A handle observes either queued values followed by
`End`, or its terminal error; it cannot receive a silently truncated normal
stream. `[inf]`

`ReportGap` has its own fixed-size, coalescing control record:

```rust
pub struct OutputGap {
    pub first_dropped: LocalOutputSequence,
    pub last_dropped: LocalOutputSequence,
    pub dropped_bytes: u64,
}
```

The sequence is local observation order, not a tmux byte offset. If a pane
output mailbox fills, the runtime accumulates one gap record and drops
subsequent chunks into that record. Each queued output item retains its sequence
number, so `next` delivers queued chunks preceding `first_dropped`, then the
gap, then any later chunk. The gap cannot itself be silently lost to a full data
mailbox, and its insertion wakes a parked consumer. This gives an emulator
enough information to reset or redraw without pretending the library knows the
remote terminal's exact byte position. `[inf]`

### 6.1 Collection has a complete error type

`execute_collect` has two failure domains: submission and a started stream. Its
signature must preserve both rather than silently converting one into the other.

```rust
pub enum CollectError {
    Submit(SubmitError),
    Query(QueryTerminal),
    LimitExceeded(CollectLimitExceeded),
}

pub struct CollectLimit {
    pub max_rows: usize,
    pub max_wire_bytes: usize,
}

pub fn execute_collect<Q: QueryIntent>(
    &self,
    query: Q,
    limit: CollectLimit,
) -> Result<Vec<Q::Row>, CollectError>;
```

`max_wire_bytes` counts framed body bytes before decoding. It is intentionally
not claimed to be a universal bound on arbitrary Rust heap expansion. Registered
reply plans must instead declare a non-amplifying allocation bound relative to a
bounded input line; raw lines charge their actual byte length. A plan that cannot
state that bound is not eligible for the safe, bounded handle path. `[inf]`

On reaching either collection limit, `collect` drops its handle, causing local
cancellation and drain. It returns `LimitExceeded` without a partial `Vec`.
The request permit remains held until the current block is drained, so collection
limit does not incorrectly free the positional slot early.

---

## 7. Output demand is a state machine

The current session decides output once at construction from
`Interest::output`, then queues `refresh-client -f no-output` as an ordinary
discarded job ([`session.rs`](/src/control_mode/session.rs#L124-L157)). That
cannot express two watchers with different lifetimes. `[src]`

`OutputDemand` separates desired local demand from the last known remote state:

```rust
enum RemoteOutput {
    Disabled,
    Enabling,
    Enabled,
    Disabling,
    Unknown,
}

struct OutputDemand {
    waiting: BTreeSet<SubId>,
    active: BTreeSet<SubId>,
    remote: RemoteOutput,
    desired_enabled: bool,
}
```

The `OutputControlPlan` is catalog data: an idempotent command for `Enabled`
and one for `Disabled`, with availability and reply framing. The exact tmux
commands and their version behavior remain `[probe-needed]`; the runtime must
not infer them from the current construction-time workaround.

When the scheduler materializes an enable transition, it sets
`remote = Enabling` before the work enters the writer inbox. When it materializes
a disable transition, it sets `remote = Disabling` at the same point. If either
transition is cancelled before its writer claim, the state returns to `Disabled`
or `Enabled`, respectively. Thus a concurrently registered watcher always sees
the in-flight remote state rather than the last completed one. `[inf]`

### 7.1 Demand transitions

| Event | Required state change |
|---|---|
| First `watch_output` accepted while disabled | add handle to `waiting`; set `desired_enabled`; schedule one enable transition |
| Watcher arrives while enabled | insert it directly into `active` with the current observation sequence as its start boundary |
| Another watcher arrives while enabling | add it to `waiting`; do not schedule another enable |
| Watcher arrives while disabling | add it to `waiting`; set `desired_enabled`; cancel the disable only if it has not reached the writer, otherwise let it finish and schedule one enable |
| Watcher arrives while remote state is unknown | add it to `waiting`; schedule one idempotent enable retry |
| Enable ends successfully | set `remote = Enabled`; move all still-live `waiting` handles to `active`; record each activation observation sequence |
| Enable ends successfully with no live watcher | set `remote = Enabled`; immediately make disable eligible |
| Watcher drops while waiting | remove it; if no waiters or active handles remain before writer pickup, cancel the pending enable |
| Last watcher drops while enabled | set `desired_enabled = false`; schedule one disable transition subject to scheduler fairness |
| Last watcher drops while enabling | allow the written enable to finish and then schedule disable; never overlap blocks |
| Disable ends successfully | set `remote = Disabled`; if a watcher arrived while disabling, schedule one enable; otherwise remain disabled |
| Enable errors | fail all waiting output handles with `OutputControl`; set `remote = Unknown` |
| Disable errors | leave no caller blocked; record `Unknown` so a later watcher retries enable rather than assuming a remote state |

An output watcher is **not live** while it is waiting. Its first possible output
item has a `LocalObservationSequence` strictly after the successful enable
terminator was processed. Any output observed while enabling or disabling is not
retroactively attributed to a watcher that was not yet live. This is an explicit
start boundary, not a false claim of lossless capture from the time the method
was called. `[inf]`

Tmux 3.2's `%pause` and `%continue` notifications may permit a more capable
per-pane policy, but the current crate only parses them as notifications
([`notification.rs`](/src/control_mode/notification.rs#L73-L81)). They do not
change this first state machine until a live experiment proves their control
semantics. `[src]` + `[probe-needed]`

---

## 8. Projection evidence and refresh fences

The selected synthesis correctly rejects an authoritative object map. It still
leaves one dangerous implication: applying a buffered event after a snapshot
does not prove that the result is fresh when neither messages carry a shared
revision. Stream3 adopts a stricter, auditable rule.

### ADR-1: A post-snapshot event invalidates freshness

This deliberately supersedes the Stream2 rule that a declared complete
replacement or unambiguous field delta may preserve `Known`. That rule is useful
only if the runtime can establish the event's relation to the snapshot. Tmux
does not provide a revision or causal token shared by notifications and query
replies. Stream3 therefore trades fewer `Known` states for one mechanical rule:
an event may improve a retained value, but it cannot preserve freshness after a
snapshot. This is an explicit correction, not an accidental divergence from
[`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md#6-the-object-model--honest-projections)
or
[`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md#object-projections).

`EventSpec` makes "relevant" decidable with a declared freshness scope:

```rust
enum FreshnessScope {
    Object(ObjectKind, ObjectId),
    Collection(ObjectKind),
    Global,
}
```

An event is relevant to object `id` when its declared scope names that object,
its collection, or `Global`; schema-declared dependency effects are expanded to
the affected collection. An event whose scope cannot be established is `Global`
for freshness purposes. This is conservative by construction and gives replay
fixtures an exact predicate to assert. `[inf]`

```rust
pub enum ObjectState<T> {
    Unknown,
    Known(T),
    Stale(T),
    Gone,
}
```

### 8.1 Exact meaning of each state

| State | Evidence the library has | What it does not mean |
|---|---|---|
| `Unknown` | no retained complete snapshot for this ID | the object does not exist |
| `Known(T)` | a catalog-declared complete snapshot completed with no relevant locally observed event during its refresh fence | linearizable or globally current tmux state |
| `Stale(T)` | a usable last complete snapshot exists, but an event, overflow, incomplete refresh, reconnect, or ambiguous evidence invalidated freshness | `T` is necessarily wrong |
| `Gone` | an explicit retained removal observation was received for this session | the ID can never exist in every future tmux server |

`Known` is a local evidence label, not a distributed-consistency guarantee. This
is still useful: it tells a UI that the runtime has not seen a reason to reject
the complete value since its capture. A controller that needs a new decision
point explicitly calls `refresh` and handles `Stale`. `[inf]`

### 8.2 Only complete snapshots can create `Known`

`ReplySpec` needs a projection eligibility declaration in addition to row
layout:

```rust
enum ProjectionCompleteness {
    NotASnapshot,
    Partial { object: ObjectKind },
    Complete { object: ObjectKind, identity: FieldId },
}
```

Dynamic selected-field queries and partial list rows are `Partial` or
`NotASnapshot`; they may provide a value to their caller but never create or
refresh `Known` cache state. A catalog-declared `Complete` snapshot is the only
source that can do so. This prevents a short dynamic row from silently
overwriting fields it did not ask tmux to return. `[inf]`

### 8.3 Refresh algorithm

`observe_pane(id)` installs a `RefreshFence` in `ProjectionStore` before it
submits the complete snapshot query. The runtime itself observes all recognized
events, even when no consumer is subscribed, so the fence does not depend on a
user-visible subscription queue.

```text
1. Record fence.start = current local observation sequence.
2. Submit the catalog-declared complete snapshot for pane id.
3. For every relevant event observed while the request is outstanding:
   a. mark the fence tainted;
   b. update the retained value only as declared by its ProjectionEffect;
   c. never preserve Known solely because the event had a field value.
4. When the complete snapshot ends normally:
   a. if an explicit removal was observed, retain Gone;
   b. otherwise if the fence is untainted, publish Known(snapshot);
   c. otherwise publish Stale(snapshot).
5. On overflow, decode error, session transition, or incomplete reply, retain
   Stale(previous snapshot) or Unknown; never publish Known.
```

The key correction is step 3c. Without a revision shared by event and query,
the runtime cannot prove that a field-carrying event should be applied after the
snapshot rather than represents an older state delivered later. It may retain
the field as useful `Stale` data, but it cannot use it to retain `Known`.

Outside a refresh fence, every relevant event transitions `Known(T)` to
`Stale(T)`. A declared field effect may update the retained `T`, but its state
remains `Stale`; an explicit removal remains the sole event that transitions to
`Gone`. This gives the same rule before, during, and after a refresh.

This is more conservative than applying `%window-renamed` or `%layout-change`
and keeping a projection fresh. The current notification vocabulary includes
both field-carrying events and bare invalidations, such as `%sessions-changed`
and `%pane-mode-changed` ([`notification.rs`](/src/control_mode/notification.rs#L20-L22),
[`notification.rs`](/src/control_mode/notification.rs#L41-L43),
[`notification.rs`](/src/control_mode/notification.rs#L73-L75)). Because the
protocol supplies no comparable revision, uniform conservatism is the only
simple rule that does not smuggle in an ordering claim. `[src]` + `[inf]`

### 8.4 Bounded projection retention

The store evicts only entries with no object handles, no active refresh fence,
and no internal task depending on them. Eviction becomes `Unknown`, never an
invented `Gone`. Tombstones use their own bounded LRU; once a tombstone is
evicted, a future `observe(id)` starts from `Unknown` and performs a query.

Before it submits a complete snapshot, `observe` or `refresh` reserves an entry
slot and the catalog-declared maximum retained snapshot bytes. It may first evict
only eligible inactive entries. If all entries are pinned or the declared
snapshot bound exceeds `projection_bytes`, it returns
`ObserveError::ProjectionBusy` and does not submit the query. A reply plan that
emits more retained data than its declared bound is a catalog/decoder fault:
the session marks the projection stale and rejects the update rather than
exceeding the budget. Field-carrying events that would require additional
unavailable projection capacity likewise preserve the existing value as
`Stale`; they never evict a pinned entry or exceed the budget. `[inf]`

This makes `Gone` useful while retained without converting a local, session
scoped observation into an unbounded permanent identity registry. `[inf]`

---

## 9. Replay conformance traces

The first runtime implementation is incomplete until each trace below can run
against the same runtime as a child transport. Test traces should record API
actions, writer outcomes, wire frames, and handle observations.

| Trace | Required assertion |
|---|---|
| Submit A, submit B, A begin/body/end, B begin/body/end | exactly one writer operation is active; B is not written before A terminates |
| Submit A, drop before runtime sees A | A is never written; its permit is released; no reply slot is consumed |
| Submit A, writer says written, drop A, A begin/body/end, then B | A body is discarded; B receives no A row and starts only after A terminates |
| Fill query mailbox during A | handle observes `ConsumerTooSlow`; runtime drains A; B remains routable |
| Reader flood of output plus a query reply | bounded wire inbox applies pressure; the query reaches its terminal state; the runtime processes cancellation within the configured wire quantum |
| First output watcher, second joins during enable, first drops before enable end | only one enable is written; second becomes active at the recorded boundary; first receives nothing |
| Last watcher drops during written enable | enable drains, then at most one disable is scheduled; no second reply block overlaps it |
| Output mailbox overflows | consumer receives a coalesced `OutputGap` before a later delivered output chunk |
| Relevant event between refresh fence and complete snapshot end | result is `Stale`, never `Known` |
| Partial dynamic pane query | its row reaches the caller but cannot update a pane projection to `Known` |
| Oversized stdout line or malformed block frame | session becomes `Dead`; all active, pending, and subscribed handles receive one terminal result |
| EOF with active A and queued B | both handles terminalize; B's permit does not leak |

The existing code already has enough transport separation to test the critical
current behavior: jobs are queued while parser framing is active and the next
job starts after `BlockFinished` ([`session.rs`](/src/control_mode/session.rs#L197-L201),
[`session.rs`](/src/control_mode/session.rs#L275-L289)). The new replay layer
must preserve that protocol fact while making all overload and terminal paths
observable. `[src]`

---

## 10. Implementation gate

Implement this as one narrow, internal vertical slice before catalog generation
or object-model expansion:

1. Introduce a framed `WireItem` and a replayable reader/writer worker harness
   with bounded line, wire, writer, and API budgets.
2. Implement permits, `ActiveWire`, terminal control records, and one raw-line
   `list-panes` reply plan. Prove the first four replay traces.
3. Add one `watch_output` path, `OutputDemand`, a coalescing gap record, and the
   three output traces. Keep the actual output-control command behind a focused
   tmux protocol fixture.
4. Add one complete `PaneSnapshot` schema declaration and its refresh fence.
   Prove the two projection traces before adding any partial event patching.
5. Only then wire the same runtime to catalog-resolved typed queries and expand
   schema generation.

The gate passes only when every allocation domain is measurable, every accepted
request releases its permit on every terminal path, and the replay traces prove
that a late block can never be mistaken for the next request. If the output
protocol experiment falsifies the assumed enable/disable plan, change
`OutputControlPlan`, not the session state model.

---

## 11. Explicitly do not do

- Do not call a bounded API channel sufficient while `pending` remains
  unbounded. Admission permits must span both.
- Do not represent cancellation solely as a queued message. Drop must record a
  fact that survives inbox contention.
- Do not let terminal errors compete with normal data for the last queue slot.
- Do not make the runtime thread perform a potentially blocking stdin write
  while it is responsible for draining bounded stdout ingress.
- Do not free a written query when its handle drops before `%begin`; retain
  positional ownership until its terminator.
- Do not treat an output refcount as proof that a watcher is live. It becomes
  live only after an enable terminator and a local observation boundary.
- Do not let dynamic or partial rows produce `Known` projections.
- Do not apply a buffered event to a snapshot and call the result `Known`
  without a server revision that proves their order.
- Do not retain tombstones or projection history without an explicit budget.

---

## 12. References

**Selected design baseline:**

- [`stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md) - selected
  `SchemaCatalog`/`SessionRuntime` split; explicit `Draining`; bounded ingress;
  fallible projections; `collect` as request/response convenience.
- [`stream2-syn2.gpt-5-6-terra.md`](/.design/command/stream2-syn2.gpt-5-6-terra.md) - parallel
  selected synthesis and replay conformance direction.
- [`stream2-review.gpt-5-6-terra.md`](/.design/command/stream2-review.gpt-5-6-terra.md) - the
  separate lifetime/mutability boundary and the original three queue domains.

**Command architecture foundation:**

- [`proposal2-syn.glm-5-2.md`](/.design/command/proposal2-syn.glm-5-2.md) - structured
  invocation, replay transport, version-as-data, and schema generation as the
  direction of travel.

**Current transport facts:**

- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) - current
  unbounded reader/pump channel, FIFO queue, direct blocking writer, and EOF
  behavior.
- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) - single
  in-flight body sink and `%begin`/`%end`/`%error` framing.
- [`/src/control_mode/notification.rs`](/src/control_mode/notification.rs) -
  complete-field, partial, and invalidation-only notification payloads.
