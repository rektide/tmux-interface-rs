---
type: Design synthesis
title: Command architecture — the deep seams to cut (synthesis of the wave)
description: A synthesis of proposal.glm.md and the four proposal2.* reviews. Picks the load-bearing moves the voices converge on, corrects the two claims source refutes (the TmuxCommand Display encoder, the "one target()" framing), and commits to a target: an Invocation deep module with a tested control-line encoder, schema-driven replies, and a query layer that is factored internally and integrated externally. The path forward is a private, falsifiable prototype behind a decision gate, run in parallel with a field-list macro-collapse that kills the live index-OOB bug.
resource: .design/command/proposal2-syn.glm.md
tags: [architecture, commands, control-mode, variables, parameterization, invocation, schema, transport, synthesis]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: proposal-glm
    title: ".design/command/proposal.glm.md — the original proposal"
    author: ai:glm
  - id: glm-review
    title: ".design/command/proposal2.glm.md — parser-off-command review"
    author: ai:glm
  - id: deepseek-review
    title: ".design/command/proposal2.deepseek-v4-pro.md — the coupling is the trait"
    author: ai:deepseek-v4-pro
  - id: gpt-review
    title: ".design/command/proposal2.gpt-5-6-terra.md — syntax, queries, and transports"
    author: ai:gpt-5-6-terra
  - id: m3-review
    title: ".design/command/proposal2.m3.md — a second look (fourth duplication axis)"
    author: ai:m3
  - id: source-verified
    title: "Direct source reads this session (TmuxCommand::Display non-escaping; typed.rs parser-on-command fusion + empty-value caveat)"
    author: ai:glm
  - id: parser-adr
    title: ".design/parser-libraries/discussion.md — stable ADR: framing hand-rolled, winnow for grammars only"
    author: opencode (verified human:rektide)
---

# Command architecture — the deep seams to cut

A synthesis of the design wave: [`proposal.glm.md`](proposal.glm.md) plus four
reviews ([`proposal2.glm`](proposal2.glm.md),
[`…deepseek-v4-pro`](proposal2.deepseek-v4-pro.md),
[`…gpt-5-6-terra`](proposal2.gpt-5-6-terra.md),
[`…m3`](proposal2.m3.md)). Written by `ai:glm` — the same voice that wrote the
original and its self-review — which means where this doc contradicts
`proposal2.glm.md` it is me correcting myself with the help of the other voices.

**Provenance legend:**

- `[src]` — verified against source by me this session (`file:line` given).
- `[inf]` — projection/opinion, not a verified fact.

The wave agrees on far more than it disagrees on. This doc does not re-map the
three layers (read [`proposal.glm.md` §1](proposal.glm.md)); it assumes you have.

---

## 0. Bottom line up front

1. **The diagnosis is settled.** Three layers each reify "a tmux command" and
   hard-code construction + transport + reply into one type. The conflation is
   the disease; the duplicate names are the symptom. Every voice affirms this.
   `[inf]`
2. **Two claims in my own earlier review are wrong, and source proves it.**
   `TmuxCommand::Display` is **not** a safe control-mode encoder — it joins
   arg words with a bare space and never escapes (`[src tmux_command.rs:83-89]`).
   So "keep `TmuxCommand`, project via `Display`" understates a real, missing
   deep module. GPT was right; I was wrong. `[src]`
3. **Three architectural moves are load-bearing and the voices independently
   converge on them:** (a) take the parser off the command struct; (b) build a
   real serialization seam — a structured *Invocation* plus a *tested* control-
   line encoder; (c) make the reply side schema-driven so one field-list
   declaration generates both the `#{…}` format string and the row decoder.
   `[inf]`
4. **The right shape is "factored internally, integrated externally."** The
   public API stays `session.execute(query) -> Reply`. Underneath, construction,
   invocation, schema, and transport are four separable concerns. This dissolves
   the "integrated vs factored" fork every review wrestled with — it is the
   false dichotomy of my original, as DeepSeek and GPT both showed. `[inf]`
5. **The path is a private, falsifiable prototype behind a decision gate** (GPT's
   discipline), run **in parallel** with M3's field-list macro-collapse that
   kills the live `formats_output.rs:43` index-OOB bug. `bon`, the generator, and
   the `target::` inventory are all **deferred** — they are implementation
   choices, not architecture, and they only earn their cost against a proven
   shape. `[inf]`

---

## 1. Where the wave agrees (the settled ground)

Not re-litigated. Stated so the rest of the doc can build on it:

- **Three concerns, three monoliths.** `commands/` (subprocess argv, no reply),
  `variables/` (full-fat positional-split reply over subprocess), and
  `control_mode::typed` (focused streaming reply over control mode) each
  hard-code all three concerns. `[src]`
- **There is no generator.** ~297 files wear an `// auto-generated file` header
  that is aspirational. No `build.rs`, no `xtask`; `scripts/man_tmux/*.sh` emit
  zero Rust. Hand-maintained code in a generator's clothes. `[src]`
