---
type: Draft act
title: "The sans-IO, command-number-demux foundation"
description: A specific architectural proposal: push sans-IO through both the runtime core and the mailbox core, demux replies by command number, and fix a runtime-neutral Notify type as the seam between them. Resolves the orientation doc's §3, §4, and §7.8 explicitly. Leaves worker topology, pipelining depth, scope algebra, catalog generation, and migration open — by choice, not by accident.
resource: /.design/control2/design.m3.md
tags: [draft, control-mode, sans-io, command-number, notify-seam, runtime-core, mailbox-core, demux, foundation]
status: draft
generated: { by: ai:m3, at: 2026-07-31T00:00:00Z }
verified: { by: human:rektide, at: 2026-07-31T00:00:00Z }
stale_after: 2026-10-31
sources:
  - id: orientation
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — orientation for this wave"
    author: ai:glm-5-2
  - id: protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: "The current sans-IO line dispatcher; throws away the command number"
    author: project
  - id: current-session
    resource: /src/control_mode/session.rs
    title: "The current sync transport; one in-flight slot, FIFO queue, positional rendezvous"
    author: project
---

# The sans-IO, command-number-demux foundation

## 0. What this act is

This act proposes a **specific foundation** for the control-mode runtime:
two sans-IO cores separated by a runtime-neutral notification seam, with
replies demuxed by command number rather than routed by position.

