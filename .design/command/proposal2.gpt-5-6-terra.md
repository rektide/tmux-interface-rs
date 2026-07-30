---
type: Design review
title: Command architecture - syntax, queries, and transports
description: A source-grounded reassessment of the command architecture proposal. It recommends one structured invocation representation shared by transports, while retaining distinct raw-command and fixed-schema query products.
resource: .design/command/proposal2.gpt-5-6-terra.md
tags: [architecture, commands, control-mode, variables, transport, formats, targets]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: glm-proposal
    resource: /.design/command/proposal.glm.md
    title: Command architecture - factoring construction, transport, and reply
    author: ai:glm
  - id: m3-review
    resource: /.design/command/proposal2.m3.md
    title: Command architecture - a second look
    author: ai:m3
  - id: current-source
    resource: /src
    title: Current command, control-mode, variables, formats, and target implementations
    author: tmux-interface contributors
  - id: tmux-source
    resource: https://github.com/tmux/tmux
    title: tmux control-mode and target grammar source
    author: tmux contributors
---

# Command architecture - syntax, queries, and transports

This is an independent third voice in the command-design wave. It reacts to
[`proposal.glm.md`](/.design/command/proposal.glm.md) and the useful field-list
observation in [`proposal2.m3.md`](/.design/command/proposal2.m3.md), but does
not treat either's target shape as settled.

**Verdict:** pursue a unified, structured *tmux invocation* representation,
not a single `ListPanes` type that is simultaneously an arbitrary command
builder and a typed query. Put the ergonomic integrated interface above that
representation: callers should still write `session.execute(query) -> Reply`.
Do not start a generator, mass target migration, or `bon` conversion until a
private vertical slice proves the missing serialization and format-schema
seams.

The key correction is simple:

> Construction and reply parsing are independent only for raw commands. A
> typed reply is a contract over a particular invocation, including its output
> format. Therefore a typed query must own that invocation's format; it cannot
> share an unconstrained `-F` builder as its public interface.

## 0. Provenance

- `[src]` is verified in this checkout, with a local source link.
- `[tmux-src]` is verified in the archived tmux source.
- `[inferred]` is a recommendation or projected design consequence.

The factual observations in sections 1 and 2 are source-grounded; the design
choices there are marked `[inferred]`. Sections 3 through 7 develop the
recommended architecture from those facts.

## 1. What the current layers actually promise

The original proposal rightly identifies harmful repetition, but the three
layers do not all promise the same thing. Their names collide; their contracts
do not.

| current product | its caller controls | its result promise | important constraint |
|---|---|---|---|
| [`commands::ListPanes`](/src/commands/windows_and_panes/list_panes.rs) | all supported `list-panes` flags, including arbitrary `-F` | a `TmuxCommand`, then raw subprocess output | caller owns both output shape and parsing |
| [`PanesCtl`](/src/variables/pane/panes_ctl.rs) | target/all selection, indirectly | an all-fields `variables::Panes` projection | hard-codes a 30-plus-field format and a positional parser |
| [`control_mode::typed::ListPanes`](/src/control_mode/typed.rs) | one target plus a fixed query shape | six-field `Vec<typed::Pane>` | hard-codes a different `-F` schema and a streaming decoder |

That first contract is fundamentally different from the latter two. The
catalog builder intentionally lets this work:

```rust
let raw = ListPanes::new().format("#{any user-selected format}").build();
```

The typed control-mode implementation instead promises that its exact six
fields can be decoded as a `Pane`; it embeds that schema in
`LIST_PANES_FMT` and assumes it in `push_body_line`
([`typed.rs:65-112`](/src/control_mode/typed.rs)). Combining these under a
single `ListPanes: Command<Reply = Vec<Pane>>` silently creates an invalid
state: a caller can set a custom format that the fixed decoder then interprets
as the six-field schema.

This is not a small implementation wrinkle. It is a boundary between two
products:

- A **command builder** describes legal tmux syntax and intentionally permits
  raw/custom output.
- A **query** describes a semantic operation, owns an output schema, and
  promises one result type.

Both should reuse the same flag construction beneath their interfaces. They
should not pretend to be the same public type. `[inferred]`

### 1.1 The missing shared layer is serialization, not just construction

`TmuxCommand::to_vec()` preserves argument boundaries, but
`Display for TmuxCommand` joins those arguments with a space without escaping
([`tmux_command.rs:83-89,281-319`](/src/commands/tmux_command.rs)). That is
fine only as a display/debug convenience. It is not a control-mode encoder.