- **`target::` is orphaned** (`[src target/mod.rs:30-36]`) while `commands/`
  carries 104 hand-written `-t` setters across five names. The fix exists; it is
  unwired. `[src]`
- **The positional-split engine in `variables/` is strictly worse** than
  control mode's `#{q:}`+shlex / tab-separated parsing — it indexes
  `format.variables[i]` without a bounds check (`[src formats/formats_output.rs:40-44]`)
  and cannot tolerate a value containing the separator. Converge *toward* C, not
  *between* them. `[src]`
- **`bon` is a tactical, ~30–40% LoC cut on declarative construction**, useless
  against the version-branched `build()` bodies (the `split_window.rs:320-344`
  `-l`/`-p` semantic flip). The generator is the bigger lever; both come last.
  `[src]`
- **Reversible moves first, irreversible (full generation) only after the shape
  is proven.** Every review's reversibility ledger agrees. `[inf]`

---

## 2. The two claims I'm correcting (with source)

### 2.1 `TmuxCommand::Display` is not a control-mode encoder `[src]`

`proposal2.glm.md` §3.1/§5.2 claims `TmuxCommand::Display` "yields exactly the
line control mode wants," so the unified render can be `-> TmuxCommand` and
control mode projects via `Display`. I read it again:

```rust
// src/commands/tmux_command.rs:83-89
impl<'a> fmt::Display for TmuxCommand<'a> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let output = self.to_vec().join(self.separator.unwrap_or(" "));
        write!(f, "{}", output)
    }
}
```

This is a debug/display convenience. It joins arg words with a bare space and
**never escapes**. Control mode writes one line to tmux stdin, which tmux hands
to `cmd_parse_and_add` — spaces, quotes, `;`, and newlines all carry command-
language meaning. A pane name containing a space becomes two words; a value
containing `;` becomes a sequence separator. The subprocess path was safe only
because `std::process::Command::args` takes an argv and bypasses the shell
entirely; `Display` throws that safety away.

GPT named this precisely (`proposal2.gpt-5-6-terra.md` §1.1), and `typed.rs`
confirms the need: it carries its own local `shell_quote` helper
(`[src typed.rs:39-47]`) precisely *because* there is no reusable encoder. The
helper is per-call-site, not a boundary.

**Consequence:** the shared serialization unit is not "today's `TmuxCommand`
flattened to a string." It is a structured **Invocation** (a command name plus
ordered argument words) with a *deliberately tested* control-line encoder as its
projection. This is a deep module that does not yet exist; building it is a
first-class part of the target, not an afterthought. See §4.1.

### 2.2 There is no single `target()` signature `[src]`

`proposal.glm.md` §4.3 pitches `target::` wiring as collapsing "the 104-method
explosion to one `target()`." My own review (§2.1) and M3 (§4.2) both correct
this, and source agrees: `-t` has **four semantic kinds** that vary per command
and even per version. `split-window`'s `-t` is a *target-window* before tmux 1.5
and a *target-pane* from 1.5 (`[src split_window.rs:119-125,346-356]`);
`list-clients`' `-t` is a session; `refresh-client`'s is a client. GPT adds the
missing *client* role isn't even in the enum today.

So the collapse is ~104 → ~91 (one *typed* `target()` per command that has
`-t`), and the real win is **type safety + centralized `%`/`@`/`$`/`=` prefix
rendering** via the `Display` impls the enums already carry — not a method-count
collapse. The method is one name on the caller's side; the *type* it takes
disambiguates which `-t` flag renders. Pitch it honestly. `[inf]`

---

## 3. The four load-bearing moves (the synthesis)

These are the points where reading all five docs against source changed my mind.
Each is a deep module — a seam that pays off for the life of the crate.

### 3.1 Take the parser off the command struct

Every typed command today fuses **construction state** with **parse
accumulator** in one struct, and the `Command` trait forces it:

```rust
// src/control_mode/typed.rs:64-68
pub struct ListPanes {
    target: Option<String>,      // construction state
    panes: Vec<Pane>,            // parse accumulator
}
// trait Command { fn push_body_line(&mut self, line: &str); ... }  // mutates parse state ON the command
```

My original (§3.2) said "make Layer A's structs implement Layer C's trait."
DeepSeek's central thesis (`proposal2.deepseek-v4-pro.md` §1) is the sharpest
statement of why that is wrong: **the `Command` trait is the conflation, not the
cure.** Coupling `render` (transport-format) with `push_body_line`/`finish`
(reply-parsing) in one impl, then extending that coupling to 91 commands, is
*replicating the disease at scale*, not factoring it.

Three reviews independently reach the same fix:

- `proposal2.glm.md` §5.2 — the command renders and *vends a fresh parser*
  (`FromLines` / `LinesTo`); the parser holds the accumulator.
