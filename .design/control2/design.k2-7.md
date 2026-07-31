---
type: Design act
title: "control2 act1 — sans-IO runtime + command-number demux"
description: A concrete draft for the next control-mode runtime. Selects sans-IO on both the runtime and consumer sides, command-number reply demux, bounded pipelining, a decomposed catalog, and a streaming handle with a blocking-collect migration shim. Keeps the load-bearing nine from the prior wave except where the command-number finding dissolves them. Written for cross-review before implementation.
resource: /.design/control2/design.k2-7.md
tags: [design-act, control-mode, sans-io, pipelining, runtime, mailbox, catalog]
status: draft
generated: { by: ai:kimi-k2.7-code, at: 2026-07-31T00:00:00Z }
verified: { by: ai:kimi-k2.7-code, at: 2026-07-31T00:00:00Z }
stale_after: 2027-01-31
sources:
  - id: orientation
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — orientation and open seams"
    author: ai:glm-5-2
  - id: protocol
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
  - id: wave-stream3
    resource: /.design/command/stream3.glm-5-2.md
    title: "stream3 — load-bearing nine, catalog side, minimum slice"
    author: ai:glm-5-2
  - id: wave-stream3-continued
    resource: /.design/command/stream3-continued.glm-5-2.md
    title: "stream3-continued — cross-cutting fills"
    author: ai:glm-5-2
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: "Current sans-IO line dispatcher"
    author: project
  - id: current-session
    resource: /src/control_mode/session.rs
    title: "Current sync transport"
    author: project
---

# control2 act1 — sans-IO runtime + command-number demux

## 0. Purpose and scope

This act is a **draft design** for the next control-mode runtime. It takes the
orientation in [`lay-of-the-land.md`](./lay-of-the-land.md) and the protocol
reference in [`tmux-protocol.md`](./tmux-protocol.md) and makes explicit
selections for the seams that were deliberately left open.

It is not an implementation plan. It is a concrete proposal for cross-review:
other voices should try to falsify the choices before we cut code.

The selections are:

1. **Sans-IO on both sides.** The runtime side becomes a pure `RuntimeCore`
   state machine; the consumer side becomes a pure `MailboxCore<T>` state
   machine. Both are driven by thin, swappable drivers.
2. **Command-number reply demux.** The parser stops discarding the command
   number and the runtime routes each `%end`/`%error` to the handle that owns
   its number.
3. **Bounded pipelining.** The runtime can keep multiple commands in flight,
   gated by a permit count that defaults to 1 for safety and can be raised by a
   `SessionProfile`.
4. **A decomposed catalog.** The overloaded `SchemaCatalog` is split into
   `SchemaCatalog`, `CapabilityCatalog`, and `ProjectionCatalog` with explicit
   dependencies.
5. **A streaming handle as the primitive consumer surface.** The existing
   `execute()` becomes a blocking consumer-side convenience over the streaming
   handle.
6. **A sync-two-thread driver as the default.** One reader thread, one pump
   thread; the async driver is a second thin wrapper around the same core.
7. **An enum notify handle.** `NotifyHandle::{Condvar, Waker}` is the default;
   no trait objects, no unsafe `RawWaker` vtable.

## 1. What this act preserves

The act keeps everything the wave converged on that is not dissolved by the
command-number finding:

- The catalog/runtime split.
- The `ObjectState<T>` taxonomy (`Unknown`, `Known`, `Stale`, `Gone`).
- The load-bearing nine, with contract 2 (hold the slot until terminator)
  reformulated as "route by command number; the runtime is allowed to drop the
  consumer handle as soon as the command is submitted."
- The catalog-side shapes from `stream3.glm-5-2.md §4`:
  `OutputControlPlan`, `CapabilityProbe`, `ProjectionCompleteness`,
  `ProjectionEffect`, `MalformedRowPolicy`, `EndPolicy`.
- The cross-cutting fills from `stream3-continued.glm-5-2.md`: unified error
  taxonomy, tracing contract, conservative refresh via `OrderingEvidence`,
  layered resource limits, lifecycle without terminal death, output coalescing.
- The attach phase as a sequence of commands that must complete before the
  runtime declares `Live`.
- The watch scenario as a subscription primitive.
- Replay conformance as the falsification discipline.

## 2. What this act dissolves

- The positional-slot state machine (`AwaitingWrite / AwaitingBegin / Streaming
  / Draining`). With command-number demux the runtime does not need to hold a
  single slot open.
