---
type: Design synthesis
title: Command architecture — make the code a projection of the metadata
description: A future-sighted synthesis of the command-architecture wave (proposal.glm + four proposal2.* reviews). Affirms the consensus the two prior syntheses reached (Invocation + tested control encoder, catalog/query split, schema-driven replies, parser-off-command, private prototype behind a decision gate), then pushes the moves with the longest half-life: treat command-flags and reply-fields as one capability table the code is generated from, make tmux version a data dimension rather than a cfg lattice, model transport as a trait with a record/replay impl, make control-mode events first-class as a live-query, and retire the _macro.rs layer via a compile-time-checked tmux! macro.
resource: .design/command/proposal2-syn.glm-5-2.md
tags: [architecture, commands, control-mode, variables, parameterization, invocation, schema, transport, codegen, events, versioning, synthesis]
status: draft
generated: { by: ai:glm-5-2, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: proposal-glm
    title: ".design/command/proposal.glm.md — the original map"
    author: ai:glm
  - id: glm-review
    title: ".design/command/proposal2.glm.md — parser-off-command"
    author: ai:glm
  - id: deepseek-review
    title: ".design/command/proposal2.deepseek-v4-pro.md — the coupling is the trait"
    author: ai:deepseek-v4-pro
  - id: gpt-review
    title: ".design/command/proposal2.gpt-5-6-terra.md — syntax, queries, and transports"
    author: ai:gpt-5-6-terra
  - id: m3-review
    title: ".design/command/proposal2.m3.md — the fourth duplication axis"
    author: ai:m3
  - id: syn-glm
    title: ".design/command/proposal2-syn.glm.md — prior synthesis (deep seams to cut)"
    author: ai:glm
  - id: syn-gpt
    title: ".design/command/proposal2-syn.gpt-5-6-terra.md — prior synthesis (invocation, query schemas, safe transports)"
    author: ai:gpt-5-6-terra
  - id: parser-adr
    title: ".design/parser-libraries/discussion.md — stable ADR: framing hand-rolled, winnow for grammars only"
    author: opencode (verified human:rektide)
---

# Command architecture — make the code a projection of the metadata

A third synthesis of the wave: [`proposal.glm`](proposal.glm.md) plus four reviews
([`proposal2.glm`](proposal2.glm.md),
[`…deepseek-v4-pro`](proposal2.deepseek-v4-pro.md),
[`…gpt-5-6-terra`](proposal2.gpt-5-6-terra.md),
[`…m3`](proposal2.m3.md)), read against the two prior syntheses
([`proposal2-syn.glm`](proposal2-syn.glm.md),
[`proposal2-syn.gpt-5-6-terra`](proposal2-syn.gpt-5-6-terra.md)).

**Provenance legend:**

- `[src]` — verified against the tmux-interface source by reading it.
- `[inf]` — projection/opinion, not a verified fact.

The two prior syntheses already converged on a foundation I consider **correct**.
Re-deriving it a third time wastes the reader's attention, so §1 states it
compactly and moves on. The job this doc accepts — the prompt asked for the
*most future-sighted* design — is the **next layer out**: the moves whose
half-life is longest, most of which the wave either defers or names only in
passing. The single thesis is in the title: **the code should be a projection of
a machine-readable description of tmux's surface, not the thing humans edit.**

---

## 1. The consensus foundation (affirmed, not re-derived)

Two syntheses independently reached the same target shape. I agree with it; this
doc builds on it rather than relitigating it. Stated as a checklist so the rest
can reference it:

- **Factored internally, integrated externally.** Public API stays
  `session.execute(query) -> Reply`; underneath, construction / invocation /
  schema / transport are separable. Dissolves the "integrated vs factored" fork.
- **A structured `Invocation` (name + ordered arg words) is the single source of
  command syntax.** It is *never* a joined string. The subprocess path takes its
  words as argv (shell-free, injection-safe); a **dedicated, tested control-line
  encoder** is the sole projection to the control path. `TmuxCommand::Display`
  is *not* that encoder (`[src tmux_command.rs:83-89]` joins with a bare space,
  never escapes). `[src]`
- **Take the parser off the command struct.** A typed command renders and *vends
  a fresh decoder per execution*; the decoder holds the accumulator, not the
  command. The current `Command` trait (`push_body_line(&mut self)`) *is* the
  conflation, not the cure. `[src control_mode/typed.rs:64-68]`
- **Two public products, one internal construction layer.** A *catalog* builder
  owns all legal flags + arbitrary `-F`; a *query* owns a fixed output schema +
  decoder and never exposes `.format()`. Merging them manufactures an invalid
  state. `-P` reported mutations fall out as `*Reported` queries. `[inf]`
- **Projection schemas own field-list knowledge.** One declaration generates both
  the `#{…}` format string and the row decoder; a malformed row is a typed
  `ParseError`, never an index panic (`[src formats/formats_output.rs:40-44]`)
  or a silent skip (`[src typed.rs:96]`). `[src]`
- **Private, falsifiable prototype behind a decision gate** as the first move;
  `bon`, the generator, and the `target::` inventory are implementation choices
  that earn their cost only against a proven shape. `[inf]`

Everything below assumes the above. Where I diverge from the prior syntheses is
in **how far forward to reach** — specifically, I refuse point 6's deferral of
the generator.

---

## 2. The future-sighted thesis: make the code a projection of a capability table

The prior syntheses (and the wave generally) treat code generation as the
*deferred strategic option* — "only after the shape is proven, only after several
commands share the path." This is prudent sequencing. But it smuggles in a
framing that I think is wrong: that the generator is a *consequence* of good
architecture. It is the other way around. **The architecture is well-formed only
when it is generation-native**, because command flags and reply fields are two
facets of one underlying thing — tmux's command surface — and a single
machine-readable description of that surface is the natural source of truth that
the code is *projected* from.

Concretely: introduce a checked-in **capability table** — one declarative
description of the tmux version(s) being targeted — where each row is a
capability (a command flag, or a projection field), annotated with:

- `command`, `flag`/`field`, argument kind, target role;
- `introduced_in`, `removed_in`, `semantic_changed_at` (e.g. `split-window -l`
  flips meaning at 3.1; `-t` target kind changes at 1.5 —
  `[src split_window.rs:119-125,320-344,346-356]`);
- Rust type, optionality, decode rule, field codec.

Then **every artifact that today is hand-maintained in 4–5 scattered places
becomes a projection of this table:**

| today (hand-maintained, drift-prone) | projected from the table |
|---|---|
| the 91 catalog structs + setters (`commands/**`) | generated |
| the `build()`/render bodies + the per-version cfg lattice | generated, version-dispatch keyed by table rows |
| the `_macro.rs` companion layer (`split_window!{}`) | generated (see §6) |
| Layer B's field-list triplication (M3's fourth axis: `formats_output.rs` + `pane.rs::from_str` + `panes_ctl.rs::get_all_ext`) | one projection-field table block |
| Layer C's `LIST_PANES_FMT` consts (`[src typed.rs:70-71]`) | generated from the focused projection |
| the schema's `-F` string + the row decoder | generated, in lockstep by construction |
| `cargo doc`, version-gate matrices, man-page cross-refs | generated |

