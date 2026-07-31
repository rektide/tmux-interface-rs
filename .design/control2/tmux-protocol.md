---
type: Protocol reference
title: "The tmux control-mode protocol: what we actually work with"
description: A foundational reference for the wire protocol exposed by `tmux -C`, grounded in `man tmux` and empirical probes against tmux 3.6. Documents the line grammar, reply framing, the per-command correlation number, pipelining semantics, and the guarantee that notifications never interleave inside a reply block. Supersedes the inherited assumption (carried since `stream.md`) that the protocol forbids pipelining — that assumption is empirically false. Written as a reference for downstream design work, not as a corrective.
resource: /.design/control2/tmux-protocol.md
tags: [protocol, control-mode, framing, pipelining, command-number, reference, foundational]
status: stable
generated: { by: ai:glm-5-2, at: 2026-07-31T00:00:00Z }
verified: { by: human:rektide, at: 2026-07-31T00:00:00Z }
stale_after: 2027-07-31
sources:
  - id: man-tmux-control-mode
    resource: man:tmux
    title: "tmux(1) CONTROL MODE section"
    author: tmux
  - id: probe-scripts
    resource: /.test-agent/tmux-pipelining/
    title: "Probe scripts: probe.py, cmdnum.py, midstream.py (tmux 3.6)"
    author: ai:glm-5-2
  - id: current-parser
    resource: /src/control_mode/parser.rs
    title: "Current sans-IO line dispatcher; throws away the command number"
    author: project
  - id: prior-claim
    resource: /.design/command/stream.md
    title: "stream.md §9 — 'Don't pursue pipelining/concurrent queries as a goal. The protocol forbids it (no request-id)'"
    author: ai:glm
---

# The tmux control-mode protocol: what we actually work with

## Purpose

Every runtime design we draw for `tmux -C` is built on claims about what the
protocol gives us. This document states those claims as reference, with the
evidence behind them, so that downstream design work (`lay-of-the-land.md`,
future waves) does not inherit assumptions unexamined.

One prior assumption — that the protocol forbids pipelining because it lacks
a request-id — is empirically **false** and is corrected here. The correction
is large enough that it changes the runtime design space; the rest of this
document records what the protocol actually is.

## 0. What control mode is

A `tmux -C` invocation runs a tmux **client** that exchanges a line-oriented
text protocol over its stdin/stdout instead of drawing a terminal. From the
library's perspective:

- **stdin:** the library writes tmux commands, one per line, terminated by
  `\n`.
- **stdout:** tmux emits three kinds of line — reply framing, reply body,
  and notifications.
- **stderr:** not used for protocol; tmux's own diagnostics.
- **the child process** owns the connection to a tmux **server** (which may
  outlive any one client).

The client is the only endpoint we control. The server may have many other
clients attached (interactive, scripted, or other control-mode clients), all
sharing the same sessions, windows, and panes.

## 1. The three line kinds

Every line tmux emits on stdout is exactly one of:

| kind | example | when |
|---|---|---|
| **framing** | `%begin 1363006971 2 1`, `%end …`, `%error …` | marks the start and end of a reply block |
| **body** | `0: ksh* (1 panes) [80x24] …` | lines between `%begin` and the matching `%end`/`%error` |
| **notification** | `%window-renamed @3 new-name`, `%output %5 \015…`, `%sessions-changed` | unsolicited; tells the client something happened |

Body lines never start with `%` in any documented case, but a body line
**is** permitted to start with `%` if tmux emits one; the framing state
(`in_block`) — not a leading-character test — determines whether a line is
body or notification. This is load-bearing for routing and is documented
below.

## 2. Reply framing and the command number

Quoting `man tmux` verbatim:

> Each command will produce one block of output on standard output. An
> output block consists of a `%begin` line followed by the output (which may
> be empty). The output block ends with a `%end` or `%error`. `%begin` and
> matching `%end` or `%error` have three arguments: an integer time (as
> seconds from epoch), **command number** and flags (currently not used).
>
>     %begin 1363006971 2 1
>     0: ksh* (1 panes) [80x24] [layout b25f,80x24,0,0,2] @2 (active)
>     %end 1363006971 2 1

The middle number — **command number** — is the load-bearing fact in this
document. It is:

- **Per-command.** Every command the client sends produces exactly one
  reply block, and that block carries the command's number on both `%begin`
  and the matching `%end`/`%error`.
- **Monotonic across the connection.** Verified empirically against tmux
  3.6: 20 sequential `display-message` commands produced command numbers
  `[480, 481, …, 499]` with diff = 1 at every step. A 50-command burst
  produced `[506, …, 555]`, also diff = 1 throughout.
