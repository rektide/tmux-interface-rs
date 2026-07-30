---
type: Design synthesis
title: Command architecture - invocation, query schemas, and safe transports
description: A future-facing synthesis of the command-architecture design wave. It separates raw tmux syntax from typed query contracts while unifying their structured invocation, serialization, schema, decoder, and transport seams.
resource: /.design/command/proposal2-syn.gpt-5-6-terra.md
tags: [architecture, commands, control-mode, transport, queries, formats, codegen]
status: draft
generated: { by: ai:gpt-5-6-terra, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: glm-original
    resource: /.design/command/proposal.glm.md
    title: Command architecture - factoring construction, transport, and reply
    author: ai:glm
  - id: deepseek-review
    resource: /.design/command/proposal2.deepseek-v4-pro.md
    title: The coupling is the trait
    author: ai:deepseek-v4-pro
  - id: glm-review
    resource: /.design/command/proposal2.glm.md
    title: Command architecture - a grounded review and the seam I'd actually cut
    author: ai:glm
  - id: terra-review
    resource: /.design/command/proposal2.gpt-5-6-terra.md
    title: Command architecture - syntax, queries, and transports
    author: ai:gpt-5-6-terra
  - id: m3-review
    resource: /.design/command/proposal2.m3.md
    title: Command architecture - a second look
    author: ai:m3
  - id: current-source
    resource: /src
    title: Current tmux-interface implementation
    author: tmux-interface contributors
---

# Command architecture - invocation, query schemas, and safe transports

## Decision

Build toward one structured **Invocation** representation below two deliberately
different public products:

- A **catalog command** describes legal tmux syntax. It remains configurable,
  including caller-owned `-F` formats, and returns an invocation for raw
  execution.
- A **typed query** describes one semantic operation. It owns a fixed output
  schema and a decoder factory, and returns a specific reply type through an
  integrated `execute(query) -> Reply` API.

Both products share invocation construction, versioned rendering metadata,
target values, command aliases, and transport adapters. They must not be one
public `ListPanes` type: a caller-selected `-F` format invalidates the promise
that a particular fixed `Pane` decoder can parse the reply.

This is the best future-facing outcome because it makes the safe path concise,
keeps the raw path genuinely capable, and supplies hard seams for future
transports, generated metadata, and richer tmux command language support.

## Grounding

The current code has the important pieces, but their boundaries do not yet
align:

- [`TmuxCommand`](/src/commands/tmux_command.rs) retains structured argument
  words for subprocess execution, but its `Display` implementation joins those
  words with spaces. It is a display form, not a safe control-protocol encoder.
- [`ControlSession::execute`](/src/control_mode/session.rs#L351) accepts a
  [`Command`](/src/control_mode/command.rs#L15) whose construction state and
  streaming parse accumulator are the same object.
- [`commands::ListPanes`](/src/commands/windows_and_panes/list_panes.rs) lets a
  caller select any `-F` format, while
  [`control_mode::typed::ListPanes`](/src/control_mode/typed.rs#L62) owns a
  six-field format and decoder. These are different contracts, not accidental
  copies.
- [`FormatsOutput::from_string_ext`](/src/formats/formats_output.rs#L40)
  separates values with a raw character and indexes its registry unchecked. Its
  row format and field-list maintenance are correctness liabilities, not merely
  boilerplate.

The design therefore cannot simply make the existing catalog builders implement
the current control-mode `Command` trait. That would retain two defects: unsafe
flattening of structured argv for control mode, and per-execution decoder state
inside a reusable command specification.

## Destination

```text
                   integrated public operations
  query::PaneSummary, query::FullPanes, query::SplitWindowReported
          fixed invocation constraints + schema + decoder factory
                                  |
                                  v
                         Invocation (one command)
                    name + ordered argument words
                         /                     \
                        v                       v
       subprocess adapter                   control adapter
       argv, command lists                  one encoded command line
                        \                     /
                         v                   v
                       ReplyDecoder drives reply lines

  catalog builders ------------------------------------------------>
  all legal syntax, caller-selected output, Invocation or CommandList
```

The directory and type names in this diagram are illustrative. The durable
commitments are the ownership boundaries below.

### 1. Invocation is the syntax boundary

`Invocation` represents exactly one tmux command as a command name and ordered
argument words. Its representation preserves word boundaries and has no quoted
or shell-escaped strings.

```rust
pub struct Invocation {
    name: CommandName,
    words: Vec<String>,
}

pub struct CommandList {
    invocations: Vec<Invocation>,
}
```

`CommandList` owns structural sequencing. The string `";"` used as a value is
therefore never confused with the separator between two invocations.

The subprocess adapter passes `Invocation` words directly to
`std::process::Command`; it may accept a `CommandList`. The typed control path
accepts **only one** `Invocation`, because its one in-flight reply slot maps one
submitted command line to one `%begin`/`%end` block. A sequence is not a query.

`TmuxCommand` should be adapted into this model rather than flattened or simply
renamed. In the long term, distinguish:

- tmux *client process* options, environment, socket selection, and binary path;
- a single tmux *language invocation*;
- a structural list of invocations.

That separation removes the current mixing of environment, command name,
arguments, display formatting, and subcommands in one compatibility type. Keep
the existing `TmuxCommand` API as an adapter until its public migration can be
made deliberately.

### 2. Control serialization is its own deep module

Control mode accepts a single tmux-language line, not argv. Only a dedicated
`ControlEncoder` may turn an `Invocation` into that line. It quotes every word
according to tmux's command grammar and appends the one protocol newline. It
returns an error when a value cannot be represented safely; it never falls back
to an unquoted string.

No builder, query, or reply parser may interpolate caller data into a control
line. `RawCommand` remains useful, but becomes an explicitly named raw-control
escape hatch: its caller supplies tmux syntax and consequently owns its grammar
and quoting risk. It is not the bridge used by typed or catalog commands.

The serializer has a simple deletion test: removing it must make it impossible
to submit structured invocations over control mode. Quoting must not reappear
in individual `render()` methods.

### 3. A typed query owns its schema

A query joins a constrained invocation to the output schema it requests and a
fresh decoder for that schema:

```rust
pub trait Query {
    type Reply;
    type Decoder: ReplyDecoder<Reply = Self::Reply>;

    fn invocation(&self) -> Result<Invocation, BuildError>;
    fn decoder(&self) -> Self::Decoder;
}

pub trait ReplyDecoder {
    type Reply;

    fn push_line(&mut self, line: &str) -> Result<(), ReplyParseError>;
    fn finish(self) -> Result<Self::Reply, ReplyParseError>;
}
```

This preserves the ergonomic API:

```rust
let panes = session.execute(query::PaneSummary::new().all())?;
```

The query creates a new mutable decoder for every execution. The invocation is
immutable construction state. The current `Command` trait may become an
implementation detail or evolve into this pair; it must no longer require
`push_body_line(&mut self)` on the command specification itself.

`Query` is intentionally not implemented by a raw catalog builder. For example:

```rust
let raw = commands::ListPanes::new()
    .format("#{pane_id}:#{pane_title}")
    .invocation()?;

let panes = session.execute(query::PaneSummary::new().all())?;
```

Internally, the two may share the flags which make sense in both contexts, such
as target and scope. The query sets its own `-F`; it never offers `.format()`.
The small wrapper is an honest semantic contract, not duplicated command
construction.

Typed reported mutations follow the same rule. `SplitWindowReported` owns `-P`,
the projection format, and an identifier decoder; raw `SplitWindow` remains the
fully configurable mutation builder. Do not use a type-state builder or an
optional reply until an actual ergonomics problem demonstrates their value.

### 4. Projection schemas own field-list knowledge

Each fixed output projection has one schema that specifies, in order:

- the tmux format expression and version availability for every field;
- the field's Rust type, optionality, and decoder;
- the row codec that makes its values unambiguous;
- the result type produced by the decoder.

The schema generates both the `-F` argument and the decoder configuration. A
malformed row is a structured error. It must never panic, silently shorten a
record, or disappear because a decoder skipped it.

Do not standardize prematurely on either current wire shape. `#{q:}` plus
`shlex` handles many hostile values but does not preserve empty fields; raw tabs
preserve empties only under assumptions about field contents. Select a codec per
schema only after tests establish that it represents empty strings, delimiters,
quotes, backslashes, and the tmux values relevant to that schema. A single
well-tested record codec is preferable where possible, but codec correctness is
more important than superficial uniformity.

Focused and full projections remain separate capabilities:

- `PaneSummary` is a compact operational result with fields guaranteed by its
  own query.
- `FullPane` is an explicit diagnostic projection with its full version-gated
  schema.

They share the schema and decoder framework, not necessarily a fabricated common
data struct. The existing `variables::*Ctl` types can become compatibility
facades over full schemas while their public migration is assessed.

### 5. Transports only deliver lines

Both adapters drive the same `ReplyDecoder`:

- The control adapter streams body lines from the existing parser into the
  decoder, retaining its no-intermediate-body property.
- The subprocess adapter captures stdout, splits it into logical output lines,
  and drives the same decoder.

The transport boundary also normalizes the high-level outcome without erasing
diagnostics. A common library error can distinguish invocation construction,
control encoding, process launch/exit, control `%error`, and row decoding, while
retaining subprocess stderr/status or control-block details as context.

This is the correct place to decide whether control mode is the preferred typed
transport. It can be preferred because it also receives notifications, but the
architecture need not demote subprocess to an accidental second-class path:
both adapters consume the same invocation and query contract.

### 6. Targets are role types, not a universal display bound

Every command may expose the ergonomic method name `target(...)`, but the
argument must be the command's grammatical target role:

```rust
SplitWindow::target(TargetPane)
KillSession::target(TargetSession)
ListClients::target(TargetClient)
```

This is not one universal `T: Display` setter. It protects the distinctions
tmux makes among pane, window, session, and client targets, including
version-specific changes to a command's target role. First inventory all target
roles, add the missing client representation, and decide an owned representation
for the new invocation layer. The current borrowed target types are useful
input, not an automatically suitable final public API.

### 7. Version metadata becomes explicit data

The current feature-selected catalog already embodies a version contract. The
new design should preserve that contract deliberately instead of letting the
newer typed layer quietly define a different one.

Version knowledge belongs in reviewed command and projection metadata:

- flag availability and argument grammar;
- target role by tmux version;
- semantic rendering changes such as `split-window` size behavior;
- projection field availability and codecs.

Some of this can be generated, but tmux argspecs and man pages do not encode all
semantic transitions. The checked-in metadata must remain the source of truth;
tmux source/man-page extraction is validation and update input, not unchecked
code generation input.

## Invariants

The architecture is successful only if these remain true:

1. Structured words are never joined with spaces for control mode outside the
   dedicated encoder.
2. A typed query controls every output-affecting flag required by its decoder,
   particularly `-F` and reported-mutation flags.
3. A decoder is fresh mutable state per execution; an invocation is reusable
   immutable state.
4. A control-mode typed execution accepts one invocation, never an arbitrary
   command list.
5. Every selected row is either decoded or produces a reported parse error. No
   unchecked field indexing, silent skipping, or panic is allowed.
6. Full and focused projections share schema machinery without forcing either
   to impersonate the other.
7. Target types encode command-specific tmux grammar; generic display values do
   not bypass that check.
8. Command aliases and version-specific rendering are decided in the shared
   invocation path, never separately by transports.

## Proof Before Migration

The first work is a private, test-covered vertical slice, not a public rewrite.
Use one fixed `list-panes` summary query and leave the current catalog builder,
typed command, controller, targets, and builder library unchanged for the
comparison.

The slice must provide:

1. One structured invocation, one control encoder, and a fixed pane-summary
   schema with a fresh decoder.
2. A subprocess adapter and a control adapter which return equal replies from an
   isolated tmux server.
3. Serializer tests for spaces, quotes, semicolons, backslashes, empty values,
   line breaks, and rejected unrepresentable values.
4. A live test proving tmux receives the intended argument rather than merely
   asserting a plausible emitted string.
5. Schema tests for empty fields and values containing the old separator.
6. A malformed-row test proving a typed error, not a skip or panic.
7. Adapter failure tests retaining useful process and control-mode diagnostics.

Advance only if the slice proves both transport safety and the query-schema
contract. Do not "fix" a failed slice by making `TmuxCommand::Display` magical
or by allowing a typed query to expose arbitrary formatting.

## Migration Path

1. **State policy and inventory.** Define the supported tmux-version contract;
   inventory public macro use, target roles, projection users, and command-list
   use. This decides compatibility boundaries before APIs move.
2. **Prove the private slice.** Implement the invocation, serializer, schema,
   decoder, and dual adapters for one focused query under a private module.
3. **Repair one full projection.** Move panes onto a checked schema and codec
   while retaining `variables::Pane` and its controller as facades. This removes
   the live positional-parser failure mode without forcing a broad rename.
4. **Migrate by reply shape.** Move representatives of fixed rows, full rows,
   single buffers, native output, and reported mutations. Delete an old typed
   implementation only when the corresponding slice proves it redundant.
5. **Adopt the invocation seam for catalog commands.** Preserve existing
   `build() -> TmuxCommand` behavior through an adapter while new code targets
   the structured representation.
6. **Migrate target roles.** Add missing target categories and move one role at
   a time after its grammar and ownership are settled.
7. **Choose builder ergonomics.** Evaluate `bon` only against the proven public
   construction surface. It may reduce setters; it does not make an unsafe
   serializer or version rules correct.
8. **Generate from reviewed metadata.** Only after multiple command and schema
   shapes are proven should an emitter generate builders, documentation,
   compatibility macros, and repetitive schema code. Hand-authored versioned
   rendering rules remain visible data or named hooks.

This order lets correctness and actual contracts lead. It does not let a
generator, a macro, or a builder derive decide the architecture.

## Proposal Review

### `proposal.glm.md`

**Strong:** This is the wave's best factual map. Its three-axis diagnosis
(construction, transport, reply), identification of orphaned targets, honest
assessment of `bon`, and reversible-first migration discipline gave every later
review a usable baseline. It also correctly sees code generation as strategic
leverage rather than a cosmetic cleanup.

**Tone and style:** Expansive architectural survey. It is practical, candid,
and organized around options, tradeoffs, and a step order; it reads like a
senior maintainer mapping terrain before choosing a route.

**Technical approach:** It recommends one cleaned-up command layer whose types
also implement the current integrated streaming `Command` trait, plus shared
reply types. That preserves excellent `execute(command) -> reply` ergonomics,
but the synthesis rejects making the current trait the canonical seam: it
retains parser state on a reusable command and does not distinguish raw custom
format builders from fixed-schema queries.

### `proposal2.deepseek-v4-pro.md`

**Strong:** Its central objection is valuable: `render`, `push_body_line`, and
`finish` in one trait are mechanism coupling, not true factoring. It adds the
critical `-P` mutation case, asks how subprocess output reaches a typed parser,
and calls out macro, lifetime, format-system, and error-model omissions. Its
generator discussion usefully treats the generator as a consequence of a proven
shape, not a competing strategy.

**Tone and style:** Dialectical and rigorous. It reads as a pointed
counter-proposal: quote the premise, identify the tension, then replace it with
an alternative model.

**Technical approach:** It advocates a fully factored `IntoSpec` plus
`FromReply` composition chosen at each call site. The synthesis adopts its
decoder separation but not its public generic composition. A typed query must
own an output schema, so letting callers pair an arbitrary parser with a
configurable `-F` command makes invalid contracts easy. Keep the factoring
internal; provide the integrated query interface publicly.

### `proposal2.glm.md`

**Strong:** This review finds the most consequential shared mechanics: both
transports can feed the same reply parser; existing `TmuxCommand` preserves
argv structure; `cmd_alias` currently diverges; and Layer B's positional parser
has a clear direction of improvement. Its correction that target types are
role-specific rather than one global setter is essential. The parser-as-separate
state-machine design directly informs this synthesis.

**Tone and style:** Evidence-led correction. It is assertive but fair, using
source citations to narrow claims and distinguish facts from design judgment.

**Technical approach:** It retains an integrated type-level reply association
while moving mutable parsing into a separate `FromLines` parser, renders through
`TmuxCommand`, and aims to converge the legacy variable parser on the newer
row parsing approach. The synthesis keeps the separate decoder and shared
transport drive, but strengthens its render boundary: current `TmuxCommand`
`Display` cannot be the control encoder. It also preserves full and focused
projections as distinct contracts rather than predetermining one merged model.

### `proposal2.gpt-5-6-terra.md`

**Strong:** It identifies the decisive semantic boundary: arbitrary raw
`-F` command construction and typed fixed-schema querying cannot be the same
public type. It also exposes the unsafe `TmuxCommand::Display` bridge and the
control-mode command-list mismatch, then turns both into a concrete private
experiment with adversarial serializer and codec tests. Its schema-first remedy
for the field-list duplication correctly treats that work as a wire-contract
repair, not just macro reduction.

**Tone and style:** Product- and contract-oriented. It is more conservative
than the other reviews, deliberately narrowing the first change and using
explicit decision gates to prevent an attractive abstraction from outrunning
its proof.

**Technical approach:** It proposes structured invocation, a dedicated control
encoder, queries with decoder factories, raw catalog builders, and schemas that
generate format/decode pairs. This synthesis takes that architecture as the
base, clarifies the long-term separation of client process options from tmux
language invocations, and incorporates the other proposals' target, version,
and generator constraints.

### `proposal2.m3.md`

**Strong:** It makes the fourth duplication axis impossible to ignore: a
projection field list is duplicated through result structs, format construction,
and parse registration. It also usefully challenges the claim that target
migration or a generator alone demonstrates the architectural thesis, and it
keeps reported mutations visible as a first-class product decision.

**Tone and style:** Constructive cross-review with a maintainability lens. It
is energetic, concrete, and prioritizes small, reversible changes that remove
real maintenance burden.

**Technical approach:** It favors collapsing field-list duplication with a
macro, then extending the current integrated `Command` model so a catalog type
serves both subprocess and control mode. The synthesis agrees that schemas must
be the one source of field-list knowledge and that generator work comes later.
It does not make a macro the initial solution: a macro can preserve an unsafe
separator protocol. Establish and test the schema codec first, then use a
declarative table or macro to eliminate repetition.

## Final Assessment

The design wave consistently rejects continuing three parallel command worlds.
Its strongest combined conclusion is more precise:

> Unify the structured syntax and schema machinery below the API, not command
> names or mutable command structs above it.

That lets tmux-interface gain one safe control encoder, one reply-decoder model,
one source of projection field knowledge, and one route to generated metadata,
while preserving the two public capabilities callers actually need: arbitrary
raw tmux commands and simple, trustworthy typed operations.
