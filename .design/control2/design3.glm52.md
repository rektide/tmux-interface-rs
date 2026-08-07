---
type: Design act (round 3 — zero-copy buffer strategy)
title: "control2 design3 — bytes::Bytes as the unified wire type, the sans-IO core stays borrowed"
description: A third design act for the control2 wave. design2 established the throughput posture (max_wire=8, max_accepted=32, async co-equal, decoupled writer required) but its type sketches use String/Vec<u8> at every thread boundary — a heap allocation and memcpy per body line, three times on the receive path. This act eliminates the avoidable copies by adopting bytes::Bytes as the unified wire type: the reader reads into a reused BytesMut, splits complete lines as Bytes (O(1), no copy), and every subsequent crossing (bounded channel, CoreEvent, mailbox queue, consumer recv) carries Bytes by move or refcount bump. The sans-IO core (FramingCore, RuntimeCore) is unchanged — it stays borrowed (&str in, FramingOutcome<'a> out). The buffer strategy is a driver-layer concern: the driver owns the Bytes, feeds &str to the core, and bridges borrowed outcomes to Bytes-backed events at the event-construction site. Produces a precise per-path copy audit (one unavoidable copy per direction: the read/write syscall), updated type sketches, memory-bound analysis under Arc-shared buffers, and the %output lazy-decode + chunked-coalescing model.
resource: /.design/control2/design3.glm52.md
tags: [design, design3, control-mode, zero-copy, bytes, buffer-strategy, sans-io, throughput, memory-bounds]
status: draft
generated: { by: ai:glm-5-2, at: 2026-08-01T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-11-01
sources:
  - id: design2
    resource: /.design/control2/design2.glm52.md
    title: "control2 design2 — a pipelined interface-control runtime"
    author: ai:glm-5-2
  - id: syn0-glm52
    resource: /.design/control2/design-syn0.glm52.md
    title: "control2 synthesis (glm-5-2) — the route through the five acts"
    author: ai:glm-5-2
  - id: syn0-ds4f
    resource: /.design/control2/design-syn0.ds4f.md
    title: "control2 synthesis (deepseek-v4-flash) — the demux-capable runtime, proven sync-first"
    author: ai:deepseek-v4-flash
  - id: act-glm52
    resource: /.design/control2/design.glm52.md
    title: "control2 act (glm-5-2) — selections across every seam"
    author: ai:glm-5-2
  - id: act-gpt56t
    resource: /.design/control2/design.gpt56t.md
    title: "control2 act (gpt-5-6-terra) — demux-first transport"
    author: ai:gpt56t
  - id: act-m3
    resource: /.design/control2/design.m3.md
    title: "control2 act (m3) — the sans-IO, command-number-demux foundation"
    author: ai:m3
  - id: orientation-lay
    resource: /.design/control2/lay-of-the-land.md
    title: "Lay of the land — the orientation for this wave"
    author: ai:glm-5-2
  - id: protocol-reference
    resource: /.design/control2/tmux-protocol.md
    title: "The tmux control-mode protocol reference"
    author: ai:glm-5-2
---

# control2 design3 — bytes::Bytes as the unified wire type

## 0. Situation

design2 established the throughput posture: `max_wire = 8, max_accepted =
32`, the decoupled writer as required, the async consumer surface as
co-equal. But its type sketches — inherited from the syntheses — use
`String` and `Vec<u8>` at every thread boundary. Each body line is
allocated and copied three times on the receive path:

1. reader splits the line and sends a `String` through the bounded
   channel (alloc + memcpy);
2. the driver constructs `CoreEvent::Row { line: String }` (alloc +
   memcpy);
3. the core pushes `MailboxItem::Row(T)` to the mailbox (potentially
   another alloc + transform).

At `max_wire = 8` with `%output` streaming, this is a per-line
allocation storm on the hot path — the exact path the crate's namesake
use case ("watch pane %5") exercises.

This act eliminates the avoidable copies. The mechanism: **`bytes::Bytes`
as the unified wire type.** The reader reads into a reused `BytesMut`,
splits complete lines as `Bytes` (O(1) — pointer adjustment + Arc
refcount), and every subsequent crossing carries `Bytes` by move or
refcount bump. The sans-IO core is **unchanged** — it stays borrowed
(`&str` in, `FramingOutcome<'a>` out). The buffer strategy is a
**driver-layer concern**: the driver owns the `Bytes`, feeds `&str` to
the core, and bridges borrowed outcomes to `Bytes`-backed events at the
event-construction site.

This is the sans-IO discipline paying its second dividend: the first
was testability (the core is driven by a test harness without I/O);
the second is **buffer-strategy agnosticism** — the core never sees an
allocation, so changing the buffer strategy is a driver-layer change
that doesn't touch the core.

---

## 1. The copy audit

Precise about what copies, where, and why — before and after.

### 1.1 The receive path under design2 (three avoidable copies)

```
tmux stdout
  │
  ▼  read() — kernel→process copy (UNAVOIDABLE)
reader's read buffer (String or Vec<u8>)
  │
  ▼  [COPY 1] split line, construct owned String — ALLOC + MEMCPY
bounded channel (reader→driver): String
  │
  ▼  driver receives String, feeds &str to FramingCore — zero-copy borrow
FramingOutcome<'a> (borrows the String)
  │
  ▼  [COPY 2] construct CoreEvent::Row { line: String } — ALLOC + MEMCPY
CoreEvent
  │
  ▼  [COPY 3] push MailboxItem::Row(T) to mailbox — ALLOC + (transform or MEMCPY)
MailboxCore<T>.queue
  │
  ▼  consumer recv() — ownership transfer (zero-copy)
consumer
```

Three allocations + copies per body line. At `max_wire = 8` under a
burst, this is 24 allocations in flight before the consumer reads one.

### 1.2 The receive path under design3 (one unavoidable copy)

```
tmux stdout
  │
  ▼  read() into BytesMut — kernel→process copy (UNAVOIDABLE)
reader's BytesMut (reused across reads)
  │
  ▼  split + freeze → Bytes — O(1), NO COPY (pointer adjust + Arc refcount)
bounded channel (reader→driver): Bytes
  │
  ▼  driver receives Bytes, validates UTF-8 once, feeds &str to FramingCore
FramingOutcome<'a> (borrows from Bytes via the validated &str)
  │
  ▼  bytes.slice_ref(line) → Bytes — refcount bump (~10ns), NO COPY
CoreEvent::Row { line: Bytes }
  │
  ▼  push to mailbox — move, NO COPY
MailboxCore<T>.queue
  │
  ▼  consumer recv() — ownership transfer, NO COPY
consumer
```

**Total copies on the receive path: 1** (the `read()` syscall). Every
subsequent crossing is a refcount bump (~10ns) or a move (free).

### 1.3 The send path (unchanged from design2, restated)

```
consumer calls submit(spec)
  │
  ▼  core encodes command → BytesMut — SERIALIZATION (not a copy; new bytes from typed input)
  │
  ▼  freeze() → Bytes — O(1), NO COPY
outbound queue: Bytes
  │
  ▼  writer drains, write_all(&bytes) — kernel copy (UNAVOIDABLE)
tmux stdin
```

**Total copies on the send path: 1** (the `write()` syscall). The
serialization is not a copy — it produces new wire bytes from the
typed command spec.

### 1.4 The two unavoidable transformations

Both directions have exactly one unavoidable copy (the syscall) and at
most one unavoidable transformation:

| path | unavoidable copy | unavoidable transformation |
|---|---|---|
| receive | `read()` kernel→process | UTF-8 validation (O(n) scan, ~10 GB/s with SIMD; paid once per line at the read boundary) |
| send | `write()` process→kernel | command encoding (format string + args → wire bytes; paid once per command at submit) |

The typed decode (`Bytes` → `T`, e.g. parsing a pane-entry row into a
`PaneEntry`) is **conditional** — only paid when the consumer asks for
a typed value. If the consumer is happy with `Bytes` (the `%output`
streaming case, the watch loop), no decode happens.

---

## 2. The buffer type: `bytes::Bytes`

### 2.1 Why `Bytes`

`bytes::Bytes` is an owned, immutable, reference-counted handle to a
byte buffer. Cloning a `Bytes` is an atomic refcount increment (~10ns)
— no allocation, no memcpy. Slicing a `Bytes` (via `slice_ref` or
`slice`) creates a new handle pointing at a sub-region of the same
underlying allocation — also ~10ns. The underlying allocation is freed
when the last `Bytes` handle to it drops.

`bytes::BytesMut` is the mutable counterpart: a growable buffer that
the reader reads into. `BytesMut::split().freeze()` produces a `Bytes`
sharing the allocation — O(1), no copy.

The `bytes` crate is:
- **runtime-neutral** — does not require tokio or any async runtime.
  It is a standalone crate with no runtime dependencies. It integrates
  with tokio's `AsyncReadExt::read_buf` and `AsyncWriteExt::write_all`
  for the async path, and with std's `Read::read` via `BufMut` for the
  sync path.
- **well-audited** — the `bytes` crate is used by hyper, tokio, tower,
  and most of the Rust async ecosystem. Its unsafe surface is small
  and heavily reviewed.
- **zero-copy by construction** — the entire type is designed around
  the invariant that `clone()` and `slice()` do not copy.

If the crate wants to avoid the dependency, a minimal `Arc<[u8]>` with
offset+length tracking would work, at the cost of reimplementing the
slicing logic. design3 proposes `bytes` and notes the fallback.

### 2.2 The lifecycle

```
READER THREAD                          DRIVER THREAD                    CONSUMER THREAD
-----------                            -------------                    ---------------

BytesMut (reused)                      receives Bytes                   holds MailboxHandle<T>
  │                                      │                                │
  ▼  read() appends bytes                 ▼  std::str::from_utf8(&bytes)  │
  │                                      │  (validate once; O(n) scan)    │
  ▼  scan for \n                         │                                │
  │                                      ▼  core.push_line(line_str)      │
  ▼  on \n:                              │  → FramingOutcome<'a>           │
     split + freeze → Bytes              │  (borrows from Bytes)           │
     (O(1), no copy)                     │                                │
  │                                      ▼  match outcome:                │
  ▼  send Bytes through                  │  Body { line: &'a str } →      │
     bounded channel                     │    bytes.slice_ref(line)        │
     (move; no copy)                     │    → Bytes (refcount bump)      │
                                        ▼                                ▼
                                        CoreEvent::Row { line: Bytes }   recv() → MailboxItem<T>
                                        → mailbox.push(item)              ownership transfer
                                        (move; no copy)                   (zero-copy)
                                          │
                                          ▼
                                        drop original Bytes
                                        (refcount decreases; the sliced
                                         Bytes keeps the allocation alive)
```

The driver's bridge from borrow to owned happens at exactly one site:
`bytes.slice_ref(line)` — after the core's `handle_line` returns a
borrowed `FramingOutcome`, the driver converts the borrowed `&str` back
to an owned `Bytes` slice. This is the one refcount bump per body line.

### 2.3 UTF-8 validation

`Bytes` is `&[u8]`, not `&str`. tmux control mode is text-oriented, but
the wire is bytes. The validation strategy:

- **At the read boundary**: `std::str::from_utf8(&bytes)` validates
  once per line. If validation fails, the line is a `ProtocolError`
  (tmux sent invalid UTF-8 — a protocol violation). On success, the
  `&str` is a borrow into the `Bytes` with no copy.
- **The framing core** receives `&str`, not `&[u8]` — it can split on
  whitespace, match header prefixes, and parse numbers without
  re-validating.
- **The consumer** receives `Bytes` (not `&str`) from the mailbox —
  the UTF-8 guarantee is not encoded in the type. The consumer can
  `std::str::from_utf8(&bytes)` again if it needs `&str` (the
  validation is fast and idempotent). Alternatively, the crate could
  expose a `Line(Bytes)` newtype that carries a validated-UTF-8
  invariant and provides `as_str()` without re-validation. design3
  proposes the `Line` newtype (§4.4).

The validation cost: ~100ns per 1KB line (modern CPUs with SIMD UTF-8
validation, e.g. the `simdutf8` crate or the std implementation). This
is 10× cheaper than the allocation+copy it replaces.

---

## 3. The sans-IO core ↔ buffer seam

The core insight: **the buffer strategy is entirely in the driver
layer.** The sans-IO core (`FramingCore`, `RuntimeCore`) never sees a
`Bytes` — it sees `&str` and returns borrowed `FramingOutcome<'a>`.
The driver owns the `Bytes` and bridges borrow→owned at the
event-construction site.

### 3.1 The interface boundary

```rust
// SANS-IO CORE — unchanged from design2. No Bytes, no allocation.

impl FramingCore {
    pub fn handle_line<'a>(&mut self, line: &'a str) -> FramingOutcome<'a>;
}

impl RuntimeCore {
    pub fn push_line<'a>(&mut self, line: &'a str) -> Result<CoreAction<'a>, ProtocolError>;
    pub fn submit(&mut self, spec: SubmitSpec) -> Result<MailboxId, SubmitError>;
    pub fn cancel(&mut self, mailbox: MailboxId);
}

// CoreAction: what the driver should do (construct events, push to mailboxes)
pub enum CoreAction<'a> {
    Write(Vec<u8>),                        // outbound command (pre-encoding; see §7)
    RouteBody { mailbox: MailboxId, line: &'a str },
    RouteOutput { mailbox: MailboxId, chunk: &'a str },
    DeliverTerminal { mailbox: MailboxId, outcome: TerminalOutcome },
    EmitNotification(NotificationLine),
    EmitDiagnostic { line: &'a str },
    CloseSession(CloseCause),
}
```

Note the key change from design2: the core returns `CoreAction<'a>`
(borrowed), not `CoreEvent` (owned). The core says "route this line to
that mailbox" by reference; the driver decides how to materialize the
reference (as a `Bytes` slice, a decoded type, or a discard).

### 3.2 The driver's bridge

```rust
// DRIVER — owns Bytes, bridges borrow → owned

fn on_line(&mut self, bytes: Bytes) -> Result<(), ProtocolError> {
    let line_str = std::str::from_utf8(&bytes)
        .map_err(|_| ProtocolError::InvalidUtf8)?;
    
    match self.core.push_line(line_str)? {
        CoreAction::RouteBody { mailbox, line } => {
            let line_bytes = bytes.slice_ref(line);      // refcount bump, no copy
            let item = self.decode_row(mailbox, line_bytes);
            self.push_to_mailbox(mailbox, item);
        }
        CoreAction::RouteOutput { mailbox, chunk } => {
            let chunk_bytes = bytes.slice_ref(chunk);    // refcount bump
            self.push_to_mailbox(mailbox, MailboxItem::Output(chunk_bytes));
        }
        CoreAction::DeliverTerminal { mailbox, outcome } => {
            self.terminate_mailbox(mailbox, outcome);
        }
        CoreAction::Write(data) => {
            self.outbound.push_back(Outbound::Write(Bytes::from(data)));
            // (or: the core could produce BytesMut directly; see §7)
        }
        CoreAction::EmitDiagnostic { line } => {
            tracing::warn!(line = %line, "unrecognized protocol line");
        }
        CoreAction::CloseSession(cause) => {
            self.close_all_mailboxes(cause);
        }
        // ...
    }
    Ok(())
}

fn decode_row(&self, mailbox: MailboxId, line: Bytes) -> MailboxItem<Bytes> {
    // For MailboxHandle<Bytes>: no decode, pass through.
    // For MailboxHandle<T>: decode Bytes → T here (one parse per row).
    // The decode is conditional on the mailbox's type parameter.
    MailboxItem::Row(line)
}
```

The `bytes.slice_ref(line)` call is the bridge. It takes a `&str` that
was derived from the `Bytes` (via `from_utf8`) and returns a new `Bytes`
pointing at the same bytes. The `line` parameter must point into the
`bytes` — which is guaranteed because both were derived from the same
`from_utf8` call.

### 3.3 Why the core returns `CoreAction<'a>`, not `CoreEvent`

design2 had the core return `CoreEvent` (owned). This forced the core
to allocate: `CoreEvent::Row { line: String }` requires a `String`,
which requires copying the borrowed `&str` into a heap allocation.

By having the core return `CoreAction<'a>` (borrowed), the core stays
allocation-free. The driver, which owns the `Bytes`, materializes the
action into an owned event at the appropriate time. This is the
sans-IO discipline: **the core computes what should happen; the driver
makes it happen.**

This also means the core is testable without any buffer strategy — a
test harness feeds `&str` and asserts `CoreAction` values, with no
`Bytes`, `String`, or `Vec` in sight.

---

## 4. Type changes from design2

### 4.1 `SessionLimits` — read buffer added

```rust
pub struct SessionLimits {
    pub max_accepted: NonZeroUsize,           // default: 32
    pub max_wire: NonZeroUsize,               // default: 8
    pub max_line_bytes: usize,                // default: 64 KiB
    pub max_reply_body_bytes: usize,          // default: 1 MiB (pre-decode, per request)
    pub reader_inbox: ByteQueueLimit,         // bounded; default ~1 MiB
    pub read_buffer_capacity: usize,          // NEW: initial BytesMut capacity; default: 64 KiB
    pub mailbox: MailboxLimits,               // per-handle item + byte budgets
}
```

The `read_buffer_capacity` is the initial size of the reader's
`BytesMut`. It grows as needed (up to `max_line_bytes`) when a single
line spans multiple reads.

### 4.2 `CoreEvent` → `CoreAction<'a>` + `Outbound`

The core no longer produces owned events. Two types replace design2's
`CoreEvent`:

```rust
// What the core wants the driver to do (borrowed from the input line)
pub enum CoreAction<'a> {
    Write(Bytes),                             // outbound (pre-encoded by core; see §7)
    RouteBody { mailbox: MailboxId, line: &'a str },
    RouteOutput { mailbox: MailboxId, chunk: &'a str },
    DeliverTerminal { mailbox: MailboxId, outcome: TerminalOutcome },
    EmitNotification(NotificationLine),
    EmitDiagnostic { line: &'a str },
    CloseSession(CloseCause),
}

// What the writer drains from the outbound queue (owned)
pub enum Outbound {
    Write(Bytes),
}
```

`TerminalOutcome` and `NotificationLine` are small owned types (a few
enum variants + an optional short string); they are not on the hot path
and do not need the `Bytes` treatment.

### 4.3 `MailboxItem<T>` — Bytes-backed

```rust
pub enum MailboxItem<T> {
    Row(T),                                    // T = Bytes (raw) or a decoded type
    Output(Bytes),                             // raw %output chunk; lazy octal decode (§6)
    Terminal(TerminalRecord),                  // retained; survives handle drop
}

// The mailbox is generic over T. The consumer chooses:
//   MailboxHandle<Bytes>       — raw streaming, zero-copy, consumer decodes lazily
//   MailboxHandle<PaneEntry>   — typed; driver decodes Bytes → PaneEntry before push
```

For `T = Bytes`, the entire receive path is zero-copy from `read()` to
consumer `recv()`. For a decoded `T`, one parse per row (at push time);
no intermediate copy.

### 4.4 `Line` — validated-UTF-8 Bytes newtype (optional refinement)

```rust
/// A line of text from tmux, backed by Bytes, validated as UTF-8 at
/// construction. Provides as_str() without re-validation.
pub struct Line(Bytes);

impl Line {
    pub fn from_bytes(bytes: Bytes) -> Result<Line, ProtocolError> {
        std::str::from_utf8(&bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
        Ok(Line(bytes))
    }
    pub fn as_str(&self) -> &str {
        // SAFETY: validated at construction
        unsafe { std::str::from_utf8_unchecked(&self.0) }
    }
    pub fn into_bytes(self) -> Bytes { self.0 }
}
```

If the mailbox stores `MailboxItem<Line>`, the consumer gets a
validated `&str` without re-validation. If it stores
`MailboxItem<Bytes>`, the consumer gets raw bytes and validates if it
needs text. The choice is the consumer's, made at `submit()` time via
the mailbox's type parameter.

---

## 5. Memory bounds under Arc-shared buffers

### 5.1 The sharing model

`BytesMut::split().freeze()` produces a `Bytes` that shares the
underlying allocation with the remaining `BytesMut`. Multiple `Bytes`
from the same read buffer share one allocation. The allocation is freed
when the last `Bytes` (or the `BytesMut`) referencing it drops.

Concretely: the reader reads 64KB into a `BytesMut`. The buffer
contains 100 lines. The reader splits all 100 as separate `Bytes`
handles. All 100 share the 64KB allocation. As the consumer processes
each line and drops its `Bytes`, the refcount decreases. The 64KB
allocation is freed only when the last of the 100 lines is dropped.

### 5.2 The bound

The worst-case memory for receive-path buffers:

```
  read_buffer_capacity            (one BytesMut per reader thread; 64KB default)
+ reader_inbound × avg_line_size  (Bytes in the bounded channel, waiting for the driver)
+ Σ mailbox queues                (Bytes in all mailbox queues, waiting for consumers)
```

Each line is in exactly one place at any time (the channel, or one
mailbox's queue) — the demux model routes each line to exactly one
owner. So the total is bounded by:

```
  max_concurrent_lines_in_flight × avg_line_size
```

Where `max_concurrent_lines_in_flight ≈ reader_inbound_items +
Σ(max_mailbox_items_per_handle × max_accepted)`.

With defaults (`max_accepted = 32`, mailbox limit 64 items, avg line
1KB): `32 × 64 × 1KB = 2MB` of line data in mailbox queues, plus
`reader_inbound` items (~1MB), plus one 64KB read buffer. Total
worst-case receive-path memory: **~3MB**. Configurable via
`SessionLimits`.

### 5.3 The Arc-retention subtlety

Because `Bytes` from the same `BytesMut` chunk share an allocation, a
slow consumer that holds one line from a 64KB chunk keeps the entire
64KB chunk alive — even if the other 99 lines were consumed and
dropped. This is not a leak (the chunk is freed when the slow line is
eventually consumed), but it means the effective memory ceiling is:

```
  number_of_outstanding_frozen_chunks × read_buffer_capacity
```

Not `number_of_outstanding_lines × avg_line_size`. In practice, the
two are similar (a chunk is freed when all its lines are consumed, so
outstanding chunks ≈ outstanding lines / lines_per_chunk). But under a
pathological consumer pattern (holds one line per chunk), the ceiling
is `reader_inbound × read_buffer_capacity`.

Mitigation: the reader can limit the number of frozen-but-not-fully-
consumed chunks (a simple counter), and apply backpressure (stop
reading) when the chunk count exceeds a bound. Or: use smaller read
buffers (e.g. 8KB instead of 64KB) to reduce the per-chunk overhead.
design3 proposes `read_buffer_capacity = 64KB` as a default and notes
the tradeoff (larger buffers = fewer read syscalls but higher
Arc-retention ceiling; smaller buffers = more syscalls but tighter
memory bound).

### 5.4 The outbound bound

The `outbound: VecDeque<Outbound>` holds `Bytes` for commands the core
has encoded but the writer hasn't written yet. Bound:
`max_wire × avg_command_size`. Commands are small (100-500 bytes
typically), so this is negligible (~4KB at defaults).

---

## 6. The `%output` path — lazy decode, chunked coalescing

### 6.1 The problem

`%output` is the hot path (the "watch pane %5" use case). Content is
octal-encoded: `\033` for ESC, `\015` for CR, etc. The raw bytes on the
wire are all ASCII (printable chars + octal escape sequences). The
decoded content is arbitrary bytes.

design2 (via glm52's `OutputRef<'a>`) proposed borrowing the raw bytes
and deferring octal decode into a caller-supplied reuse buffer. This is
correct but the `'a` lifetime couldn't cross thread boundaries into
the mailbox.

### 6.2 The design3 shape: `Bytes` + lazy decode

Under design3, `%output` chunks are stored as `MailboxItem::Output(Bytes)`
— raw, undecoded, sharing the read buffer's allocation. The consumer
receives `Bytes` and decodes lazily:

```rust
impl MailboxHandle<Bytes> {
    /// Decode octal escapes into the supplied reuse buffer.
    /// Zero allocation in steady state; the reuse buffer is reused across calls.
    pub fn decode_output(&self, chunk: &Bytes, buf: &mut Vec<u8>) {
        buf.clear();
        // iterate chunk, expand \NNN sequences into buf
        crate::control_mode::decode_octal(chunk.as_ref(), buf);
    }
}
```

The consumer's watch loop:
```rust
let mut reuse_buf = Vec::with_capacity(4096);
while let Some(MailboxItem::Output(chunk)) = handle.try_recv().into_item() {
    handle.decode_output(&chunk, &mut reuse_buf);
    // use reuse_buf (decoded bytes); chunk is dropped here, refcount decreases
    render_pane(&reuse_buf);
}
```

Zero copy from `read()` to the decoded bytes (the one decode is
in-place into a reuse buffer — no allocation, no intermediate copy).

### 6.3 Coalescing without copy

design2 mentions "coalescing default" for `%output` chunks. Under
design3, coalescing does NOT concatenate (which would copy). Instead:

```rust
pub enum MailboxItem<T> {
    Row(T),
    Output(Bytes),
    OutputChunked(Vec<Bytes>),               // multiple %output lines, coalesced without copy
    Terminal(TerminalRecord),
}
```

`OutputChunked` holds multiple `Bytes` slices (each from a different
read buffer, each refcount-bumped). The consumer iterates chunks and
decodes each into the reuse buffer. No copy until the consumer
explicitly needs contiguous decoded bytes (which it gets from the reuse
buffer).

Alternatively, the mailbox can push individual `Output(Bytes)` items
and let the consumer coalesce in its reuse buffer. The choice between
per-line push and coalesced push is a mailbox-policy decision (item
budget vs. latency), not a copy decision — both are zero-copy.

design3 proposes: **per-line push by default** (simplest; the item
budget bounds the queue), with `OutputChunked` as an opt-in for
consumers that prefer fewer, larger wakeups.

---

## 7. The outbound path — encoding and writing

### 7.1 Encoding

The core's `submit(spec)` takes a `SubmitSpec` (command format + args)
and produces `CoreAction::Write(Bytes)`. The encoding:

```rust
impl RuntimeCore {
    pub fn submit(&mut self, spec: SubmitSpec) -> Result<MailboxId, SubmitError> {
        // ... permit accounting, pending queue insertion ...

        let mut buf = BytesMut::with_capacity(spec.estimated_size());
        spec.encode(&mut buf);               // format string + args → wire bytes
        let wire = buf.freeze();              // O(1), no copy

        // ... assign wire permit, set dispatch state ...

        // Return the Write action to the driver
        // (the driver pushes it to the outbound queue)
    }
}
```

The encoding is a serialization (format string + args → wire bytes),
not a copy. It produces new bytes from typed input. The `BytesMut` →
`Bytes` transition is O(1).

### 7.2 Writing

The writer drains `outbound: VecDeque<Outbound>`:

```rust
fn writer_loop(stdin: &mut impl Write, outbound: &Mutex<OutboundQueue>) {
    loop {
        let items = outbound.lock().drain_all();  // take all pending
        // Batch writes via write_vectored for throughput
        let iovecs: Vec<IoSlice> = items.iter()
            .map(|item| IoSlice::new(item.bytes()))
            .collect();
        let _ = stdin.write_vectored(&iovecs);
        // Or: write each item individually if the platform doesn't support write_vectored
    }
}
```

`write_vectored` passes multiple `Bytes` to the kernel in one syscall
— scatter-gather I/O without copying into a contiguous buffer. For
pipelined commands (8 on the wire), this is 8 `IoSlice`s in one
`write_vectored` call instead of 8 `write_all` calls.

The kernel copies from process to kernel (`write()` syscall —
unavoidable). No intermediate copies.

### 7.3 The outbound queue

```rust
pub struct OutboundQueue {
    items: VecDeque<Bytes>,
    byte_budget: usize,                       // bounds total outbound bytes
}
```

Bounded by bytes (not items — commands vary in size). When full, the
core's `submit` blocks or returns `SubmitError::OutboundFull`. This is
the write-side backpressure that pairs with the reader-side backpressure
(the bounded reader inbox). Together they prevent unbounded memory
growth in either direction.

---

## 8. What this act does not change

- **The sans-IO core** (`FramingCore`, `RuntimeCore`) is unchanged. It
  still works with `&str` and borrowed outcomes. The type signature
  changes (`CoreEvent` → `CoreAction<'a>`) are renamings that make the
  borrowed nature explicit — the core's logic is identical.
- **The demux model** (FIFO + number verification) is unchanged.
- **The dual-permit model** is unchanged.
- **The cancel lifecycle** is unchanged.
- **The driver topology** (reader + driver + decoupled writer) is
  unchanged.
- **The Notify seam** is unchanged.
- **The build order** is unchanged (S1 is still the gate). The buffer
  strategy is an S1 implementation detail, not a new slice.

The only thing that changes is **what types cross thread boundaries**:
`String`/`Vec<u8>` → `Bytes`. That substitution eliminates three
copies per body line.

---

## 9. Falsification

design2's traces (F1–F30) are unchanged — they test protocol behavior,
not buffer strategy. design3 adds buffer-strategy-specific traces:

| # | trace | asserts |
|---|---|---|
| F31 | allocation-free receive path | under a 10K-line/sec `%output` flood for 10 seconds, the allocator reports zero heap allocations in steady state (after warmup). Measured via a counting allocator (`std::alloc::System` wrapper) or `dhat`. The `BytesMut` is reused; `Bytes` handles are refcount-only; the decode reuse buffer is pre-allocated. |
| F32 | memory bound under slow consumer | one mailbox's consumer parks for 5 seconds while the reader continues at full depth. Total receive-path memory stays under `read_buffer_capacity × outstanding_chunks` + `Σ mailbox byte budgets`. No OOM; the mailbox's byte budget terminalizes with `ConsumerTooSlow` when exceeded. |
| F33 | UTF-8 validation rejection | a line with invalid UTF-8 (injected in a replay trace) produces `ProtocolError::InvalidUtf8`; the session closes cleanly. No panic. |
| F34 | write_vectored batching | under `max_wire = 8` with 8 pending outbound commands, the writer issues one `write_vectored` call (or a small number), not 8 `write` calls. Asserted via a mock `Write` that counts syscalls. |
| F35 | Arc-retention ceiling | the reader reads 64KB chunks containing 100 lines each; one consumer holds one line per chunk for 10 seconds; total memory stays under `reader_inbound_chunks × read_buffer_capacity`. The chunk-count backpressure (§5.3) fires and the reader pauses. |

**F31 is the headline falsifier.** If the receive path allocates per
line in steady state, the buffer strategy is wrong. The test is
runnable with a counting allocator and does not depend on tmux.

---

## 10. The copy count, restated

| path | copies before design3 | copies after design3 | unavoidable floor |
|---|---|---|---|
| receive (body line) | 3 (channel String, CoreEvent String, mailbox T) | **0** (refcount bumps only) | 1 (`read()` syscall) |
| receive (`%output`) | 3 + 1 decode | **0 + 1 decode** (into reuse buffer) | 1 (`read()`) + 1 (octal decode) |
| send (command) | 1 (encoding) + 1 (Vec→write copy if not vectored) | **0** (encoding produces Bytes directly; write_vectored) | 1 (`write()` syscall) |
| typed decode (conditional) | 1 (Bytes → T parse) | **1** (Bytes → T parse, same) | 1 (parse is a transformation, not a copy) |

The receive path goes from 3 copies + 3 allocations per line to **zero
copies, zero allocations** in steady state. The only cost is one
`read()` syscall copy (unavoidable) and one UTF-8 validation scan
(~100ns per KB).

---

## 11. References

Prior acts in this wave:

- [`design2.glm52.md`](/.design/control2/design2.glm52.md) — the
  throughput posture this act builds on.
- [`design.glm52.md`](/.design/control2/design.glm52.md) — the
  original comprehensive act; `OutputRef<'a>` (§4.1) is the zero-copy
  instinct this act generalizes to all paths.
- [`design.gpt56t.md`](/.design/control2/design.gpt56t.md) — the
  dual-permit model and `SessionLimits` type discipline.
- [`design.m3.md`](/.design/control2/design.m3.md) — the MailboxCore
  contract and the watch-scenario walkthrough.

Syntheses:

- [`design-syn0.glm52.md`](/.design/control2/design-syn0.glm52.md)
- [`design-syn0.ds4f.md`](/.design/control2/design-syn0.ds4f.md)

Orientation:

- [`lay-of-the-land.md`](/.design/control2/lay-of-the-land.md) — §1
  the current parser's per-line allocation (`PaneOutput { String,
  Vec<u8> }` at `parser.rs:144-154`); the instinct to push sans-IO
  through the stack.
- [`tmux-protocol.md`](/.design/control2/tmux-protocol.md) — the wire
  format (line-oriented, `\n`-terminated, octal-encoded `%output`).

External:

- [`bytes` crate documentation](https://docs.rs/bytes) — `Bytes`,
  `BytesMut`, `Buf`, `BufMut`; the zero-copy primitives this act adopts.
- [`simdutf8` crate](https://docs.rs/simdutf8) — SIMD-accelerated UTF-8
  validation (~10 GB/s); the validation cost at the read boundary.

Grounding:

- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current sans-IO parser; allocates `PaneOutput { String, Vec<u8> }`
  per `%output` line (`:144-154`). design3 eliminates this allocation.