- `proposal2.deepseek-v4-pro.md` §3 — split into `IntoSpec` (construction →
  spec) + `FromReply` (lines → value), composed at the call site. Points to
  `RawCommand` (`[src command.rs:50-79]`) as proof the factoring already works
  in-tree.
- `proposal2.gpt-5-6-terra.md` §3.2 — a `Query` owns an `Invocation` plus a
  fresh `ReplyDecoder` per execution.

**Synthesis:** the public ergonomics stay integrated (`session.execute(q) ->
Reply`), but the *mechanism* is a decoder the command produces per execution,
not state bolted onto the construction struct. This is "factored internally,
integrated externally," and it is the move that dissolves §3.2's fork. A command
spec becomes reusable, inspectable, and serializable *before* execution; a
decoder is per-execution and single-use. `[inf]`

### 3.2 Build the Invocation + encoder deep module

This is GPT's contribution and it is the most future-sighted single move in the
wave. The shared unit is not "a tmux command line" (a string) — it is a
structured **Invocation**: a command name plus ordered argument words, with the
boundary between "an argument whose value is `;`" and "a sequence separator"
preserved by construction.

- The **subprocess adapter** consumes the words directly via
  `std::process::Command::args` — shell-free, injection-safe, as today.
- The **control adapter** has the *sole* responsibility to encode each word per
  tmux's command language and append one line terminator. This encoder does not
  exist; `Display` is not it (§2.1); the per-call-site `shell_quote` in
  `typed.rs` is a fragment of it.

This is a deep module with a concrete deletion test (GPT §3.1): **remove the
control serializer and correct quoting must not reappear, scattered, in every
typed command.** It also settles two open questions as natural consequences:

- **`cmd_alias`** is honored once, in the encoder/name resolution, via the
  existing `const`s (`[src commands/constants.rs:742-745]`) — not re-litigated
  per command. Today Layer A honors it and Layer C ignores it (`[src typed.rs:92]`
  hardcodes `"list-panes"`); that silent drift ends.
- **Compound commands** (`TmuxCommands`, `;`-joined, `[src tmux_commands.rs:23-44]`)
  live only on the subprocess side; a control-mode query is one invocation per
  `execute`. The type system can express "a `CommandList` is not a `Query`."

`RawCommand` stays as an explicit escape hatch for commands supplied as raw tmux
syntax. It must **not** become the implicit bridge from catalog builders to
control mode — that bridge is the encoder. `[inf]`

### 3.3 Two public products, one internal construction layer

This is the cleanest resolution of the reply-coupling and `-P` tensions, and it
comes from GPT §1 / §3.3, refining my original.

**Construction and reply parsing are independent only for *raw* commands.** A
*typed* reply is a contract over a particular invocation, *including its output
format*. So a typed query must **own** its invocation's `-F` schema; it cannot
share an unconstrained `-F` builder as its public interface. Today's catalog
builder intentionally allows `ListPanes::new().format("#{anything}")` — that
freedom is incompatible with "this returns a `Vec<Pane>`." Merging them under
one `ListPanes: Command<Reply = Vec<Pane>>` creates an invalid state: a caller
sets a custom format that the fixed decoder then misreads as the six-field
schema.

So there are **two public products**, sharing one internal flag-construction
layer:

| product | caller controls | result promise | `-F` |
|---|---|---|---|
| **catalog** (`commands::`) | all legal flags | a raw `Invocation`, then bytes/lines | arbitrary |
| **query** (`query::`) | only flags compatible with its reply | one typed `Reply` | fixed, owned |

`query::Panes` delegates its shared flags into the catalog invocation builder
and sets `-F` itself; it never exposes `.format()`. That small, intentional
wrapper is not the old accidental duplicate — it owns a stronger contract.

**`-P` mutations fall out for free.** A `SplitWindowReported` query owns `-P`,
its fixed `-F '#{pane_id}'`, and an ID decoder; raw `SplitWindow` stays the
fully-configurable mutation builder. No type-state gymnastics, no `Option<T>`
reply, no doubling of command types in the common case. This is the *first
concrete* "same construction, different reply" use case (DeepSeek §2.4), and the
query layer answers it without a special case. `[inf]`

### 3.4 Make the reply side schema-driven

This unifies M3's fourth axis (the field list declared three times) with GPT's
schema-as-source-of-truth (§1.3, §3.4). It is the highest leverage on the
*reply* side and it is entirely absent from my original.

The full-fat `variables::Pane` is a hand-maintained 1:1 map between field names
and **three or four code sites** (M3 §3, GPT §1.3):