- The capacity-1 writer inbox. The runtime can submit multiple commands in one
  write or many writes.
- The writer-acknowledgement race rules. A failed write can terminate the
  session; the runtime no longer has to prove a command was accepted by
  spotting its `%begin`.
- The `SessionBus`. With a sans-IO mailbox core and an async `Stream` wrapper,
  a single async task with `select!` over handles replaces the bespoke bus.
- The "blocking `recv` is canonical" decision. Both blocking and async are
  first-class wrappers around the same mailbox core.

## 3. Sans-IO architecture: two cores

The crate gains two self-contained state machines, each with no I/O, no
threading, and no async runtime assumptions.

### 3.1 `RuntimeCore`

Owned by the driver thread/task. Holds:

- **Framing state.** `OutsideBlock` / `InBlock { command_number }`.
- **Inflight table.** `HashMap<CommandNumber, Inflight>` keyed by the number
  parsed from `%begin`. Each entry owns the `BodySink` for that command.
- **Permits.** A bounded counter of commands that may be submitted before the
  runtime must stop accepting new jobs. Submits that would exhaust the permit
  budget are rejected with `SubmitError::PipelineFull`.
- **Output-demand state machine.** `OutputDemand::{Disabled, Enabling, Enabled,
  Disabling}` plus the count of active consumers interested in output.
- **Projection store.** A `ProjectionStore` with the current `ObjectState<T>`
  for every tracked object and subscription.
- **Capability snapshot.** Filled during attach; gates which catalog entries
  are available.
- **Terminal state.** `SessionState::{Live, Draining, Dead}`.

The core exposes one feed method and one drain method:

```rust
pub struct RuntimeCore {
    // ... fields above
}

impl RuntimeCore {
    /// Feed one line from tmux stdout.
    pub fn feed_line(&mut self, line: &str) -> CoreOutput;

    /// Pull pending output: stdin bytes to write, completed replies to route,
    /// notification dispatches, terminal state changes.
    pub fn drain(&mut self) -> CoreOutput;

    /// Submit a command. Returns a `MailboxHandle` bound to that command number.
    /// Fails if the pipeline is full.
    pub fn submit<C: Command>(&mut self, cmd: C) -> Result<MailboxHandle<C::Reply>, SubmitError>;

    /// Register a subscription with a callback notify mechanism.
    pub fn subscribe(&mut self, spec: EventSpec) -> Result<SubscriptionHandle, SubscribeError>;
}
```

`CoreOutput` is a small batch of side effects the driver must perform:

```rust
pub enum CoreOutput<'a> {
    /// Bytes to send to tmux stdin.
    Write(&'a [u8]),
    /// A reply block finished; route to the mailbox registered under this number.
    ReplyReady { command_number: u64, result: Result<Box<dyn Any + Send>, Error> },
    /// A notification to dispatch to matching subscriptions.
    Notification(Notification),
    /// Output-demand state changed; write the toggle command.
    ToggleOutput(OutputDemandCommand),
    /// Session is now terminal.
    Terminal(SessionError),
    /// Nothing to do.
    Idle,
}
```

The driver calls `feed_line` whenever a line arrives, then repeatedly calls
`drain` until it returns `Idle`. The order of effects is deterministic.

### 3.2 `MailboxCore<T>`

Shared between the runtime and the consumer. It is the consumer side of one
in-flight command or subscription.

```rust
pub struct MailboxCore<T> {
    /// Rows or notification values that have arrived but not been consumed.
    queue: VecDeque<T>,
    /// Total byte budget for the queue.
    bytes_used: usize,
    /// Terminal record, if the producer has finished.
    terminal: Option<Terminal<T>>,
    /// Consumer wait mechanism.
    notify: NotifyHandle,
    /// Cancellation flag set by the consumer's `Drop`.
    cancel_requested: AtomicBool,
}

pub enum Terminal<T> {
    /// The command completed successfully and produced `T`.
    Ok(T),
    /// The command completed with an error.
    Err(SessionError),
    /// The consumer dropped the handle; the runtime may still be draining the block.
    Cancelled,
    /// The session closed before this command completed.
    SessionClosed,
    /// The consumer was too slow; the runtime dropped data to protect memory.
    ConsumerTooSlow,
}
```

`T` is the element type. For a command reply, `T` is `ReplyRow` or the final
reply depending on the consumer. For a subscription, `T` is `Notification`.

The mailbox enforces the byte budget and item budget. If the producer pushes a
row that would exceed the budget, the producer marks the mailbox `Terminal::
ConsumerTooSlow` and stops pushing rows for that command.