Control mode writes a newline-terminated string to tmux stdin
([`session.rs:203-217`](/src/control_mode/session.rs)). tmux reads one line and
passes it to `cmd_parse_and_append`
([`tmux/tmux` `control.c:531-559`](https://github.com/tmux/tmux/blob/master/control.c#L531-L559)).
Spaces, quotes, semicolons, and newlines therefore have command-language
meaning. A raw `to_vec().join(" ")` loses the argument boundaries which the
subprocess adapter retained.

This invalidates the proposed direct bridge:

```text
commands::ListPanes::build() -> TmuxCommand -> ControlSession::execute(...)
```

until there is a deliberately tested encoder from structured arguments to a
single tmux command-language line. `typed.rs` already has a local
`shell_quote` helper, which proves the need, but it is not a reusable
serialization boundary ([`typed.rs:39-47`](/src/control_mode/typed.rs)).

There is a second structural difference. `Tmux` can submit a command sequence:
`TmuxCommands` inserts a structural `;` between command invocations
([`tmux_commands.rs:9-16,80-95`](/src/commands/tmux_commands.rs)); `Tmux` can
then execute that sequence as one process invocation
([`tmux.rs:305-312,461-471`](/src/commands/tmux.rs)). `ControlSession` has one
in-flight sink and one typed reply for each line it sends
([`session.rs:351-384`](/src/control_mode/session.rs)). A control-mode typed
query must be one invocation, not an arbitrary command sequence.

So the real reusable unit is not today's `TmuxCommand` flattened to a string.
It is a structured **Invocation** with a command name and argument words.
An explicit **CommandList** may compose invocations for the subprocess path,
but must not be accepted by the one-reply control-query path. `[inferred]`

### 1.2 Reply parsing is stateful implementation, not command state

The current `Command` trait puts request data and streaming parse accumulation
on one object: `render`, `push_body_line(&mut self)`, then `finish(self)`
([`command.rs:15-33`](/src/control_mode/command.rs)). For example,
`typed::ListPanes` contains both `target` and `panes: Vec<Pane>`
([`typed.rs:64-68`](/src/control_mode/typed.rs)).

This works for the current small module. It is the wrong object to make the
canonical command builder:

- A command specification should be reusable, inspectable, and serializable
  before execution.
- A streaming decoder has per-execution mutable state and must not be reused
  after `finish`.
- Bundling both would make every catalog command carry irrelevant reply state
  or force parser implementation details into its construction interface.

The public ergonomics need not become factored. `ControlSession::execute` can
remain integrated while it creates a private decoder for each execution.
`Command` should eventually describe that integrated operation, not dictate
where its parser state lives. `[inferred]`

### 1.3 The full-format bug is a schema and wire-format problem

The second review correctly finds a fourth duplication axis: the full
`Pane` field list is repeated across the struct, format construction, and
positional parse setup. The two sequences in
[`panes_ctl.rs:52-122`](/src/variables/pane/panes_ctl.rs) and
[`pane.rs:131-205`](/src/variables/pane/pane.rs) must stay aligned. The
positional parser then indexes `format.variables[i]` without validating its
length ([`formats_output.rs:40-45`](/src/formats/formats_output.rs)).

A macro that centralizes the field list would improve locality, but it cannot
be the first answer by itself. The present wire contract uses an unescaped
single-character separator and `split(separator)`
([`formats.rs:20-29`](/src/formats/formats.rs)). Any selected field containing
that separator can corrupt row alignment even if the macro makes the two
Rust-side field lists identical. The known panic is only one manifestation.

The durable answer is:

1. Define each projection once as a schema: ordered field name, tmux version
   availability, Rust decoding rule, and field codec.
2. Generate both the format string and the row decoder from that schema.
3. Make malformed row shape a `Result`, never an index panic or a silently
   shortened record.
4. Select and test a quoting/empty-field strategy before mechanically sharing
   every full-field list.

`#{q:...}` plus `shlex` is one candidate, but the existing typed module itself
documents its empty-value limitation ([`typed.rs:9-18`](/src/control_mode/typed.rs)).
The experiment must demonstrate the codec for empty values and hostile data;
it must not inherit a delimiter merely because it is already in use.

## 2. Important non-decisions

### 2.1 Do not make `target()` the first unification

The existing target module is useful evidence, not a ready-made universal
domain model. It exposes pane, window, and session targets only
([`target/mod.rs:30-36`](/src/target/mod.rs)); catalog commands also use
`target-client`, for example `SuspendClient`
([`suspend_client.rs:25-34`](/src/commands/clients_and_sessions/suspend_client.rs)).
The target types are borrowed, and the extended target types themselves borrow
their parent targets ([`target_window.rs:9-15`](/src/target/target_window.rs)).

More importantly, tmux distinguishes target-session, target-window, and
target-pane as command-specific grammatical categories, even where it can
heuristically resolve an unqualified string
([`tmux/tmux` `tmux.1:950-979`](https://github.com/tmux/tmux/blob/master/tmux.1#L950-L979)). A broad
`target<T: Display>` would erase exactly the command-specific validity the
types should protect. It would also accept every unrelated displayable value.

The future direction is one method name *per command*, such as
`SplitWindow::target(TargetPane)` and `KillSession::target(TargetSession)`, not
one union accepted everywhere. First inventory every target role, add the
missing client role, and decide whether a new owned target representation is
worth a public migration. Do that after the invocation seam is proven.

### 2.2 Do not merge focused and full projections by force

`variables::Pane` is a complete, version-gated diagnostic projection with
mostly optional fields ([`pane.rs:22-126`](/src/variables/pane/pane.rs)). The
control-mode `Pane` is a six-field operational summary with required strings
where the query promises them ([`typed.rs:49-60`](/src/control_mode/typed.rs)).
They are not redundant data models. They answer different requests at
different costs.

Keep both capabilities. The convergence target is shared schema machinery and
shared transport adapters, not a forced conversion of a six-field summary into
a fictitious full record. Existing `variables::*Ctl` public types should remain
compatibility facades until real callers and migration cost are known.

### 2.3 `bon` and code generation are implementation choices, not architecture

`bon` can remove manually written setters. It cannot establish a safe control
serializer, decide a query schema, or handle the version-dependent rendering
branches in `build()` bodies. Similarly, code generation currently has no
defined source schema: the repository has man-page harvest scripts, not a Rust
generator, as the first proposal observed.

Adopt neither as the forcing function. After a proven invocation/query design,
evaluate:

- `bon` for a small non-breaking construction cleanup, if its builder surface
  matches the chosen public API.
- a checked-in command metadata schema and generator, if at least several
  commands demonstrate that versioned rendering metadata is stable enough to
  generate. Parsing man-page prose directly should not become the unchecked
  source of truth.

## 3. Recommended destination

The public experience should be integrated. The implementation should have a
deep seam below it.

```text
                         caller-facing, integrated operations
  query::Panes / query::FullPanes / query::SplitWindowReported
                    | fixed output schema + decoder factory
                    v
              command::Invocation
         name + ordered argument words, never a joined string
              ^                           ^
              |                           |
  catalog command builder           query configures its own invocation
  (all legal flags, raw output)     (only flags compatible with its reply)
              |                           |
              +------------+--------------+
                           v
                     transport adapters
          subprocess: argv            control: quoted tmux line
          command lists allowed       one invocation per execute
```

The names are illustrative; preserving `commands` while this is proven is
preferable to a directory rename. The responsibilities are the architectural
commitment.

### 3.1 Invocation is the new single source of command syntax

An `Invocation` is an immutable name plus ordered argument words. It must
preserve the difference between:

- an argument whose value happens to be `";"`; and
- a structural sequence separator between two invocations.

The subprocess adapter consumes words directly through
`std::process::Command::args`. The control adapter has the sole responsibility
to encode each word according to tmux's command language and append exactly one
line terminator. No command builder may hand-roll its own `format!("... -t {}",
...)` for the shared path. `[inferred]`

This gives a concrete deletion test: remove the control serializer. Correct
quoting and command-line construction must not reappear in every typed command.
That makes it a deep module with real leverage.

`RawCommand` remains valuable as an explicit escape hatch for commands which
are deliberately supplied as tmux syntax. It should not become the implicit
bridge from catalog builders to control mode.

### 3.2 Query joins an invocation to a decoder factory

A query is a semantic operation with three inseparable properties:

1. the single `Invocation` it sends;
2. the fixed output schema it asks tmux to produce, when applicable; and
3. a fresh line decoder that produces its reply or a structured parse error.

Conceptually:

```rust
// Sketch only: names and bounds are deliberately not committed yet.
trait Query {
    type Reply;
    type Decoder: ReplyDecoder<Reply = Self::Reply>;

    fn invocation(&self) -> Invocation;
    fn decoder(&self) -> Self::Decoder;
}

trait ReplyDecoder {
    type Reply;

    fn push_line(&mut self, line: &str) -> Result<(), ParseError>;
    fn finish(self) -> Result<Self::Reply, ParseError>;
}
```

`ControlSession::execute(query)` remains the small interface users learn. A
future subprocess typed adapter can run the same query invocation, split its
captured stdout into lines, and drive the same decoder. Error normalization is
an explicit adapter design task: subprocess has exit status and stderr through
[`TmuxOutput`](/src/commands/tmux_output.rs), while control mode has `%error`
blocks. The two paths should return a common library error without pretending
their diagnostic detail is identical.

The generic `Query` mechanics may stay private. Public query types such as
`query::Panes` are preferable to making every caller choose a decoder. This is
factored internally and integrated externally, which resolves the apparent
integrated-versus-factored fork.

### 3.3 Catalog builders and queries can share flags without sharing a type

For `list-panes`, the relationship should look like this:

```rust
// Raw catalog product: caller may choose any valid -F string.
let command = commands::ListPanes::new()
    .all()
    .format("#{pane_id}:#{pane_title}");

// Semantic product: owns a documented PaneSummary schema and its decoder.
let panes = session.execute(query::Panes::new().all())?;
```

Internally, `query::Panes` delegates its shared flags into the catalog
invocation builder and sets `-F` itself. It never exposes `.format()`. That
small, intentional wrapper is not the old accidental duplicate: it owns a
different interface and a stronger result guarantee.

The same rule makes `-P` mutations straightforward. A
`SplitWindowReported` query owns `-P`, its fixed `-F`, and an ID decoder; raw
`SplitWindow` remains the fully configurable mutation builder. No phase or
type-state trick is needed unless a concrete user need proves the two-product
surface too cumbersome.

### 3.4 Projection schemas become the home for field-list knowledge

Place focused and full schemas beside the typed results they decode, for
example `query::panes::{Summary, Full}`. A schema is responsible for its field
order, versions, encoded format, and decoder. The full `variables::Pane` can
initially be backed by a `Full` schema without a public rename.

One macro or declarative table may generate the repetitive Rust structure, but
only after the row codec is explicit and tested. The schema is the source of
truth; generated `Formats` calls are an implementation detail. This removes
the four-way maintenance obligation without freezing the present separator bug
into a larger abstraction.

## 4. The first experiment

Do not alter a public type for the first slice. Add a private,
test-covered `ListPanes` prototype that implements only the new seams. It must
not delete `control_mode::typed::ListPanes`, wire `target::`, add `bon`, or
change a controller yet.

### Scope

1. Represent one `list-panes` invocation as structured name plus argument
   words.
2. Implement a dedicated control-line serializer for that representation.
3. Implement one fixed `PaneSummary` schema and decoder which owns its `-F`.
4. Drive the same query through a subprocess adapter and a `ControlSession`
   adapter, producing equal replies for an isolated tmux server.
5. Keep the existing catalog builder and typed command untouched; this is a
   comparison, not a migration.

### Required tests

- Serializer unit tests prove words containing spaces, quotes, semicolons,
  backslashes, newlines, and empty strings cannot become additional tmux
  syntax.
- A live isolated-socket test proves tmux receives the intended argument, not
  merely that our serializer emitted a plausible string.
- Query tests cover empty optional data and a pane/window name containing the
  old separator. If the selected codec cannot represent them, the experiment
  fails and chooses another codec rather than weakening the parser.
- A malformed row returns a typed parse error and preserves the reason. It
  cannot be skipped and it cannot panic.
- Both adapters surface tmux command failure as an `Err`; tests retain each
  adapter's diagnostics where practical.

### Decision gate

Advance only if the prototype demonstrates all of the following:

- one structured invocation can safely serve both transports;
- a query owns its schema without exposing conflicting raw `-F` control;
- the integrated call site remains as simple as the current
  `session.execute(...)`;
- the decoder can be strict without destabilizing control-session framing;
- the design needs no special case for command sequences or target coercion.

If it fails, retain the existing typed module and fix the failed seam in
isolation. Do not compensate by making `TmuxCommand::Display` more magical or
by scattering control quoting into builders.

## 5. Migration after the gate

1. **Repair the full-projection contract.** Introduce the schema and checked
   row codec for one full projection, likely panes, and make the old controller
   use it while preserving its public return type. This targets a concrete
   correctness liability in [`FormatsOutput`](/src/formats/formats_output.rs).
2. **Expose the shared execution path for one query.** Migrate either the
   current typed `ListPanes` or a new namespaced query to the proven
   invocation/decoder machinery. Delete only duplicate implementation that the
   test proves redundant.
3. **Migrate by reply shape, not command count.** Single-buffer, fixed row,
   native-output, and full-projection queries need separate adapters/decoders.
   Move the next representative from each shape before declaring the mechanism
   general.
4. **Inventory targets.** Catalogue every target category and command role;
   add missing types and decide the owned/borrowed representation. Then migrate
   one target category through the invocation builder with compile-time type
   checks.
5. **Decide the catalog's future.** Only after several commands share the
   builder-to-invocation path should the project choose manual cleanup, `bon`,
   or a metadata generator. At that point code generation emits a proven model
   instead of canonizing an untested one.

## 6. Decisions to make before public migration

These questions are architectural policy, not implementation details:

- **Version contract:** Is control mode required to support every selected
  `tmux_X_Y` catalog feature, or does it have a narrower minimum tmux version?
  Current typed commands contain ungated newer flags such as
  `capture-pane -a` ([`typed.rs:463-492`](/src/control_mode/typed.rs)), while
  the catalog presents a broad feature-selected version contract
  ([`Cargo.toml:22-108`](/Cargo.toml)). The project must state which promise
  wins before sharing command metadata.
- **Compatibility contract:** Is the root-level glob re-export and its type
  collisions a public compatibility concern? It is real today
  ([`lib.rs:499-520`](/src/lib.rs)), but moving types solely to eliminate an
  import collision would not improve the command architecture. Namespace new
  query results first; rename old public types only with an explicit migration
  policy.
- **Projection needs:** Which consumers require the all-fields
  `variables::Pane`, and which require an operational summary? Measure or ask
  before changing either return type. A full projection and a focused query are
  both legitimate if they use one schema/decoder mechanism.
- **Generator source:** If the project later generates catalog code, what
  checked-in metadata defines a flag's version range, target grammar, and
  rendering rule? Do not answer "the man page" until a reproducible parser and
  review workflow exist.

## 7. Final recommendation

The original proposal is right to demand a broad reassessment and to reject
continuing accidental parallel implementations. Its most important adjustment
is this:

> Do not unify names or structs first. Unify the structured invocation and
> output-schema machinery underneath distinct raw-command and typed-query
> interfaces.

That destination preserves caller ergonomics, gives transports a real shared
seam, respects the semantic meaning of `-F`, and makes the field-list repair a
correctness improvement rather than merely a macro exercise. The private
`ListPanes` serialization-and-schema experiment is the next work that can
falsify this architecture cheaply.

## References

- Raw command catalog and arbitrary `-F`:
  [`src/commands/windows_and_panes/list_panes.rs`](/src/commands/windows_and_panes/list_panes.rs)
- Current argv representation and non-escaping display:
  [`src/commands/tmux_command.rs`](/src/commands/tmux_command.rs)
- Command-sequence representation:
  [`src/commands/tmux_commands.rs`](/src/commands/tmux_commands.rs) and
  [`src/commands/tmux.rs`](/src/commands/tmux.rs)
- Control command/reply contract and session writes:
  [`src/control_mode/command.rs`](/src/control_mode/command.rs) and
  [`src/control_mode/session.rs`](/src/control_mode/session.rs)
- Current focused list-panes query and row codecs:
  [`src/control_mode/typed.rs`](/src/control_mode/typed.rs)
- Full pane projection and positional parse machinery:
  [`src/variables/pane/pane.rs`](/src/variables/pane/pane.rs),
  [`src/variables/pane/panes_ctl.rs`](/src/variables/pane/panes_ctl.rs), and
  [`src/formats/formats_output.rs`](/src/formats/formats_output.rs)
- Existing target model:
  [`src/target`](/src/target)
- tmux control input parser and target grammar:
  [`tmux/tmux` `control.c`](https://github.com/tmux/tmux/blob/master/control.c) and
  [`tmux/tmux` `tmux.1`](https://github.com/tmux/tmux/blob/master/tmux.1)