1. the `pane_X(&mut Option<T>)` catalogue in `formats_output.rs` (~1374 lines);
2. the `format.pane_X(&mut pane.X)` sequence in `pane.rs::from_str`;
3. the same sequence in `panes_ctl.rs::get_all_ext`;
4. (Layer C's `LIST_PANES_FMT` const is a focused fourth copy.)

The cost of a 36th field is "add it in four places and keep the `#[cfg]` guards
matched." The live `formats_output.rs:43` index-out-of-bounds panic
(`[.test-agent/todo.md:99-103]`) is a direct symptom.

The durable answer is a **schema**: one declaration of (ordered field name, tmux
version availability, Rust decode rule, field codec) that **generates** both the
`#{…}` format string and the row decoder. A macro or declarative table is the
mechanism, but only *after* the row codec is explicit and tested (GPT's gate).
The schema is the source of truth; the `Formats` call it emits is an
implementation detail. This:

- kills the field-list triplication;
- makes malformed row shape a `Result`, never an index panic or a silently
  shortened record;
- serves **both** transports (my Seam B: the reply *text* is identical whether
  run as subprocess or inside `%begin/%end`; one parser, two delivery cadences).

It also answers my own open question — "is the full-fat model worth keeping /
derivable from the focused one?" — trivially: yes. A full-fat reply is "focused
fields + N more, *same parser*, wider struct." Two struct widths, one schema, one
decoder mechanism. `[inf]`

---

## 4. The target, concretely

### 4.1 Module responsibilities

Names are illustrative; GPT is right that preserving `commands/` while the shape
is proven beats a premature rename. The responsibilities are the commitment.

```
tmux_interface::
  invocation::   the structured tmux command: name + ordered arg words.
                 NEVER a joined string. The single source of command syntax.
                 Owns the tested control-line encoder + the argv projection.
                 Honors cmd_alias once. Compound lists are a separate type.
  catalog::      (today commands/) raw command builders — all legal flags,
                 arbitrary -F. Implements IntoInvocation. Raw output.
  query::        semantic operations. Owns an Invocation + a fixed output
                 schema + a fresh decoder per execution. Public integrated
                 surface: session.execute(query::Panes::new()) -> Vec<Pane>.
    query::panes::{Summary, Full}   schemas live beside their decoders
  schema::       field-list source of truth. One declaration generates the
                 format string AND the row decoder. Kills triplication.
  transport::
    subprocess   argv from invocation; captures stdout, splits to lines,
                 drives the SAME decoder as control. Exit code -> Error.
    control      encodes invocation -> one control line; streams %begin/%end
                 body lines to the decoder. %error -> Error.
  target::       inventory ALL roles (pane/window/session/client); one typed
                 target() per command, generic over the role type.
  reply::        (absorbs variables/) full-fat + focused, both backed by
                 schema machinery. Positional engine retired. Layout parsing
                 -> winnow (per the parser-libraries ADR; untouched here).
```

### 4.2 The core trait shape (sketch only — bounds undecided by intent)

```rust
/// Structured tmux command. The serialization boundary. Never a joined string.
pub struct Invocation { name: CmdName, words: Vec<Word> }   // alias resolved at build
impl Invocation {
    pub fn to_argv(&self) -> Vec<&OsStr>;            // subprocess path
    pub fn to_control_line(&self) -> String;          // the TESTED encoder
}

/// A semantic operation: owns its invocation, its output schema, and a fresh
/// decoder factory. The public integrated surface is built on this.
pub trait Query {
    type Reply;
    type Decoder: ReplyDecoder<Reply = Self::Reply>;
    fn invocation(&self) -> Invocation;
    fn decoder(&self) -> Self::Decoder;               // fresh per execution
}

pub trait ReplyDecoder {
    type Reply;
    fn push_line(&mut self, line: &str) -> Result<(), ParseError>;  // STRICT, no panic
    fn finish(self) -> Result<Self::Reply, ParseError>;
}

// Public ergonomics stay integrated; the factoring is private.
impl ControlSession {
    pub fn execute<Q: Query>(&self, q: Q) -> Result<Q::Reply, Error>;
}
```

Notes:

- The `Query` mechanics stay private; public types are concrete (`query::Panes`),
  so callers don't choose a decoder. **Factored internally, integrated externally.**
- `push_line` is strict and returns `Result` — a malformed row is a typed parse
  error, never a skip-and-silently-shorten (today's `typed.rs:96` `return`) and
  never an index panic (today's `formats_output.rs:43`).
- The decoder is fresh per `execute`, so a `Query` value is reusable across
  executions and serializable before any of them. This is the property my
  original fused struct lacked. `[inf]`

---

## 5. How the hard cases resolve (all natural consequences)

| hard case | resolution under this design | source of the win |
|---|---|---|
| `-P` mutations (split/new/break return an id) | a `*Reported` query owns `-P` + fixed `-F` + ID decoder; raw mutation builder unchanged | §3.3 |
| `cmd_alias` divergence (A honors, C ignores) | resolved once in the encoder/name resolution | §3.2 |
| compound commands (`;`-joined) | a `CommandList` is a subprocess-side type; a `Query` is one invocation — the type system forbids the wrong mix | §3.2 |
| shell injection | argv path never crosses a shell; control path crosses exactly one tested encoder | §3.2 |
| version-branched `build()` bodies (`-l`/`-p` flip at 3.1) | a per-command *versioned-render* method (M3 §4.4) — named, `cargo doc`-able, single-cfg-testable, generator-emittable | §6.2 |
| empty values in `#{q:}`+shlex | an open codec question — the prototype MUST demonstrate a codec for empties/hostile data before inheriting it (GPT §1.3, §4) | §7.1 |
| full-fat vs focused reply | two widths, one schema, one decoder; full = focused + extra fields | §3.4 |
| index-OOB panic in `variables/` | the schema-generated decoder is strict by construction | §3.4 |
| "same construction, different reply" | the catalog/query split answers it without doubling types in the common case | §3.3 |

---

## 6. Migration posture

**Control mode is the primary transport; subprocess is the legacy/compat
adapter.** Mutation side-effects (`%pane-changed` etc.) are already handled by
the `Handler`/`Interest` split (`[src control_mode/command.rs:81-118]`) and have
no subprocess equivalent. The 91 existing raw-argv callers keep working through
the catalog → `Invocation::to_argv()` path. Migration priority follows: make
`query::`+`schema::` control-mode-first. `[src]` + `[inf]`

### 6.1 A named pattern for version-branched rendering (M3 §4.4)

The irreducible hand-maintained core is the per-version *rendering semantics*
(my §2.3, M3 §4.3). Name the pattern: a **versioned-render method** per branch
(e.g. `render_size(&self, inv: &mut Invocation)`), itself `#[cfg]`-gated. The
*struct* holds the value; a *named function* renders it for the active version.
This is one level of indirection cleaner than the inline `cfg`-lattice in
`split_window.rs:322-344` because it is nameable, singly-testable, and
generator-emittable as a function declaration rather than an inline expression.
A generator can emit the struct + setters + macro + a per-version render table;
it cannot emit the *semantic* branch (which flag changed meaning when). That
stays hand-curated as data. `[src]` + `[inf]`

---

## 7. The path forward

### 7.1 The prototype (GPT's discipline) — load-bearing, falsifiable, private

Do **not** alter a public type for the first slice. Add a private, test-covered
`ListPanes` prototype that exercises only the new seams. It must not delete
`typed::ListPanes`, wire `target::`, add `bon`, or change a controller.

**Scope:**

1. Represent one `list-panes` invocation as structured name + arg words.
2. Implement the dedicated control-line encoder for that representation.
3. Implement one fixed `PaneSummary` schema + decoder that owns its `-F`.
4. Drive the *same* query through a subprocess adapter *and* a `ControlSession`
   adapter; assert equal replies against an isolated tmux server.

**Required tests (these are the gate, not bureaucracy):**

- **Encoder unit tests:** words containing spaces, quotes, `;`, backslashes,
  newlines, and empty strings cannot become additional tmux syntax.
- **Live isolated-socket test:** tmux receives the *intended argument*, not
  merely a plausible-looking string.
- **Codec test:** empty optional data and a pane/window name containing the old
  separator. If the selected codec cannot represent them, the experiment *fails*
  and picks another codec — it does not weaken the parser. (The `#{q:}`+shlex
  empty-value caveat is real: `[src typed.rs:13-14]`.)
- **Strictness test:** a malformed row returns a typed `ParseError` and
  preserves the reason. It cannot be skipped, cannot panic.
- **Error parity:** both adapters surface tmux command failure as `Err`, each
  retaining its diagnostics where practical (exit code/stderr vs `%error`).

**Decision gate — advance only if all hold:**

- one structured invocation safely serves both transports;
- a query owns its schema without exposing conflicting raw `-F`;
- the integrated call site is as simple as today's `session.execute(...)`;
- the decoder is strict without destabilizing control-session framing;
- no special case is needed for command sequences or target coercion.

If it fails, retain `typed::ListPanes` and fix the failed seam in isolation. Do
**not** compensate by making `TmuxCommand::Display` magical or by scattering
control quoting into builders (GPT §4). `[inf]`

### 7.2 The parallel move — field-list macro-collapse (M3 §3)

Run **concurrently**, because it is independent, fully reversible, smaller in
scope than any construction-layer work, and kills a live bug. A `pane_fields!`
declaration that emits all four code sites (catalogue method, struct field,
`from_str` line, `get_all_ext` line — with matched `#[cfg]` guards) collapses
the reply-side triplication and makes "fields in decoder ⊆ fields in format"
statically enforceable. This is the leading edge of §3.4's schema work and it
fixes `formats_output.rs:43` at the type level. `[src]` + `[inf]`

### 7.3 Ordered plan

1. **Private `ListPanes` prototype** (§7.1) — the whole bet, falsifiable.
   **In parallel:** field-list macro-collapse on `Pane` (§7.2).
2. **Decision gate.** If the prototype passes, the architecture is proven; if
   not, fix the seam, don't scale.
3. **Migrate by reply shape, not command count** (GPT §5.3). The four documented
   shapes (`#{q:}`+shlex, tab-separated, single-buffer, default-output —
   `[src typed.rs:9-24]`) need separate decoders; move one representative of each
   before claiming generality.
4. **Repair the full-projection contract** — back `variables::Pane` with a
   `Full` schema + checked row codec; retire the positional engine; keep the
   public return type as a compatibility facade.
5. **Inventory targets** — all roles incl. client; decide owned vs borrowed;
   migrate one category through the invocation builder with compile-time checks.
6. **Only now: decide `bon` vs hand-cleanup vs generator.** They emit into a
   *proven* model. `bon` is tactical setter cleanup; the generator is the
   strategic refresh-against-new-tmux-versions mechanism. Both target the §4
   shape (generatable: flat owned fields, one typed `target()`, versioned-render
   methods, `IntoInvocation`). `[inf]`

### 7.4 Reversibility ledger (honest)

| move | reversible? | probes the thesis? |
|---|---|---|
| private `ListPanes` prototype | yes (it's private; delete it) | **yes — this is the whole bet** |
| field-list macro-collapse (`pane_fields!`) | yes (expand the macro) | partially (proves schema-driven reply) |
| migrate one reply shape | yes, one shape at a time | yes |
| retire `variables/` positional engine | yes, mechanically | yes (one parser fits all) |
| `target::` inventory + wiring | yes, per command | no (orthogonal cleanup) |
| `bon` on construction | yes | no |
| generate all 91 into the new shape | **no** — only after the gate | n/a |
| reconcile `variables::` public return types | no — affects callers | n/a |

---

## 8. What I would explicitly not do

- **Don't flatten `Invocation` to a `String`.** Loses shell-free argv and the
  argument-vs-separator distinction (§2.1, §3.2). `[src]`
- **Don't trust `TmuxCommand::Display` as a control encoder.** It isn't one
  (§2.1). `[src]`
- **Don't fuse parse state into a construction struct** to satisfy today's
  `Command` trait — that re-introduces the disease (§3.1). Change the trait.
  `[src]`
- **Don't expose an unconstrained `-F` on a typed query.** It manufactures an
  invalid state (§3.3). `[inf]`
- **Don't start with `bon`, the generator, or a mass `target::` migration.**
  They are implementation choices, not architecture; they earn their cost only
  against a proven shape (GPT §2.3). `[inf]`
- **Don't put a parser-combinator on the row decoders.** The
  [`parser-libraries`](../parser-libraries/discussion.md) ADR (stable, verified)
  settled this: framing/row dispatch stays hand-rolled + `shlex`; `winnow` is for
  grammars (layout trees, format strings). This design inherits that line.
  `[src]`
- **Don't async the transport.** No signal anywhere (`.test-agent/todo.md:135-143`).
  `[src]`
- **Don't merge focused and full projections by force** into one fictitious
  record (GPT §2.2). They are different products; one schema/decoder mechanism
  serves both. `[inf]`

---

## 9. Open questions the prototype must settle

- **Does one `ReplyDecoder` genuinely fit both the streamed and the
  capture-then-split cadence?** I believe yes (Seam B: identical reply text), but
  the prototype exists to falsify this. `[inf]`
- **Which row codec?** `#{q:}`+shlex fails on empties (`[src typed.rs:13-14]`);
  tab-separated works where tabs never appear in values; neither is universal.
  The codec test picks. `[src]` + `[inf]`
- **Version contract for control mode.** Typed commands carry ungated newer flags
  (e.g. `capture-pane -a`, `[src typed.rs:463-492]`); the catalog is broad and
  feature-selected (`[src Cargo.toml:22-108]`). Which promise wins when command
  metadata is shared? State it before sharing. `[src]`
- **Generator source of truth.** Argspec gives the flag inventory; the per-version
  *semantic* branches stay hand-authored as data (§6.1). Confirm the boundary
  during generator design. `[src]` + `[inf]`
- **Upstreaming posture.** A merge this large likely forecloses one-PR upstreaming
  to `AntonGepting/tmux-interface-rs`. Decide fork-vs-PR before generation
  (`.test-agent/todo.md:122-133`). `[src]`

---

## 10. Review of the proposals

A characterization of each voice, what I took from it, and its tone — written by
the `glm` that authored two of the docs under review, so where I credit a
correction to my own earlier work, it is because another voice earned it.

### [`proposal.glm.md`](proposal.glm.md) — the original map (mine)

**Strong:** the three-concern decomposition (construction × transport × reply)
is the durable frame the whole wave builds on; the precise disease statement
("conflation, not duplication"); the leverage ranking (generator > bon; both
behind a proven shape); the "thin slice first, reversible moves first" ordering;
and the honest note that bon cannot touch the version-branched `build()` bodies.
The §1 factual map held up line-for-line under four independent re-reads.

**Weak:** the "integrated `Command` trait for all 91 structs" prescription
re-infects the cleaned-up struct with the disease (DeepSeek §1, my own §3.1
above); the "one `target()`" framing (§4.3) is misframed on the merits (§2.2);
and the `TmuxCommand::Display` projection claim is wrong (§2.1). It also misses
the fourth duplication axis (field-list triplication) entirely.

**Tone/style:** measured, source-heavy, structurally conservative. Writes like a
senior engineer who wants to *name the disease precisely before prescribing*.
Heavy use of provenance legends, reversibility ledgers, and "taste calls."
Comfortable deferring ("recommend deferring it").

**Technical approach:** diagnosis-led, then four ranked "ways forward" (Path A
thin slice → Path D stop-the-bleeding) with an explicit recommendation.
Integrated-biased but honest about the fork's existence.

### [`proposal2.glm.md`](proposal2.glm.md) — parser-off-command (mine)

**Strong:** the reframing that *Layer C is the disease in miniature* (fusing
`target` + `panes: Vec<Pane>` in one struct) is the keystone that three reviews
re-derive independently; the `FromLines`/`LinesTo` sketch of a command that
*vends a fresh parser*; Seam B (identical reply text across transports) as the
deep unifying fact; Seam C (cmd_alias divergence) as a concrete instance of the
thesis; and the reordering that *the thesis slice probes the load-bearing claim
first*. The "control mode primary, subprocess adapter" posture is right.

**Weak:** the `TmuxCommand::Display` claim is wrong (§2.1) — and it is
load-bearing, because the whole "render `-> TmuxCommand`, project via Display"
story rests on it. The "one `target()`" correction it offers (§2.1) is right on
the method-count but still undersells the missing-client-role problem GPT raises.
It does not see the catalog/query distinction (§3.3), so its `-P` answer, while
correct in direction, is less clean than GPT's.

**Tone/style:** a self-review that argues with its own earlier doc — direct,
adversarial-but-fair, fond of "the proposal says X; I say Y" contrasts. Same
provenance discipline as the original.

**Technical approach:** correction-and-refinement of the original toward a
specific trait shape (`FromLines`). Still integrated-biased externally; the
factoring is the parser lift. Strongest on *which seam to cut*; weakest on the
serialization boundary it assumed was already solved.

### [`proposal2.deepseek-v4-pro.md`](proposal2.deepseek-v4-pro.md) — the coupling is the trait

**Strong:** the single sharpest thesis in the wave — **the `Command` trait *is*
the conflation**, not the cure (§1). The `RawCommand` proof-point (§1.1,
`[src command.rs:50-79]`) that factoring already works in-tree is the kind of
evidence that ends an argument. The `IntoSpec` + `FromReply` + `TypedCommand<S,R>`
shape is a clean, minimal factoring. The reframing of the generator as "the
*forcing function* for the architecture decision, not a competing path" (§4) is
exactly right and something every other doc muddles. Good surface-area additions
the others miss: the macro layer as a parallel duplication axis (§2.2), the
`&'a` lifetime clouding the merge (§2.3), the error-model divergence (§2.5).

**Weak:** the call-site ergonomics (`session.execute(cmd, PanesParser::new())`)
are genuinely worse than integrated, and the "convenience wrapper per command"
answer (§3.1) concedes the point without admitting it changes the calculus. It
under-weights the schema problem (§2.1 waves at `Formats` but defers it to
Phase 4, after the generator — arguably too late, since the generator needs to
know the reply shape). It does not confront the serialization-boundary gap at
all — it inherits the "render to a string" assumption uncritically.

**Tone/style:** polemical in the best sense — "the irony: `RawCommand` already
shows what factoring looks like." Structured around a *central tension* and a
single recommended fork. Less source-citation density than the glm docs; more
willing to argue from principle. Writes like an engineer who has been burned by
"convenient" coupled traits before.

**Technical approach:** factored, call-site-composed. Three traits that meet at
the call site rather than one trait per command. Explicitly argues the
integrated model is recoverable *from* the factored one but not vice versa — a
strong, correct asymmetry argument.

### [`proposal2.gpt-5-6-terra.md`](proposal2.gpt-5-6-terra.md) — syntax, queries, and transports

**Strong:** the two most future-sighted contributions in the entire wave. (1)
The **serialization-boundary gap** (§1.1): `TmuxCommand::Display` is not a
control encoder, and the missing `Invocation` + tested encoder is the real
shared seam — grounded in tmux's own `cmd_parse_and_add` semantics, with the
compound-command/control-one-line structural asymmetry nailed. (2) The
**catalog/query distinction** (§1, §3.3): a typed reply is a contract over an
output format, so a query must own its `-F`; merging catalog and query under one
type manufactures an invalid state. This *single* insight resolves reply
coupling, `-P` mutations, and "same construction different reply" without
special cases. The "factored internally, integrated externally" formulation
(§3.2) is the phrase that dissolves the fork every other doc wrestles with. The
private-prototype-behind-a-decision-gate methodology (§4) is the most rigorous
experimental design in the wave. The schema-as-source-of-truth framing (§1.3,
§3.4) is the clearest statement of the reply-side fix.

**Weak:** it is the densest, least-skimmable doc, and its caution occasionally
overcorrects — "do not start `bon`, a generator, or `target::` migration until
several commands share the path" (§5) is defensible but could stall momentum on
reversible wins like the field-list macro. It is also the least willing to
*commit* to a trait shape (deliberately — "names and bounds are not committed"),
which is intellectually honest but leaves the reader to synthesize the code.

**Tone/style:** the most formal and architectural of the five. Reads like a
principal engineer's design review written for the record — careful about
contracts, distinguishes "product" from "mechanism," insists on decision gates.
No provenance legend; instead, precise link prose and a refusal to let an
untested assumption (the `Display` encoder, the `#{q:}` codec for empties)
pass unexamined. The only doc that consults *tmux's* source, not just this
crate's.

**Technical approach:** contract-led. Starts from "what does each layer
*promise*" and derives the architecture from incompatible promises. Most
concerned with *correctness invariants* (invalid states, encoding safety, strict
parsing); most willing to say "the experiment must fail loudly rather than
weaken the parser."

### [`proposal2.m3.md`](proposal2.m3.md) — a second look (the fourth axis)

**Strong:** the **fourth duplication axis** — the field list declared three
times across `formats_output.rs` / `pane.rs::from_str` / `panes_ctl.rs::get_all_ext`
(§3) — is the single biggest *additive* insight in the wave; no other doc sees
it, and it is where the bulk of the reply-side maintenance cost actually lives.
The `pane_fields!` macro proposal is the smallest-scope, most-reversible,
bug-killing move on the table, and putting it *first* is a genuine reordering
that improves every other plan. The observation that *`control_mode::typed`
already is the integrated model* (§1.3) — so the work is "extend it," not
"invent it" — reframes the whole effort as unification-by-reuse. The
versioned-`Display`/`render_size` pattern (§4.4) is the named seam the
generator story needs. The "merge the *transport*, not the *type*" framing for
full-vs-focused (§4.5) is the clearest statement of why two reply shapes can
coexist.

**Weak:** it is the most willing to argue for *deferring* the architectural
commitment ("the next design step is not more architecture. It is the slice,"
§7) — which is healthy skepticism but risks doing the reversible cleanup and
never the convergence. Its "Layer B as consumer of Layer C" slice (§5 step 2)
is clever but presupposes the focused reply can produce the full-fat one without
loss, which GPT's schema/codec questions show is not free. It is also the most
speculative on `bon`+`Command` coexistence (§6), listing it as a genuine
uncertainty rather than something the prototype resolves.

**Tone/style:** the most conversational and candid. "Agreement ledger up front
before pushback"; explicit "what I am uncertain about" section; willing to say
"I am not in favor of step 1 as a standalone first move" and explain why. Reads
like a thoughtful peer review that wants to *add* rather than *replace*.
Provenance legend carried over; source citations are specific and dense.

**Technical approach:** additive and incremental — finds the thing the proposal
*missed* (the fourth axis) and the thing it *underweighted* (the macro as a
first move), then reorders around them. Biased toward reversible, bug-fixing,
small-scope moves ahead of architectural ones. Strongest on the reply side;
weakest on the serialization boundary (doesn't engage the `Display` problem).

---

### How they compose into this synthesis

| contribution | source | where it lands here |
|---|---|---|
| three-concern frame, disease statement, leverage ranking | `proposal.glm` | §1 (settled ground) |
| parser off the command; `FromLines` sketch; Seam B; control-mode-primary | `proposal2.glm` | §3.1, §3.4, §6 |
| **the trait is the conflation; `RawCommand` proves factoring works; generator = forcing function** | `proposal2.deepseek` | §3.1, §7.3 |
| **Invocation + tested encoder; catalog/query distinction; factored-internally/integrated-externally; private prototype + decision gate; schema as source of truth** | `proposal2.gpt` | §2.1, §3.2, §3.3, §3.4, §7.1 |
| **fourth axis (field-list triplication); `pane_fields!` first; `typed` already is the integrated model; versioned-render pattern; transport-merge not type-merge** | `proposal2.m3` | §3.4, §6.1, §7.2, §8 |

The synthesis is, deliberately, **more GPT than glm**: the serialization seam and
the catalog/query split are the two moves with the longest half-life, and they
are GPT's. M3's fourth axis is the highest-leverage reply-side move and the
fastest bug fix. DeepSeek's "the trait is the conflation" is the argument that
makes §3.1 non-negotiable. My own docs supplied the map and the seam list;
the other three voices supplied the discipline to cut the right ones.