### 3.3 The notify seam

```rust
pub enum NotifyHandle {
    /// Sync consumer: one mutex/condvar pair.
    Condvar(Arc<(Mutex<()>, Condvar)>),
    /// Async consumer: a stored `std::task::Waker`.
    Waker(Arc<Mutex<Option<Waker>>>),
}

impl NotifyHandle {
    pub fn notify(&self) {
        match self {
            NotifyHandle::Condvar(pair) => {
                let (lock, cvar) = &**pair;
                let _guard = lock.lock().unwrap();
                cvar.notify_all();
            }
            NotifyHandle::Waker(cell) => {
                if let Ok(guard) = cell.lock() {
                    if let Some(waker) = guard.as_ref() {
                        waker.wake_by_ref();
                    }
                }
            }
        }
    }
}
```

A sync consumer parks on `condvar.wait(&mut guard)` after checking the queue.
An async consumer replaces the stored `Waker` on each `poll` and wakes when
notified. The mailbox producer never blocks; it only calls `notify()` after a
push.

This is the shape recommended by `lay-of-the-land.md §7.8` as the simplest
allocation-and-unsafe tradeoff.

## 4. Reply routing with command numbers

The parser is extended to parse the command number from `%begin`, `%end`, and
`%error`:

```rust
pub enum LineEvent {
    /// Outside a block; a notification or output.
    Outside { line: String },
    /// Start of a reply block.
    Begin { time: u64, command_number: u64, flags: u64 },
    /// End of a reply block.
    End { time: u64, command_number: u64, flags: u64 },
    /// Error end of a reply block.
    Error { time: u64, command_number: u64, flags: u64, message: String },
    /// Body line inside a block.
    Body { command_number: u64, line: String },
    /// `%exit` with optional reason.
    Exit(Option<String>),
}
```

The parser no longer owns a singleton `BodySink`. Instead, `RuntimeCore` owns
an `Inflight` table:

```rust
pub struct Inflight {
    command_number: u64,
    sink: Box<dyn BodySink + Send>,
    mailbox: Arc<Mutex<MailboxCore<ReplyRow>>>,
    cancelled: AtomicBool,
}
```

On `Begin`, the runtime looks up the command number it assigned at submission
and inserts the `BodySink` and mailbox. On `Body`, it pushes the line to that
inflight's sink. On `End`/`Error`, it finishes the sink and routes the result
to the mailbox, then removes the entry and frees one permit.

If a command is cancelled (the consumer `MailboxHandle` is dropped), the
runtime keeps the inflight entry, drains the body lines to a discard sink, and
routes `Terminal::Cancelled` when the block ends. The command number is freed at
`%end`/`%error`, not at drop.

## 5. Bounded pipelining

The runtime tracks `permitted: usize` and `inflight: usize`. A `submit`
succeeds only if `inflight < permitted`. The default `SessionProfile` sets
`permitted: 1` so the default behavior is the same as today: one command in
flight at a time. A user can opt into `permitted: N` after measuring their
workload.

The wave's permit-transfer admission rule (load-bearing nine #1) is enforced:
- `submit` consumes a permit from the `RuntimeCore` budget.
- A permit is returned only when the matching `%end`/`%error` or a terminal
  error occurs.
- The consumer's mailbox is separate from the permit; a dropped handle does not
  return the permit until the block terminates.

The `SubmitError` taxonomy:

```rust
pub enum SubmitError {
    SessionClosed,
    PipelineFull,
    UnsupportedByCapabilities { operation: &'static str },
    Serialization(Error),
}
```

## 6. Catalog decomposition

The overloaded `SchemaCatalog` becomes three catalogs with a defined
dependency graph:

```rust
pub struct ProtocolCatalog {
    /// Compiled declarations: operation, invocation, reply shape, event payload.
    schema: SchemaCatalog,
    /// How to probe and what each version supports.
    capabilities: CapabilityCatalog,
    /// How replies and events affect the projection store.
    projections: ProjectionCatalog,
}

impl ProtocolCatalog {
    /// Available catalog = compiled declarations ∩ observed capabilities.
    pub fn available_at(&self, observed: &ObservedCapabilities) -> AvailableCatalog;
}
```

- `SchemaCatalog` is pure protocol knowledge. It knows nothing about runtime
  state.
- `CapabilityCatalog` carries the `CapabilityProbe` and `OutputControlPlan`.
- `ProjectionCatalog` carries `ProjectionCompleteness`, `ProjectionEffect`, and
  `OrderingEvidence`.