- **Global across the control client.** The startup block (the implicit
  reply for the attach/new-session command that opened the session) gets a
  number too; the counter continues from there. It does not reset per
  command type, per target, or per pane.
- **Carried on `%error` too.** A failing command produces
  `%begin <t> <N> <f>` / `%error <t> <N> <f>` with the same `N`. Empirically
  confirmed: `list-sessions -t does-not-exist-XYZ` returned `num=501
  term=%error body='parse error: …'` between two successful commands with
  numbers 500 and 502.
- **Flags field.** `man tmux` says "currently not used". Empirically:
  startup block was `flag=0`; every user-issued command was `flag=1`. The
  field is not load-bearing for routing.

The current parser at [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs)
matches only the literal `%begin` / `%end` / `%error` prefix and discards
these numbers. The correlation token the protocol provides is currently
thrown away. The doc comments on `set_inflight` and `inflight_free`
(`parser.rs:38-48`) describe the **local** consequence of that choice —
there can only be one in-flight slot because we don't read the token that
would let us have many. They do not describe a protocol constraint.

## 3. Pipelining semantics

tmux accepts **HTTP/1.1-style pipelining** on its control-mode stdin:

- The client may write multiple commands in a single write, or in many
  writes, with no obligation to wait for any reply before sending the
  next. Empirically: 50 commands in one write → 50 reply blocks, perfectly
  ordered, command numbers diff = 1 throughout.
- The client may submit a new command **while a previous reply is still
  streaming**. Empirically: sent `list-keys`, read partial body and
  confirmed we were between `%begin` and `%end`, then sent a second
  command. tmux accepted it; the first reply (`num=293`) ran to
  completion; the second reply (`num=294`) was then produced.
- The server processes commands **serially per control client**. In the
  long-then-many-short test, `list-keys` (290 body lines) finished entirely
  before the 10 subsequent commands' replies began. Pipelining removes
  client-side round-trip latency; it does not parallelize server-side
  processing.

Practical consequence: command submission and command processing are
**decoupled**. A client may queue as much as it wants; tmux drains in
submission order, one at a time, and stamps each reply with its command
number.

## 4. Notification semantics

Notifications (`%window-renamed`, `%output`, `%sessions-changed`,
`%layout-change`, `%client-detached`, …) are how tmux tells the client
about state changes that were not necessarily caused by the client's own
commands.

`man tmux` is explicit:

> In control mode, tmux outputs notifications. **A notification will never
> occur inside an output block.**

Verified empirically: with a pane actively emitting `%output` while
`list-keys` produced a 271-line reply, **zero** `%`-prefixed lines
appeared inside any block. The parser's `in_block: bool` switch at
[`parser.rs:75-77`](/src/control_mode/parser.rs) is therefore safe: a
strict two-state machine (`OutsideBlock` / `InBlock`) routes every line
correctly. There is no third "interleaved" state to design for.

Notifications are also uncorrelated to commands. There is no field on a
notification that says "this `%window-renamed @3 new-name` was the
consequence of `rename-window -t @3 new-name`". The client may *suspect*
causation by timing, but the protocol offers no proof. The
`%subscription-changed` notification has its own per-subscription name
that the client assigned when it set up the subscription via
`refresh-client -B`, but that is correlation to a *subscription*, not to a
command.

## 5. `%output` and friends

The notifications that carry terminal bytes:

- **`%output <pane-id> <value>`** — value is octal-escaped terminal bytes
  the pane emitted. The default for control-mode clients.
- **`%extended-output <pane-id> <age> … : <value>`** (tmux 3.2+, requires
  the `pause-after` flag) — adds an age field in milliseconds, intended
  for flow-control.
- **`%pause <pane-id>` / `%continue <pane-id>`** (tmux 3.2+) — emitted when
  flow-control via `pause-after` engages or releases.

Output delivery to a control client is gated by the client's own
`no-output` flag (toggleable via `refresh-client -f no-output`). It is
**client-local**, not server-local: toggling it on this client does not
affect what other clients see. The catalog treats the toggle as catalog
data (`OutputControlPlan`); the runtime manages the lifecycle of that
toggle as a small state machine (`OutputDemand`).

## 6. What tmux guarantees, and what it doesn't

### Guarantees the protocol gives us

1. **One reply block per command**, in submission order, with a unique
   command number that increments by 1 per command.
2. **The command number is on `%begin` and on the matching `%end`/`%error`.**
3. **Notifications never appear inside a reply block.** The
   `OutsideBlock` / `InBlock` state switch is sufficient to route.
4. **Server-side processing is serial per client.** Pipelining is safe;
   the client will never see two reply blocks interleaved.