This is not "do the generator first." It is "design the target so the generator
is the *endpoint that justifies the architecture*, then let the table grow
organically from the proven slice." §8 reconciles this with the (correct)
discipline of not generating into an unproven shape.

**What this kills, that the consensus leaves alive:**

- **The cfg lattice.** Today each flag is gated `#[cfg(feature="tmux_X_Y")]` in
  ~four places per flag (field, setter, build arm, macro arm —
  `[src split_window.rs` and friends`). Version becomes a *data dimension* keyed
  by the table, not a compile-time lattice duplicated per site (§3).
- **M3's fourth axis, natively.** The field-list triplication is one projection
  block in the table; "fields in decoder ⊆ fields in format" is statically
  enforced because they are the *same row*.
- **DeepSeek's macro-layer axis** (§2.2 of its review) — the `_macro.rs`
  companions are generated, not a parallel hand-maintained duplication.
- **The "semantic change at 3.1" curation** that every doc correctly says a
  generator *cannot* infer — it is simply a row's `semantic_changed_at` + a
  named render hook (M3's versioned-render pattern, §4.4 of its review),
  hand-authored *as data*, mechanically dispatched. `[inf]`

---

## 3. Version is a dimension, not a cfg lattice

The wave consistently names the cfg lattice as pain and never proposes its
replacement. The future-sighted move: **tmux version becomes a first-class value
(or type) parameter, and flag availability is a table lookup, not a `#[cfg]`
sprayed four times.** Today the crate expresses "supported versions" as a linear
feature chain in `Cargo.toml` (`tmux_0_8` → … → `tmux_3_6a`,
`[src Cargo.toml:22-108]`) and then re-encodes that chain inside every file. A
generation-native design encodes it once:

```
capability(command=split-window, flag=l, kind=arg,
           introduced=0.8, semantic_changed_at=3.1,
           render=|v, cmd| match v { <3.1 => "-l <size|%>", >=3.1 => "-l <size> | -p <%>" })
```

A caller (or the crate's default) picks a target `Version`; the generated code
monomorphizes or matches on `(flag, version_range)`. One source, not four. This
also resolves the wave's open question "which version contract wins for control
mode?" (GPT §6): control mode targets a *minimum* version stated in the table;
flags below that floor are a build/`BuildError`, not silently absent. The
divergence between Layer A's broad feature-selected surface and Layer C's
ungated latest-only flags (`[src typed.rs:463-492]`) becomes a single declared
policy instead of an accident. `[src]` + `[inf]`

---

## 4. Transport is a trait — and ship a record/replay transport

The consensus's deepest empirical claim is that **one decoder serves both
delivery cadences** (streamed `%begin/%end` lines vs captured-then-split stdout),
because the reply *text* is identical across transports. That claim is only
trustworthy if it is *continuously tested without a tmux binary in CI*. So model
transport as a trait, with `subprocess` and `control` as two impls — and add a
third, **`replay`**, that feeds recorded reply lines (a `%begin/%end` transcript
or a captured stdout blob) through the same decoder.

This does three things the consensus under-weights:

1. **Makes the seam falsifiable in CI.** GPT's required "live isolated-socket
   test" (`proposal2.gpt-5-6-terra.md` §4) becomes a *record-once, replay-many*
   asset: capture the live interaction once, commit the transcript, and the
   decoder's cross-transport parity is asserted on every push without a tmux
   daemon. The replay transport is the *infrastructure* that makes the whole
   "one parser, two cadences" bet auditable.
2. **Anticipates transports that don't exist yet.** SSH-tunneled tmux, a
   libtmux/in-process binding, a future tmux protocol rewrite, a mock for user
   code. A `Transport` trait over `(Invocation, ReplyDecoder) -> Result<Reply>`
   is the insurance; hardcoding two adapters forecloses it.
3. **Gives users a testing primitive.** Callers testing *their* tmux logic get
   the same record/replay the library uses. That is a capability nothing else in
   the Rust tmux ecosystem offers, and it is nearly free given the trait.

`[inf]`

---

## 5. Events make control mode bilateral — and a live query is almost free

Every doc correctly notes control mode is the natural primary transport, and
mentions its asymmetric advantage — notifications (`%pane-changed`,
`%window-renamed`, …) handled by the `Handler`/`Interest` split
(`[src control_mode/command.rs:81-118]`) — only to drop it. The future-sighted
design makes it first-class: a control transport is a **bilateral** channel,
invocations out and events in. An event subscription composes with a projection
schema into a **live query**:

```
// request/response (synchronous, unchanged from consensus)
let panes: Vec<Pane> = session.execute(query::PaneSummary::new().all())?;

// live query: re-derive the projection when the relevant state changes
let changes = session.watch(query::PaneSummary::new().all())?;  // -> Stream/Channel
while let Some(panes) = changes.next().await { ... }
```

This is the *differentiating capability* of the architecture — nothing else in
the ecosystem offers a typed, schema-driven, streaming view of tmux state. The
schema + decoder + transport work the consensus already mandates makes it nearly
free: the event handler invalidates the relevant projection and re-drives the
decoder.

One nuance, to keep faith with the prior ADR's no-async-on-the-command-path note
(`.test-agent/todo.md:135-143`): the **request/response path stays synchronous**;
only the **event path** is stream-shaped, and it can surface as a channel/
iterator without contaminating the `execute()` API. The two-path split keeps the
ADR intact while still admitting live queries. `[src]` + `[inf]`

---

## 6. The raw surface becomes a compile-time-checked `tmux!` macro

The `_macro.rs` layer (`split_window!{ … }`, ~one per command, identically
cfg-gated — DeepSeek §2.2) is a hand-maintained `macro_rules!` duplication axis
the wave has no real answer for. The longest-half-life resolution: a **`tmux!`
proc-macro** that parses a literal tmux command-language fragment at compile
time and emits an `Invocation`, validated against the capability table —
`sqlx::query!` for tmux:

```
let panes = session.execute(tmux!("list-panes -F '#{pane_id} #{pane_title}'"))?;
//            ^^^^ compiled against the table: flag/field existence, version, codec
```

This becomes possible precisely *because* of work the consensus already
mandates: (a) we now own a real tmux command-grammar parser (the control encoder
of §1, inverted), and (b) the capability table is the validation database. The
current `_macro.rs` layer retires as a *natural consequence*, not a separate
effort. `RawCommand` stays as the explicit "I am supplying unchecked tmux
syntax" escape hatch; `tmux!` is the *checked* version of the same thing. `[inf]`

---

## 7. The concrete shape (compact)

Module responsibilities — illustrative names; the commitments are the ownership
boundaries. Most rows are the consensus; the **bolded** rows are this doc's
additions.

```
tmux_interface::
  invocation::     structured tmux command: name + ordered arg words. Never a
                   joined string. Owns the tested control-line encoder + the
                   argv projection. Honors cmd_alias once. CommandList is a
                   separate type (subprocess-only).
  catalog::        (today commands/) raw builders — all legal flags, arbitrary
                   -F. Implements IntoInvocation. Raw output. GENERATED.
  query::          semantic operations. Owns an Invocation + a fixed output
                   schema + a fresh decoder per execution. Public integrated
                   surface. GENERATED.
     query::panes::{Summary, Full}   schemas beside their decoders
  schema::         field-list source of truth. One declaration -> format string
                   AND row decoder. Strict: Result, never panic/skip. GENERATED.
  transport::      trait over (Invocation, ReplyDecoder) -> Result<Reply>.
     subprocess    argv from invocation; captures stdout; drives decoder.
     control       encodes invocation -> one line; streams %begin/%end; ALSO
                   surfaces events (bilateral).
  **replay::       record/replay transport from committed transcripts. CI-
                   deterministic proof of the cross-transport decoder claim;
                   user-facing test primitive.**
  **table::        the capability table — one checked-in description of the tmux
                   surface (commands, flags, fields, version ranges, render
                   hooks, codecs). The source of truth catalog/query/schema/
                   macro/docs are projected from.**
  **version::      Version as a value/type parameter; table-keyed dispatch
                   replaces the cfg lattice.**
  **events::       typed tmux notifications; compose with a projection into a
                   live query (session.watch).**
  target::         inventory ALL roles (pane/window/session/client); one typed
                   target() per command, generic over the role type.
  reply::          (absorbs variables/) full-fat + focused, both backed by
                   schema machinery. Positional engine retired. Layout parsing
                   -> winnow (per the parser-libraries ADR; untouched here).
```

The core trait sketch matches the prior syntheses; repeated here only for the
additions:

```rust
// structured syntax — the serialization boundary
pub struct Invocation { name: CmdName, words: Vec<Word> }
impl Invocation {
    pub fn to_argv(&self) -> Vec<&OsStr>;        // subprocess path
    pub fn to_control_line(&self) -> String;     // the TESTED encoder
}

// a typed operation: owns invocation + schema + fresh decoder. Public surface.
pub trait Query {
    type Reply;
    type Decoder: ReplyDecoder<Reply = Self::Reply>;
    fn invocation(&self) -> Result<Invocation, BuildError>;
    fn decoder(&self) -> Self::Decoder;          // fresh per execution
}
pub trait ReplyDecoder {
    type Reply;
    fn push_line(&mut self, line: &str) -> Result<(), ParseError>;  // STRICT
    fn finish(self) -> Result<Self::Reply, ParseError>;
}

// the transport trait (this doc's addition) — two prod impls + replay
pub trait Transport {
    fn execute<R: ReplyDecoder>(&self, inv: Invocation, dec: R)
        -> Result<R::Reply, Error>;
}
impl ControlSession {  // public ergonomic surface stays integrated
    pub fn execute<Q: Query>(&self, q: Q) -> Result<Q::Reply, Error>;
    pub fn watch<Q: Query>(&self, q: Q) -> Result<impl Stream<Item = Q::Reply>, Error>;
}
```

`[inf]`

---

## 8. Migration: the seed-and-grow reconciliation

This is where "the generator is the organizing principle" is reconciled with
GPT's (correct) "don't generate into an unproven shape." The reconciliation is
simple: **the prototype and the table are the same seed.**

1. **Private `ListPanes` prototype** (GPT's gate, unchanged). Private, test-
   covered, falsifiable. Required tests: encoder unit tests (spaces, quotes, `;`,
   backslashes, newlines, empties), live isolated-socket test, codec test
   (empties + separator-bearing values), strictness (typed error, no panic/skip),
   error parity across adapters. **Invariant.** `[inf]`
2. **In parallel: write the capability-table row for `list-panes` only** — its
   flags, the `PaneSummary` projection fields, the version ranges, the codec.
   The prototype's struct/render/decoder are *hand-written against the table as
   spec*. The table is a ~40-line checked-in data file; the prototype proves it
   describes something real. (M3's `pane_fields!` macro-collapse is the
   reply-side instance of the same seed — one projection block.) `[inf]`
3. **Decision gate** (GPT's, unchanged). Advance only if the prototype proves:
   one invocation serves both transports; a query owns its schema without
   exposing raw `-F`; the integrated call site stays simple; the decoder is
   strict; no special case for sequences/targets. `[inf]`
4. **If it passes: the *second* command is generated from its table row.** The
   generator's scope is "one command at a time, each row validated by the
   prototype's test pattern." **The table grows; the generator follows.** Nothing
   is ever generated into an unproven shape, yet the architecture is generation-
   native from day one. This is the precise sense in which the generator is an
   *endpoint*, not a deferral. `[inf]`
5. **Add the `replay` transport early** — as soon as command #1 has a recorded
   transcript, the cross-transport parity claim is in CI. This de-risks every
   subsequent migration step. `[inf]`
6. **Migrate by reply shape, not command count** (GPT §5.3 — the four documented
   shapes at `[src typed.rs:9-24]` need separate decoders). `[src]`
7. **Inventory targets** (all roles incl. client), then migrate one role at a
   time. `[src]` + `[inf]`
8. **Ergonomics last**: `bon` for setter cleanup *if* it matches the proven
   surface; the `tmux!` macro once the encoder + table are stable. `[inf]`

### Reversibility ledger (honest)

| move | reversible? | probes the thesis? |
|---|---|---|
| private `ListPanes` prototype | yes (private; delete it) | **yes — the whole bet** |
| capability-table row for one command | yes (a data file) | yes (proves the table describes reality) |
| field-list macro-collapse (`pane_fields!`) | yes (expand the macro) | partially (schema-driven reply) |
| `replay` transport | yes (additive) | yes (cross-transport parity in CI) |
| migrate one reply shape | yes, one at a time | yes |
| retire `variables/` positional engine | yes, mechanically | yes (one parser fits all) |
| `target::` inventory + wiring | yes, per command | no (orthogonal cleanup) |
| generate command #2 from its table row | yes (revert to hand-written) | yes (proves generation-native) |
| `bon` / `tmux!` macro | yes | no |
| generate all 91 + retire `_macro.rs` | **no** — only after the gate | n/a |
| reconcile `variables::` public return types | no — affects callers | n/a |
| `watch()` / events surface | no — new public capability | n/a |

---

## 9. Open questions

- **The row codec is the single falsifier.** `#{q:}`+shlex fails on empty fields
  (`[src typed.rs:13-14]`); raw tabs assume tabs never appear in values; neither
  is universal. The prototype's codec test picks — and if none suffices, the
  experiment *fails loudly* (GPT §1.3), it does not weaken the parser. Everything
  else in this doc is engineering; this is the one genuinely open question.
  `[src]` + `[inf]`
- **Does the `tmux!` macro need the tmux grammar in Rust, or can `build.rs`
  shell out to a tmux parse?** Probably the former — we already own the encoder
  (§1) — but it is a real decision once the table is stable. `[inf]`
- **The bilateral transport's threading model.** A reader thread for events is
  likely; it must not contaminate the synchronous `execute()`. Does not block the
  request/response path; decide before `watch()` stabilizes. `[inf]`
- **Version contract for control mode** (resolved in direction by §3: a declared
  minimum in the table; confirm the floor during prototype). `[inf]`
- **Upstreaming posture** (unchanged from the wave): a generation-native rewrite
  almost certainly forecloses one-PR upstreaming to `AntonGepting/tmux-interface-rs`.
  Decide fork-vs-PR before mass generation (`.test-agent/todo.md:122-133`).
  `[src]`

---

## 10. What I would explicitly not do

- Nothing the prior syntheses forbade (don't flatten `Invocation`; don't trust
  `TmuxCommand::Display`; don't fuse parse state into a construction struct;
  don't expose unconstrained `-F` on a typed query; don't async the command
  path; don't merge focused/full by force). Endorsed, not repeated.
- **Don't treat the generator as deferrable cleanup.** It is the organizing
  principle; seed-and-grow it from day one (§8). Deferring it is how the crate
  got 297 files wearing `// auto-generated file` headers with no generator
  (`[src scripts/man_tmux/` emits zero Rust`) in the first place. `[src]`
- **Don't lock transport to two hardcoded adapters.** The `replay` transport is
  the precondition for trusting the central empirical claim; future transports
  are the insurance. (§4) `[inf]`
- **Don't ship the synchronous API without an events story.** Live query is the
  architecture's differentiator; deferring it leaves the most valuable
  capability on the table. (§5) `[inf]`

---

## 11. Review of the proposals

A characterization of each voice — strong points, tone/style, technical
approach — and, since the prompt asked for *future-sightedness*, a note on where
each **under-reaches** relative to a generation-native, version-as-data,
bilateral-transport architecture. The two prior syntheses already reviewed these
well; I add my own read and flag the forward gaps.

### [`proposal.glm.md`](proposal.glm.md) — the original map

**Strong:** the three-concern frame (construction × transport × reply) is the
durable vocabulary the whole wave (including this doc) is written in; the precise
disease statement ("conflation, not duplication"); the leverage ranking
(generator > bon); the reversible-first ordering; the honest note that bon
cannot touch version-branched `build()` bodies. The §1 factual map held up
under four independent re-reads.

**Under-reaches (future-sighted):** it treats code generation as Path B, a
*strategic alternative* to be attempted after the shape is proven — a framing
DeepSeek correctly calls "orthogonal, not competing" and this doc inverts
entirely (§2). It never names version-as-a-data-dimension; the cfg lattice is
diagnosed as pain with no replacement proposed. Events and transport-as-trait
are absent.

**Tone/style:** measured, source-heavy, structurally conservative. Writes like a
senior engineer who wants to *name the disease precisely before prescribing*.
Heavy provenance legends, reversibility ledgers, "taste calls." Comfortable
deferring.

**Technical approach:** diagnosis-led, then four ranked "ways forward" (Path A
thin slice → Path D stop-the-bleeding). Integrated-biased but honest about the
fork's existence.

### [`proposal2.glm.md`](proposal2.glm.md) — parser-off-command

**Strong:** the reframing that *Layer C is the disease in miniature* (fusing
`target` + `panes: Vec<Pane>` in one struct, `[src typed.rs:64-68]`) is the
keystone three reviews re-derive independently; the `FromLines`/`LinesTo`
sketch of a command that *vends a fresh parser*; Seam B (identical reply text
across transports) as the deep unifying fact; Seam C (`cmd_alias` divergence —
`[src commands/constants.rs:742-745]` vs `[src typed.rs:92]`) as a concrete
instance of the thesis; the reorder that *the thesis slice probes the
load-bearing claim first*; "control mode primary, subprocess adapter."

**Under-reaches:** its `TmuxCommand::Display`-as-control-encoder claim is
*wrong* (`[src tmux_command.rs:83-89]` never escapes — GPT caught this, the
prior synthesis corrected it). Still no version-as-data, no events, no transport
trait.

**Tone/style:** a self-review that argues with its own earlier doc — direct,
adversarial-but-fair, fond of "the proposal says X; I say Y" contrasts. Same
provenance discipline.

**Technical approach:** correction-and-refinement toward a specific trait shape
(`FromLines`). Strongest on *which seam to cut*; weakest on the serialization
boundary it assumed was already solved.

### [`proposal2.deepseek-v4-pro.md`](proposal2.deepseek-v4-pro.md) — the coupling is the trait

**Strong:** the single sharpest thesis in the wave — **the `Command` trait *is*
the conflation, not the cure** (§1). The `RawCommand` proof-point
(`[src control_mode/command.rs:50-79]`) — factoring already works in-tree for 59
mutation commands — is the kind of evidence that ends an argument. The
`IntoSpec` + `FromReply` + `TypedCommand<S,R>` shape is a clean minimal
factoring. The reframing of the generator as "**the forcing function for the
architecture decision, not a competing path**" (§4) is *exactly right* and the
germ of this doc's §2. Surface-area additions the others miss: the macro layer
as a parallel duplication axis (§2.2), the `&'a` lifetime clouding the merge
(§2.3), the error-model divergence (§2.5), `-P` as the first concrete
"same-construction-different-reply" case (§2.4).

**Under-reaches:** the call-site ergonomics
(`session.execute(cmd, PanesParser::new())`) are genuinely worse than integrated,
and the "convenience wrapper per command" answer (§3.1) concedes the point
without admitting it changes the calculus — GPT's catalog/query split is the
cleaner resolution. It under-weights the schema problem (defers `Formats` to
Phase 4, *after* the generator — arguably too late, since the generator needs
the reply shape). It does not confront the serialization-boundary gap; inherits
"render to a string" uncritically. No version/events framing.

**Tone/style:** polemical in the best sense — *"the irony: `RawCommand` already
shows what factoring looks like."* Structured around a central tension and a
single recommended fork. Less source-citation density than the glm docs; more
willing to argue from principle. Writes like an engineer burned by "convenient"
coupled traits before.

**Technical approach:** factored, call-site-composed. Three traits that meet at
the call site rather than one per command. The asymmetry argument — integrated
is recoverable *from* factored but not vice versa — is strong and correct.

### [`proposal2.gpt-5-6-terra.md`](proposal2.gpt-5-6-terra.md) — syntax, queries, and transports

**Strong:** the two most future-sighted contributions in the wave. (1) The
**serialization-boundary gap** (§1.1): `TmuxCommand::Display` is not a control
encoder; the missing `Invocation` + tested encoder is the real shared seam —
grounded in tmux's own `cmd_parse_and_add`, with the compound-command /
control-one-line structural asymmetry nailed. (2) The **catalog/query
distinction** (§1, §3.3): a typed reply is a contract over an output format, so
a query must own its `-F`; merging catalog and query manufactures an invalid
state. This *single* insight resolves reply coupling, `-P`, and
"same-construction-different-reply" without special cases. "Factored
internally, integrated externally" (§3.2) is the phrase that dissolves the fork.
The private-prototype-behind-a-decision-gate methodology (§4) is the most
rigorous experimental design in the wave. Schema-as-source-of-truth (§1.3, §3.4)
is the clearest statement of the reply-side fix. **The only doc that consults
tmux's source, not just this crate's** — and it matters.

**Under-reaches (future-sighted):** despite being the most forward-looking
voice, it still frames the generator as a *late* step ("only after several
commands share the path," §5) rather than the organizing principle. It is the
*most* over-cautious doc — defensible, but it could stall momentum on reversible
wins (it even defers the field-list macro that M3 correctly fronts). No
version-as-data, no events, no transport-trait/replay. Its caution about the
codec ("the experiment must fail loudly," §1.3) is *right* and this doc inherits
it as the single falsifier (§9).

**Tone/style:** the most formal and architectural. Reads like a principal
engineer's design review written for the record — careful about contracts,
distinguishes "product" from "mechanism," insists on decision gates. No
provenance legend; instead, precise link prose and a refusal to let an untested
assumption pass unexamined.

**Technical approach:** contract-led. Starts from "what does each layer
*promise*" and derives the architecture from incompatible promises. Most
concerned with *correctness invariants* (invalid states, encoding safety, strict
parsing); most willing to say "fail loudly rather than weaken the parser."

### [`proposal2.m3.md`](proposal2.m3.md) — a second look (the fourth axis)

**Strong:** the **fourth duplication axis** — the field list declared *three
times* across `formats_output.rs` / `pane.rs::from_str` /
`panes_ctl.rs::get_all_ext` (§3) — is the single biggest *additive* insight in
the wave; no other doc sees it, and it is where the bulk of the reply-side
maintenance cost actually lives. The `pane_fields!` macro as the smallest-scope,
most-reversible, bug-killing first move is a genuine reordering that improves
every other plan (and it fixes the live `[src formats/formats_output.rs:43]`
index-OOB at the type level). The observation that *`control_mode::typed`
already is the integrated model* (§1.3) — so the work is "extend it," not
"invent it" — reframes the effort as unification-by-reuse. The
versioned-`Display`/`render_size` pattern (§4.4) is the named seam the generator
story needs. "Merge the *transport*, not the *type*" for full-vs-focused (§4.5)
is the clearest statement of why two reply shapes coexist.

**Under-reaches:** most willing to *defer the architectural commitment* ("the
next design step is not more architecture. It is the slice," §7) — healthy
skepticism but risks doing the reversible cleanup and never the convergence.
Its "Layer B as consumer of Layer C" slice presupposes the focused reply can
produce the full-fat one without loss, which GPT's codec questions show is not
free. The `pane_fields!` macro is the right *seed* but, as GPT notes, a macro
can preserve an unsafe separator protocol — it must become a *schema table row*,
not stay a macro. No version/events/transport-trait framing.

**Tone/style:** the most conversational and candid. "Agreement ledger up front
before pushback"; explicit "what I am uncertain about" section; willing to say
"I am not in favor of step 1 as a standalone first move" and explain why. Reads
like a thoughtful peer review that wants to *add* rather than *replace*.

**Technical approach:** additive and incremental — finds the thing the proposal
*missed* (the fourth axis) and the thing it *underweighted* (the macro as a
first move), then reorders around them. Biased toward reversible, bug-fixing,
small-scope moves ahead of architectural ones. Strongest on the reply side;
weakest on the serialization boundary.

### How the wave composes into this synthesis

| contribution | source | where it lands here |
|---|---|---|
| three-concern frame, disease statement, leverage ranking, reversible-first | `proposal.glm` | §1 (affirmed) |
| parser off the command; `FromLines`; Seam B (identical reply text); control-primary | `proposal2.glm` | §1 |
| **the trait is the conflation; `RawCommand` proves factoring works; "generator = forcing function, not competing path"** | `proposal2.deepseek` | §1, **§2 (the germ)** |
| **Invocation + tested encoder; catalog/query split; factored-internally/integrated-externally; private prototype + decision gate; schema as source of truth; the codec as falsifier** | `proposal2.gpt` | §1, §7, §8, §9 |
| **fourth axis (field-list triplication); `pane_fields!` as a first move; `typed` already is the integrated model; versioned-render pattern; transport-merge not type-merge** | `proposal2.m3` | §2 (as a table row), §8 |
| **code-as-projection-of-a-capability-table; version-as-data; transport trait + replay; events/live-query; `tmux!` macro** | this doc | §2–§6 |

The synthesis is, deliberately, **the prior consensus plus the forward layer the
wave kept deferring**. GPT's serialization seam and catalog/query split remain
the two highest-half-life moves *within* the consensus; DeepSeek's "generator as
forcing function" is the insight that licenses treating generation as the
organizing principle rather than the deferred chore; M3's fourth axis is the
first row in the capability table. This doc's contribution is to refuse the
deferral, add the version/events/replay dimensions, and name the `tmux!` macro
as the retirement path for the `_macro.rs` axis — the moves whose half-life
outlasts any particular trait shape.