The `RuntimeCore` holds `Arc<ProtocolCatalog>` and an `ObservedCapabilities`
snapshot. Before a command is submitted, the runtime checks `available_at` and
returns `SubmitError::UnsupportedByCapabilities` if the operation is not in the
intersection.

This addresses `lay-of-the-land.md §5` directly: the catalog is no longer a
single dumping ground.

## 7. Consumer surface

### 7.1 The primitive: `MailboxHandle<T>`

A typed handle to one command or subscription. It is a thin wrapper around the
shared `MailboxCore<T>` plus the consumer-side notify mechanism.

```rust
pub struct MailboxHandle<T> {
    core: Arc<Mutex<MailboxCore<T>>>,
    runtime: Weak<Mutex<RuntimeCore>>,
    command_number: Option<u64>,
}

impl<T> MailboxHandle<T> {
    /// Blocking stream: next item or terminal.
    pub fn next(&mut self) -> Result<T, TerminalError>;

    /// Blocking collect: all rows then the final reply.
    pub fn collect(self) -> Result<T, TerminalError>;

    /// Async stream adapter.
    pub fn into_stream(self) -> MailboxStream<T>;

    /// Cancel this command/subscription.
    pub fn cancel(&mut self);
}

impl<T> Drop for MailboxHandle<T> {
    fn drop(&mut self) {
        // Set cancel_requested and notify the runtime.
    }
}
```

`next` and `collect` are implemented on top of the same mailbox core; they do
not call back into the runtime.

### 7.2 The ergonomic default: `Session::execute`

The existing `ControlSession::execute` signature is preserved as a migration
shim:

```rust
impl Session {
    pub fn execute<C: Command>(&self, cmd: C) -> Result<C::Reply, Error> {
        let handle = self.submit(cmd)?;
        handle.collect()
    }
}
```

This is `execute_collect` from the wave, but the relationship is now explicit:
`collect` is a consumer-side operation over the streaming primitive.

### 7.3 The async wrapper

```rust
pub struct AsyncSession {
    inner: Arc<Mutex<RuntimeCore>>,
    driver: JoinHandle<()>,
}

impl AsyncSession {
    pub async fn execute<C: Command>(&self, cmd: C) -> Result<C::Reply, Error> {
        let handle = self.submit(cmd)?;
        handle.into_stream().try_collect().await
    }
}
```

The async driver uses a `NotifyHandle::Waker` for every consumer mailbox. The
runtime core is identical.

### 7.4 Single-threaded multiplexing

A sync program that wants to wait on many handles uses the async wrapper and a
tokio/async-std `select!`. The orientation's `SessionBus` is not needed because
the mailbox core already provides the cross-boundary notify abstraction.

A sync program that refuses any async runtime can spawn one thread per handle
and use a channel to a central controller. This is accepted as a deliberate
limitation: the sync surface is ergonomic for one command at a time; complex
multiplexing uses the async surface.

## 8. Driver model

### 8.1 Default sync driver

Two threads:

1. **Reader thread.** Reads lines from `tmux` stdout and pushes them into a
   bounded channel `stdout_tx -> stdout_rx`. If the channel is full, the reader
   blocks; this is the OS backpressure.
2. **Pump thread.** Owns the `RuntimeCore`. Loops:
   - Try to pull new jobs from the job queue and submit them to the core.
   - Try to pull lines from `stdout_rx` and feed them to the core.
   - Repeatedly drain the core and perform the effects: write to stdin, route
     replies, dispatch notifications, handle terminal state.

Both threads are joined on `Session::drop`. The `RuntimeCore` is not shared
between threads; it lives only in the pump thread. The only shared state is the
job queue, the stdout channel, and the per-consumer mailboxes.

### 8.2 Alternative async driver

One async task:

```rust
async fn drive_runtime(
    mut core: RuntimeCore,
    mut stdout: impl AsyncRead,
    mut stdin: impl AsyncWrite,
    mut job_rx: mpsc::Receiver<Job>,
) {
    let mut buf = Vec::new();
    loop {
        let line_future = read_line(&mut stdout, &mut buf);
        let job_future = job_rx.recv();
        select! {
            line = line_future => {
                core.feed_line(&line);
            }
            job = job_future => {
                let _ = core.submit(job);
            }
        }
        while let Some(effect) = core.drain() {
            apply_effect(effect, &mut stdin).await;
        }
    }
}
```