5. **The startup block is well-formed.** The attach/new-session command
   that opens the control client produces exactly one
   `%begin`/`%end` (or `%error`) block before any notification or
   subsequent reply.

### Things the protocol does *not* give us

1. **No causal linkage between a command and the notification(s) it
   produced.** A `rename-window` is followed some time later by a
   `%window-renamed`; the protocol gives no token tying them together.
2. **No consistency token across queries and notifications.** A query for
   `list-panes` returns a snapshot at some server-internal moment; a
   subsequent `%pane-mode-changed` cannot be proven to be later than that
   snapshot by anything on the wire.
3. **No re-attach correlation.** Closing a control client and opening a
   new one starts the command counter over; nothing on the wire ties the
   new client to the old.
4. **No backpressure signal.** tmux will keep accepting stdin and emitting
   stdout as fast as it can; if the client can't keep up, the OS pipe
   buffer is the only flow control.
5. **No multi-client coordination.** Two control clients on the same
   server both see notifications; their independent command streams are
   not coordinated.
6. **No guarantee that the long-form of any command is stable across tmux
   versions.** Formats and flags evolve; the catalog must carry
   availability data.

## 7. Implications for a runtime design

These are observations, not prescriptions. They constrain the design
space without selecting within it.

- **A runtime may demux replies by command number**, removing any need to
  serialize submissions or to hold a "positional slot" open until
  terminator. The token the protocol provides is the demux key.
- **A runtime may still choose to serialize** for its own reasons
  (simplicity, predictable ordering, easier cancellation). That choice is
  local; it is not forced by the protocol.
- **Cancellation is "stop caring about the reply when it arrives"**, not
  "hold the slot until terminator". The body lines for a cancelled command
  still flow; the runtime may drain and discard them.
- **Strict framing is needed regardless.** Even with command-number
  demux, the parser still has to know whether the current line is body
  (route to the in-flight block's owner) or notification (route by scope).
  The `OutsideBlock` / `InBlock` switch is mandatory; what changes with
  command-number demux is the *type* of the `InBlock` state — it becomes
  `InBlock { command_number }` rather than `InBlock { sink_singleton }`.
- **The startup block is the first command's reply.** Whatever
  attach/probe/baseline dance the runtime does, it produces commands with
  command numbers, and their replies arrive in line with everything else.
  Attach is not a special framing case; it's a sequence of commands whose
  replies must be consumed before the runtime declares itself "Live".
- **Notification routing is wholly separate from reply routing.** A
  notification is parsed by its leading token and dispatched by scope; a
  body line is routed by command number. These are two different
  mechanisms occupying two different framing states. Designs that conflate
  them inherit a confused routing model.

## 8. Reproducing the empirical claims

Three self-contained probe scripts drive tmux 3.6 as a coprocess and
verify every claim above:

```
python3 .test-agent/tmux-pipelining/probe.py      # framing, basic pipelining
python3 .test-agent/tmux-pipelining/cmdnum.py     # command-number semantics
python3 .test-agent/tmux-pipelining/midstream.py  # submit-while-streaming
```

Each script starts its own tmux server on a private socket and kills it on
exit. Output is on stderr. Re-running on a different tmux version would
be the natural way to verify version-dependent claims (especially the
`%extended-output` / `%pause` / `%continue` family at 3.2+).

## 9. What this document is not

- It is **not** a runtime specification. It says what the wire gives us,
  not what the runtime should do with it.
- It is **not** a correction document, despite superseding one prior
  claim. The prior claim is corrected because the evidence demanded it;
  the rest of this document exists to record what the evidence supports.
- It is **not** exhaustive on every tmux notification. The notification
  catalog lives in [`/src/control_mode/notification.rs`](/src/control_mode/notification.rs)
  and in `man tmux`; this document only records the structural facts that
  constrain a runtime design.

## 10. References

- [`man tmux` CONTROL MODE section](man:tmux) — the authoritative source
  on framing and the command-number field.
- [`/src/control_mode/parser.rs`](/src/control_mode/parser.rs) — the
  current sans-IO line dispatcher; throws away the command number.
- [`/src/control_mode/session.rs`](/src/control_mode/session.rs) — the
  current sync transport; one in-flight slot, FIFO queue, positional
  rendezvous.
- [`/src/control_mode/notification.rs`](/src/control_mode/notification.rs)
  — the typed notification surface; complete-field, partial, and
  invalidation-only payloads.
- [`/.design/command/stream.md`](/.design/command/stream.md) — the wave's
  foundational doc; its protocol claim at §9 is corrected here.
- [`/.test-agent/tmux-pipelining/`](/.test-agent/tmux-pipelining/) — the
  probe scripts and their README.