It is one act out of several the orientation doc
([`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md)) flags as
open. It deliberately picks within the seams it touches and explicitly
defers the seams it does not. The point is to give downstream acts
something concrete to build on or to argue with, not to be a complete
specification.

Concretely, this act **resolves**:

- **§3** — what the runtime's framing state machine looks like once
  command-number demux is the routing key. (The orientation doc only
  said the positional-slot design dissolves; this act says what replaces
  it.)
- **§4** — the runtime/core ↔ mailbox/core split, what each side owns,
  and how they meet.
- **§7.8** — the exact shape of the `Notify` type.

And **defers**, by name:

- §7.1 worker topology
- §7.2 pipelining depth
- §7.3 subscription scope algebra
- §7.4 multi-client output races
- §7.5 lifecycle and re-attach
- §7.6 catalog generation
- §7.7 migration
- §5 the catalog kind question (one type or several)

These are listed again in §10 with the reason for deferral.

---

## 1. The two moves

### 1.1 Move one: command-number demux

The protocol's `%begin N` / `%end N` / `%error N` line carries a
**per-connection monotonic command number** that the current parser
([`parser.rs:80`](/src/control_mode/parser.rs)) matches only by prefix
and discards. The protocol reference
([`tmux-protocol.md`](/.design/control2/tmux-protocol.md) §2, §3)
establishes the number is globally monotonic, gap-free, present on
`%error` as well as `%end`, and survives pipelining and submit-while-
streaming. It is a **routing key** the protocol already gives us.

The positional-slot runtime that the previous wave designed
(`stream3.gpt-5-6-terra.md §4, §5, §11`) exists only because that key
is thrown away. The first move is to keep it.

### 1.2 Move two: two sans-IO cores

The parser is already sans-IO
([`parser.rs:1`](/src/control_mode/parser.rs) — "Sans-IO line
dispatcher"). The rest of the stack is not. Pushing sans-IO through the
whole stack surfaces **two** cores, not one:

- **RuntimeCore** — owns the framing state machine, the
  command-number → handle map, the permit account, the output-demand
  state machine, the projection store. Driven by whoever reads tmux
  stdout and writes tmux stdin.
- **MailboxCore** — owns the per-handle queue, the terminal record,
  the cancel request, and a registered notifier. Shared between the
  runtime and the consumer.

The decoupling mechanism is a `Notify` handle the consumer installs at
construction. The runtime calls `.notify()` on it; the consumer's
`recv`/`poll_next`/`select!` returns. The same `Notify` works for a
sync `Condvar` or an async `Waker` because `Waker` is a vtable and
runtime-neutral by construction.

---

## 2. What the RuntimeCore owns

```rust
/// Sans-IO. No threads, no I/O, no channels. The driver feeds lines in
/// and takes commands out.
pub struct RuntimeCore {
    /// The line-level framing state machine.
    framing: FramingState,
    /// Maps a submitted command to the handle awaiting its reply.
    inflight: BTreeMap<CommandNumber, InflightEntry>,
    /// Permits for outstanding commands. Decremented on submit,
    /// incremented on terminal. Bounded; admission is the caller's
    /// responsibility.
    permits: Permits,
    /// Output demand state machine.
    output: OutputDemand,
    /// Projection store. Honest projections (§2.2 of the orientation).
    projections: ProjectionStore,
    /// The catalog is data; the runtime consults it.
    catalog: Arc<SchemaCatalog>,
    /// Last-seen command number (for monotonic submit). tmux assigns;
    /// the runtime tracks only to detect re-use or out-of-order lines.
    last_cmdnum: u64,
}

struct InflightEntry {
    /// The handle's command-number key.
    cmdnum: CommandNumber,
    /// What kind of body this reply carries.
    body_kind: BodyKind,
    /// Routing: where do body lines go?
    route: ReplyRoute,
    /// The schema used to decode this reply.
    schema: SchemaRef,
    /// Has the cancel flag been set?
    cancelled: bool,
}

enum ReplyRoute {
    /// Route each body line to a fixed mailbox.
    ToMailbox(MailboxId),
    /// Drop body lines on the floor; only the terminal is interesting.
    ToTerminal(MailboxId),
    /// Internal: an attach/probe/baseline phase command. Body goes to
    /// the runtime's own intake.
    ToRuntime,
}

enum BodyKind {
    /// Body is a stream of schema-decoded rows.
    Rows,
    /// Body is raw text (e.g. `capture-pane -p`).
    Raw,
    /// Empty body. Any line between %begin and %end is a framing error.
    Empty,
}
```

`FramingState` is the strict two-state machine the protocol guarantees
suffice (`tmux-protocol.md §4, §7`): `OutsideBlock` routes lines by
leading token, `InBlock { cmdnum }` routes by command number. The
`OutsideBlock` / `InBlock` switch does not dissolve under demux; what
dissolves is the singleton sink it points at.

### 2.1 The driver's contract

```rust
impl RuntimeCore {
    /// Feed a line (without the trailing newline) from tmux stdout.
    /// Returns a `RuntimeEvent` describing what happened (so the driver
    /// can wake consumers, log, etc.).
    pub fn pump_line(&mut self, line: &str) -> PumpOutcome;

    /// Submit a command. Returns the assigned command number on
    /// admission, or `PermitsExhausted` if permits are zero.
    pub fn submit(
        &mut self,
        spec: SubmitSpec,
    ) -> Result<CommandNumber, SubmitError>;

    /// Mark a submitted command as cancelled. The reply will still
    /// arrive; the runtime will drain body lines to a discard sink and
    /// publish only the terminal to the originating handle.
    pub fn cancel(&mut self, cmdnum: CommandNumber);

    /// Take any pending runtime events (consumer wakeups, log spans).
    pub fn drain_events(&mut self) -> smallvec::SmallVec<[RuntimeEvent; 4]>;
}

pub enum PumpOutcome {
    /// A body line was routed (no caller action needed).
    Routed,
    /// A block just terminated. The driver should call `runtime.drain_events()`
    /// to get per-handle terminal notifications.
    BlockTerminal(CommandNumber),
    /// A notification was parsed and routed.
    NotificationRouted(NotificationKind),
    /// `%exit`. The driver should stop.
    Exit(Option<String>),
    /// A framing rule was violated. The driver should close the session.
    ProtocolError(FramingError),
}
```

The driver — whatever reads tmux stdout and writes tmux stdin — is a
small adapter. It does not own any state the runtime depends on.

### 2.2 Submit spec

```rust
pub struct SubmitSpec {
    /// The full command line, ending in `\n`. The runtime appends
    /// nothing; the caller has already formatted the tmux command.
    pub wire: Vec<u8>,
    /// Which handle's mailbox will receive the body.
    pub route_to: MailboxId,
    /// What kind of body to expect.
    pub body_kind: BodyKind,
    /// Which schema to decode against (None for Raw or Empty).
    pub schema: Option<SchemaRef>,
    /// If true, the body is dropped and only the terminal is delivered.
    pub terminal_only: bool,
}
```

The runtime does not parse the wire. It does not look at the command
name. It stamps the line, hands it to the driver, and waits for the
matching block.

---

## 3. What the MailboxCore owns

```rust
/// Sans-IO. Shared between runtime (writer) and consumer (reader).
/// Locked briefly per push and per recv; the wait itself is the
/// consumer's, not the mailbox's.
pub struct MailboxCore<T> {
    /// The item queue. Bounded by both items and bytes.
    items: VecDeque<MailboxItem<T>>,
    /// Item budget. Push fails on exhaustion.
    item_budget: usize,
    /// Byte budget. Push fails on exhaustion.
    byte_budget: usize,
    /// Optional terminal record. Once set, the queue is closed.
    terminal: Option<TerminalRecord>,
    /// Cancel request from the consumer side. Survives drop.
    cancel: CancelState,
    /// The runtime-neutral notification handle.
    notify: Notify,
}

pub enum MailboxItem<T> {
    /// A body row, decoded by the runtime against the registered schema.
    Row(T),
    /// A raw body chunk (for `Raw` body_kind).
    Raw(Vec<u8>),
    /// A coalesced output chunk (PnaeOutput; orientation §2.5).
    Output(CoalescedOutput),
}

pub struct TerminalRecord {
    pub kind: TerminalKind,
    pub cause: TerminalCause,
    /// Capture of the last bytes of body for diagnostics on
    /// `MalformedTrailer` and similar.
    pub tail: Option<Vec<u8>>,
}

pub enum TerminalKind {
    /// `%end` observed. Body completed normally.
    End,
    /// `%error` observed. Reply is an error.
    Error,
    /// Connection closed. No terminator was seen.
    StreamClosed,
    /// Cancel was requested; body was drained and discarded.
    Cancelled,
    /// A framing error corrupted this block. Body is partial.
    MalformedTrailer,
}

pub enum TerminalCause {
    /// Standard library categorization for %end.
    End,
    /// Decoded error message from %error.
    Error(String),
    /// Stream closed cleanly.
    Closed,
    /// Stream closed unceremoniously.
    Broken,
}

pub enum CancelState {
    /// Consumer has not asked.
    None,
    /// Cancel requested by the consumer; runtime drains to discard.
    Requested,
    /// Runtime has observed the cancel and the reply has terminated.
    Acknowledged,
}
```

### 3.1 The mailbox's contract

```rust
impl<T> MailboxCore<T> {
    /// Runtime-side: enqueue an item. Returns `MailboxFull` on
    /// budget exhaustion; the runtime then closes the session with
    /// `ConsumerTooSlow` (orientation §2.3 contract 4).
    pub fn push(&mut self, item: MailboxItem<T>) -> Result<(), MailboxFull>;

    /// Runtime-side: publish the terminal record. Idempotent: a second
    /// call replaces nothing; the first terminal wins.
    pub fn terminate(&mut self, terminal: TerminalRecord);

    /// Consumer-side: non-blocking take. Returns `Pending` if empty
    /// and not yet terminated.
    pub fn try_recv(&mut self) -> Receive<T>;

    /// Consumer-side: blocking wait. Spurious wakeups handled by
    /// caller (loop on `try_recv`).
    pub fn recv(&mut self) -> Receive<T>;

    /// Consumer-side: async poll. Returns `Pending` if empty and not
    /// terminated; otherwise `Ready`. Registers the waker if Pending.
    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Receive<T>;

    /// Consumer-side: ask for cancel. Survives drop. Idempotent.
    pub fn request_cancel(&mut self);

    /// Consumer-side: terminal observation, works after the handle
    /// has dropped. Returns the final terminal if any was published.
    pub fn terminal_outcome(&self) -> Option<&TerminalRecord>;

    /// Consumer-side: install a notify handle. Idempotent; replaces
    /// any prior registration.
    pub fn install_notify(&mut self, notify: Notify);
}

pub enum Receive<T> {
    /// A body item.
    Item(MailboxItem<T>),
    /// The terminal record; no more items will arrive.
    Terminal(TerminalRecord),
    /// Empty and still open. The caller should wait.
    Pending,
}
```

The mailbox does not know whether the consumer is sync or async. It
calls `notify.notify()` on whatever the consumer installed; the
consumer's wait mechanism is its own concern.

### 3.2 What the MailboxCore is not

- It is **not** an `mpsc::Sender`/`Receiver`. The bounded budget and
  the terminal record are not mpsc's shape.
- It is **not** a `Stream`. The Stream trait's `poll_next` is one
  consumer-side adapter; the mailbox serves sync `recv` and
  non-blocking `try_recv` symmetrically.
- It is **not** a `VecDeque<T>`. The terminal record and cancel state
  are first-class, not a sentinel value in the queue.
- It is **not** tied to a specific schema. `T` is whatever the schema
  decodes to; the runtime calls `push` with `MailboxItem::Row(T)`,
  the consumer takes `MailboxItem::Row(T)`. The schema lives in the
  catalog and the runtime; the mailbox is generic over the result.

---

## 4. The Notify seam

This is the architectural keystone. The seam has to be runtime-neutral
and small.

### 4.1 The shape, picked

```rust
/// Runtime-neutral notification. The consumer installs one; the
/// runtime calls `.notify()` on it. The mailbox doesn't know which
/// side is sync and which is async.
pub struct Notify {
    inner: NotifyInner,
}

enum NotifyInner {
    /// Sync consumer. `.notify()` wakes the condvar. The consumer
    /// loops on `try_recv` after each wake.
    Condvar(Arc<(Mutex<()>, Condvar)>),
    /// Async consumer. `.notify()` calls `wake()`. `poll_recv` registers
    /// the waker before returning Pending.
    Waker(Waker),
    /// Both: a sync consumer is also being polled async (e.g. an async
    /// wrapper over a sync core, or vice versa). The first wake wins.
    Either {
        condvar: Arc<(Mutex<()>, Condvar)>,
        waker: Option<Waker>,
    },
    /// No consumer registered. `.notify()` is a no-op. Used during
    /// the attach/probe phase before the user-facing handle exists.
    None,
}

impl Notify {
    pub fn notify(&self) {
        match &self.inner {
            NotifyInner::Condvar(c) => c.1.notify_all(),
            NotifyInner::Waker(w) => w.wake_by_ref(),
            NotifyInner::Either { condvar, waker } => {
                condvar.1.notify_all();
                if let Some(w) = waker { w.wake_by_ref(); }
            }
            NotifyInner::None => {}
        }
    }
}
```

### 4.2 Why this shape and not the others

The orientation doc (§7.8) named three candidates: a trait object, an
enum, and a `Waker`-everywhere approach. The enum is picked here.

- **Trait object (`Box<dyn Notify>`):** adds a vtable indirection and
  one heap allocation per handle. The trade is paid by every push.
  Refusing the trade is the right call for a hot path.
- **`Waker` everywhere:** forces sync consumers to manufacture a
  `Waker` (via `ArcWake` or a hand-rolled `RawWaker`). The unsafe
  surface is real; the wave's `Waker` discipline is well-trodden but
  not free. Async consumers get a clean `Waker`; sync consumers get
  `Waker` machinery they don't want.
- **Enum (this act's pick):** zero-allocation after the handle is
  constructed (the `Condvar` `Arc` is constructed once, the `Waker`
  is moved in by the consumer). The `Either` arm covers the rare
  cross-boundary case (a sync consumer holding an async handle, or an
  async wrapper over a sync handle) without forcing every consumer to
  pay for both.

The cost is enum size (one `Arc` plus one `Option<Waker>`) and the
fact that swapping a `Condvar` for a `Waker` requires constructing a
new `Notify`. In practice the consumer picks one at construction and
keeps it for the handle's lifetime.

### 4.3 The lost-wakeup rule

`notify()` may be called between the consumer's `try_recv` returning
`Pending` and the consumer registering a waker / parking on the
condvar. The rule that makes this safe:

> After a successful `push` or `terminate`, the runtime MUST call
> `notify.notify()` before returning to its driver loop.

> The consumer MUST treat a `Pending` from `try_recv` as a signal to
> re-check after the next wake, and MUST NOT assume "I haven't been
> notified yet" implies "the queue is still empty and open."

The standard condvar idiom — check predicate under mutex, then wait
under mutex — encodes this. The `Waker` idiom — register the waker
before checking the predicate — encodes this. The `Notify` seam does
not change either idiom; it just abstracts over which one the consumer
is using.

### 4.4 What the `Either` arm costs

`Either` exists for the case where a sync and async consumer are
pointing at the same mailbox simultaneously, which happens when an
async wrapper hands its inner sync handle to user code that wants
blocking access. The arm is small, but it doubles the wake surface
in that case. If cross-boundary use turns out to be rare in practice,
the arm can be removed and a runtime error raised instead. The seam
is shaped to make that removal possible without changing the mailbox
or runtime APIs.

---

## 5. The boundary, named

The boundary is the `ReplyRoute::ToMailbox(MailboxId)` field. The
runtime resolves a `cmdnum` to a `MailboxId` at submit time. Body lines
arrive, the runtime looks up the route by command number, and calls
`mailbox.push()` on the right core.

```rust
impl RuntimeCore {
    fn route_body_line(&mut self, cmdnum: CommandNumber, line: &str) {
        let entry = match self.inflight.get(&cmdnum) {
            Some(e) => e,
            None => {
                // A body line for a command we never submitted (or
                // already cleaned up). This is a protocol error: tmux
                // shouldn't produce one. Per orientation §2.3
                // contract 6, close the session.
                self.record_protocol_error(ProtocolError::UnknownCmdnum(cmdnum));
                return;
            }
        };
        match &entry.route {
            ReplyRoute::ToMailbox(id) => {
                let mailbox = self.mailboxes.get(*id).expect("registered mailbox");
                // Decode the line against entry.schema; if decode
                // fails, apply catalog's MalformedRowPolicy.
                let item = self.decode(line, &entry.schema);
                if let Err(MailboxFull) = mailbox.push(item) {
                    self.record_consumer_too_slow(*id, cmdnum);
                }
            }
            ReplyRoute::ToTerminal(id) => {
                // Body discarded. Only the terminal is interesting.
                // The line is dropped.
                let _ = id;
            }
            ReplyRoute::ToRuntime => {
                self.intake_runtime_body(cmdnum, line);
            }
        }
    }
}
```

The boundary is **typed, not stringly**: a `MailboxId` is a
`Copy + Eq + Hash` newtype around a `usize` (or a generation-tagged
handle, to be decided when migration is in scope). Body lines for a
cancelled command are routed to a discard sink keyed on the same
`MailboxId`; the terminal still publishes.

---

## 6. State machines

### 6.1 Framing

```rust
enum FramingState {
    /// Outside any block. Lines are either notifications or %begin
    /// markers.
    OutsideBlock,
    /// Inside a block. The command number is the routing key.
    InBlock { cmdnum: CommandNumber, body_kind: BodyKind },
}
```

This is the same state machine the orientation doc describes
(`tmux-protocol.md §7`) — two states, strict, with one type-field
change (`InBlock { cmdnum }` instead of the current singleton sink).

### 6.2 The submit lifecycle

```
         submit()                  %begin              %end/%error
   idle ──────────► Submitted ───────────► InFlight ───────────► Terminal
                       │                      │                    │
                       │                      │  consumer cancels  │
                       │                      ▼                    │
                       │                Cancelling ────────────────┘
                       │                      │
                       ▼                      ▼
                  DroppedBeforeSend     DroppedAfterSend
```

The states are book-keeping inside `InflightEntry`; the runtime does
not need a separate enum. `cancel()` flips the `cancelled` flag; the
runtime routes body to a discard sink; the terminal still publishes
(kind = `Cancelled`).

### 6.3 The output demand state machine

Orientation §2.3 contract 8:

```
       enable()         observe-enable-ack        disable()
   Off ──────► PendingEnable ──────────────────► On
                  │                                │
                  │  cancel                       │  cancel
                  ▼                                ▼
              Cancelling                       PendingDisable
                  │                                │
                  │  observe-disable-ack          │
                  └──────────◄────────────────────┘
                                  │
                                  ▼
                                Off
```

The `refresh-client -f no-output` toggle is a tmux command, so the
runtime submits it like any other and uses its `%begin..%end` to
confirm the transition. The state machine is on the runtime side; the
mailbox doesn't see it.

---

## 7. The handle, briefly

The handle is the consumer-side wrapper around `MailboxCore<T>`. The
shape is settled enough to sketch but is **not** in this act's scope
beyond what's needed to make the boundary concrete.

```rust
pub struct Handle<T> {
    mailbox: Arc<Mutex<MailboxCore<T>>>,
    cancel_drop_token: CancelDropToken,
    runtime_ref: Weak<RuntimeHandle>,
}

impl<T> Handle<T> {
    pub fn recv(&mut self) -> Result<T, TerminalRecord> { ... }
    pub fn try_recv(&mut self) -> Result<Option<T>, Option<TerminalRecord>> { ... }
    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Result<T, TerminalRecord>> { ... }
    pub fn cancel(&self) { ... }
}

impl<T> Drop for Handle<T> {
    fn drop(&mut self) {
        // Set cancel; wake the runtime; do NOT block; do NOT wait
        // for terminal. The terminal_outcome is observable later
        // through a separate accessor on the runtime side, if the
        // catalog/runtime choose to support it.
    }
}
```

The `Arc<Mutex<…>>` on the mailbox is the cost named in the
orientation doc (§4.5). It is the price of having the option; the
runtime can layer a lock-free fast path on top if measurements say
the lock is hot, but that's an optimization, not a design choice.

---

## 8. Replay conformance: how this act is falsified

A draft that cannot be falsified is not a draft. This act's claims
are:

1. **Command-number demux is sufficient.** No reply ever arrives for
   a command that was not submitted, and no reply is ever routed to
   the wrong handle. Falsification: a recorded wire trace in which
   two commands are pipelined and the replies arrive with a
   `(cmdnum, mailbox)` pairing the runtime would misroute.
2. **Strict framing is sufficient.** No notification ever appears
   inside a block. Falsification: the probe script
   `midstream.py` (or its successor) producing a trace in which a
   `%output` line arrives between `%begin` and `%end` of a
   `list-keys` reply.
3. **The Notify seam is correct.** No push is ever lost between
   `push`/`terminate` and the consumer's next `try_recv`. No
   spurious wake is ever generated. Falsification: a stress test
   driving many concurrent pushers and one consumer through a
   recorded trace, observing either a lost item or a missed
   terminal.
4. **The handle survives drop.** After a handle is dropped, a
   `terminal_outcome` query on the runtime still returns the
   terminal. Falsification: dropping a handle before its terminal
   arrives, then observing the runtime report the command as
   "submitted but no terminal ever observed" when in fact the
   terminal is sitting in the dropped mailbox.
5. **Cancel drains, doesn't kill.** A cancelled command's body
   still flows through the runtime and is still framed correctly
   (so the next command's `%begin` is not misrouted), but is
   discarded before reaching the mailbox. Falsification: a
   cancel mid-block followed by a second command's `%begin`
   producing a `(cmdnum, mailbox)` misroute.

The replay probe in `.test-agent/tmux-pipelining/` is the substrate
for falsification 1 and 2. Falsification 3, 4, 5 need a separate
synthetic harness because the protocol probe can't generate lost
wakeups or premature drops — it can only generate correct wire
traces.

---

## 9. A walkthrough: the watch scenario end-to-end

The watch scenario is the load-bearing forcing function
(orientation §2.7). Walking it through this act's architecture:

1. **User:** `runtime.watch_pane(pane_id = 5)`.
2. **Runtime:** submits `refresh-client -B pane-content-%5:42` with
   `terminal_only = false`, `body_kind = Rows`, `schema =
   catalog.schema_for("pane-content")`. Returns a `Handle<WatchEvent>`.
3. **Consumer:** drives the handle via `try_recv` (sync) or
   `poll_recv` (async). Each `WatchEvent` is a coalesced slice of
   pane output bytes.
4. **Tmux:** the subscription emits `%subscription-changed pane-content-%5:42 on`
   once the subscription is live, then `%output %5 \015…` lines as
   the pane produces output, with the subscription name tagging each
   line via the catalog's notification routing.
5. **Runtime:** notifications are routed to the handle by scope (pane
   id + subscription name). The mailbox is the same core as for query
   replies; the schema is different.
6. **Consumer:** sees `%output` lines appear in the `Handle<WatchEvent>`
   alongside (or interleaved with) any concurrent query replies. Both
   the sync and async APIs work; the consumer chose one at
   construction.

The handle outlives any one query; it is cancelled by `Drop`, and the
`refresh-client -B … -U` unsubscribe command is submitted by the
runtime's drop glue before the handle's mailbox is fully closed.

This walkthrough is not novel — it recapitulates the orientation
doc's §2.7 — but it is a **concrete** check that the architecture in
this act supports the namesake use case without a special-case path.

---

## 10. What this act does not decide

Per the orientation doc's discipline (its §9), this act defers:

- **§7.1 Worker topology.** The two cores are agnostic to whether the
  driver is a sync thread or an async task. Picking one needs
  measurement; this act only requires that the choice be made later
  without changing the core APIs.
- **§7.2 Pipelining depth.** The runtime permits N outstanding
  commands; the default N is `[open]`. The act defines
  `PermitsExhausted`; it does not pick the default.
- **§7.3 Subscription scope algebra.** The runtime routes
  notifications by scope; the scope language itself is a separate
  act.
- **§7.4 Multi-client output races.** The runtime is correct for the
  local view; whether the local view predicts server behavior across
  a second control client is `[probe-needed]`.
- **§7.5 Lifecycle and re-attach.** The runtime has a `Dead` state
  with a recoverable flag; the act does not specify re-attach
  semantics because the protocol gives no correlation
  (`tmux-protocol.md §6`).
- **§7.6 Catalog generation.** The catalog is treated as data; the
  generation mechanism is downstream.
- **§7.7 Migration.** The act does not propose a path for the
  current sync `ControlSession::execute` users. A separate act
  addresses that.
- **§5 Catalog kind question.** The act treats the catalog as a
  single `Arc<SchemaCatalog>`; whether the catalog is one type or
  several is open and the act does not foreclose it.

---

## 11. Build order

A draft act that does not say what to build first is incomplete. The
build order below is the smallest sequence that exercises every claim
in §8.

1. **`MailboxCore<T>` + `Notify` + `Receive` types.** Unit tests for
   the lost-wakeup rule (falsification 3). No runtime, no protocol.
2. **`RuntimeCore` framing state machine.** Reads lines, demuxes by
   command number, routes to a `Vec<MockMailbox>` for the test.
   Falsification 1 + 2 from recorded traces.
3. **`Handle<T>` wrapper.** Sync `recv` and async `poll_recv`
   adapters on top of `MailboxCore`. Falsification 4 (drop survival).
4. **Cancel path.** Submit, cancel mid-block, observe discarded body
   and published terminal. Falsification 5.
5. **Attach/probe phase.** A separate act; this act's runtime has a
   `ToRuntime` route that the attach act populates. The two acts
   meet at the `RuntimeEvent::BlockTerminal` boundary.
6. **Schema-driven decode.** The catalog becomes data the runtime
   consults. A separate act; this act's runtime has a
   `SchemaRef` field that the schema act fills in.
7. **Output demand state machine.** The `Off / PendingEnable / On /
   PendingDisable / Cancelling` machine from §6.3. A separate act.
8. **The driver.** The smallest possible `std::process::Command`
   driver that calls `pump_line` for each stdout line. The driver is
   adapter code; it is not part of the core.

Each step is independently mergeable and independently falsifiable.

---

## 12. What I am uncertain about

Honest accounting, per the wave's discipline:

- **The `Either` arm of `NotifyInner` may be over-engineering.** I
  include it because the cross-boundary case is named in the
  orientation doc (§4.4) and excluding it requires a runtime error
  or a "this handle is sync-only" / "this handle is async-only"
  distinction at construction. The cross-boundary case is rare; the
  arm may be removable in a follow-up.
- **The `Lock` choice for the mailbox (`Arc<Mutex<…>>`) is the
  default, not a measured decision.** The orientation doc (§4.5)
  acknowledges the cost; measurement is a separate act.
- **The `Either` arm of `FramingState` (`InBlock { cmdnum,
  body_kind }`) bakes `body_kind` into the framing state.** This is
  correct (the body kind is known at submit time and doesn't
  change) but it ties the framing to the catalog's notion of body
  shape. A purer sans-IO framing would carry only `cmdnum` and let
  the lookup of `body_kind` happen at the route site. The trade is
  one extra `BTreeMap` lookup per body line vs. one fewer field on
  the state; I picked fewer-lookup for the hot path, but the other
  choice is defensible.
- **The `ToRuntime` route in `ReplyRoute` is a placeholder for the
  attach/probe phase.** The attach act will replace it with a typed
  intake; this act uses the untyped variant to keep the boundary
  concrete without committing to the attach design.
- **The body-budget on `MailboxCore` is in bytes, but the
  `MailboxItem::Row(T)` variant has no natural byte size.** The act
  uses `size_of::<T>() + alignment_padding` as a proxy. For
  variable-sized items (`Raw`, `Output`) the byte size is exact.
  This is a rough edge; a follow-up might split into
  `MailboxCore::push_counted(item, byte_size: usize)` for
  predictability.

Each uncertainty is named so a follow-up act can sharpen it.

---

## 13. References

- [`.design/control2/lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) —
  the orientation doc; this act is one route through its map.
- [`.design/control2/tmux-protocol.md`](/.design/control2/tmux-protocol.md) —
  the protocol reference; §2 and §3 are the empirical basis for
  command-number demux.
- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current sans-IO line dispatcher; the model for the `FramingState`
  state machine.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) —
  the current sync transport; the thing this act replaces.
- [`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) —
  the probe scripts; the substrate for falsification 1 + 2.
- [`.design/command/stream2-syn2.glm-5-2.md`](/.design/command/stream2-syn2.glm-5-2.md) —
  the converged architecture; the bilateral catalog/runtime split
  this act inherits.
- [`.design/command/stream3.gpt-5-6-terra.md`](/.design/command/stream3.gpt-5-6-terra.md) —
  the runtime-side operational spec; §4, §5, §11 are dissolved by
  this act.
- [`.design/command/stream3-continued.glm-5-2.md`](/.design/command/stream3-continued.glm-5-2.md) —
  the cross-cutting fills (error taxonomy, observability,
  conservative refresh, layered resource limits, lifecycle,
  coalescing default); this act does not contradict any of them
  and inherits all.