The same `RuntimeCore` is used without modification.

## 9. State machine summary

### 9.1 Runtime core

```
[Detached]
    │
    │ spawn + attach command
    ▼
[Startup]  (drain leading block, probe capabilities)
    │
    │ all attach commands complete
    ▼
[Live]  <── submit commands, route replies, dispatch notifications
    │
    │ session error, %exit, EOF, or write failure
    ▼
[Terminal]
```

Inside `Live`, the framing state is:

```
[OutsideBlock]
    │
    │ %begin <t> <N> <f>
    ▼
[InBlock { command_number: N }]
    │
    │ %end / %error <t> <N> <f>
    ▼
[OutsideBlock]
```

Notifications are handled only in `OutsideBlock`. Body lines are routed only in
`InBlock`.

### 9.2 Output demand

Unchanged from the wave:

```
Disabled --(enable + 1 watcher)--> Enabling --(%end of toggle)--> Enabled
  ^                                                        │
  │                                                        │ remove last watcher
  │                                                        ▼
  └──────────────── Disabling <--(%end of toggle) ----------
```

### 9.3 Mailbox core

```
[Open]
    │
    │ producer pushes terminal
    ▼
[Terminal]
```

The consumer observes the queue and terminal independently.

## 10. Migration path

The crate is below 1.0, so breaking changes are acceptable, but the act
proposes a soft migration:

1. Keep `ControlSession` and `ControlSession::execute` as the ergonomic default.
2. Introduce `runtime::{RuntimeCore, Session, MailboxHandle}` as the new
   public primitives.
3. Deprecate `ControlSession` in favor of `Session` after the new runtime has
   enough test coverage.
4. Remove `ControlSession` in a later 0.x release.

Existing command-builder types (`NewSession`, `SplitWindow`, etc.) continue to
render the same command lines; they are the feedstock for both `execute` and
`submit`.

## 11. Falsification criteria

The act is falsified if any of the following is shown:

1. **The enum notify handle cannot support both sync and async without lost
   wakeups.** A test that drives one mailbox with a sync consumer and another
   with an async consumer under heavy contention must not hang.
2. **Bounded pipelining with a default of 1 does not reduce to the current
   behavior.** A replay with one in-flight command at a time must produce the
   same observable results as the current `ControlSession::execute`.
3. **Command numbers are not monotonic in some supported tmux version.** The
   runtime assumes the number in `%begin` matches the submission order. If an
   older or newer tmux violates this, the runtime must be adjusted.
4. **The decomposed catalog cannot express the current command set.** The
   existing `commands/` and `variables/` modules must map cleanly into
   `SchemaCatalog` entries.
5. **A single-threaded sync multiplexer is a real use case that the async
   wrapper cannot serve.** If a concrete consumer cannot take an async
   dependency, the act's dismissal of `SessionBus` is wrong.
6. **The default sync driver with two threads deadlocks under output load.**
   A replay that floods `%output` while a long command is in flight must keep
   the reader and pump responsive.

## 12. Open questions for cross-review

These are not settled by the act; they are the seams the next reviewer should
focus on:

- **What should the default pipelining depth be?** 1 is safe; is there a
  measured value that is better?
- **Should the async driver be implemented before or after the sync driver?**
  The act proposes sync first because it preserves the existing public API.
- **How should the `NotifyHandle` be stored in the mailbox?** The act uses an
  `Arc` inside the enum; is there a cheaper representation?
- **Should the catalog be generated from a single source, or hand-written first
  and generated later?** The act proposes hand-written first, generated later.
- **What is the exact error composition rule?** The unified taxonomy needs a
  concrete `SessionError` type.
- **Should the projection store be in the runtime core or a separate service?**
  The act keeps it in the core for simplicity; a separate actor may be cleaner.

## 13. References

- [`lay-of-the-land.md`](./lay-of-the-land.md) — orientation and open seams.
- [`tmux-protocol.md`](./tmux-protocol.md) — protocol reference and command
  number evidence.
- [`/.design/command/stream3.glm-5-2.md`](../command/stream3.glm-5-2.md) —
  load-bearing nine and catalog side.
- [`/.design/command/stream3-continued.glm-5-2.md`](../command/stream3-continued.glm-5-2.md)
  — cross-cutting fills.
- [`/src/control_mode/parser.rs`](../../src/control_mode/parser.rs) — current
  sans-IO line dispatcher.
- [`/src/control_mode/session.rs`](../../src/control_mode/session.rs) — current
  sync transport.
