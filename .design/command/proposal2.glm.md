---
type: Design proposal (review + counter-proposal)
title: Command architecture — a grounded review and the seam I'd actually cut
description: A peer review of proposal.glm.md that affirms its diagnosis, corrects three imprecisions, surfaces four seams it misses, and proposes a concrete target (split the parser from the command; keep TmuxCommand as the structured render; converge on control-mode parsing; retire Layer B's positional engine).
resource: .design/command/proposal2.glm.md
tags: [architecture, commands, control-mode, variables, parameterization, bon, codegen]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: self-verified
    title: Direct source reads by ai:glm (every [src] claim in this doc was checked against the file)
    author: ai:glm
  - id: proposal-glm
    title: ".design/command/proposal.glm.md (the proposal under review)"
    author: ai:glm
  - id: parser-adr
    title: ".design/parser-libraries/discussion.md (prior stable ADR — framing vs grammar)"
    author: opencode (verified human:rektide)
  - id: roadmap
    title: "ROADMAP.md (upstream author's own architecture notes)"
    author: AntonGepting
---

# Command architecture — review, and the seam I'd actually cut

A peer response to [`proposal.glm.md`](proposal.glm.md), written by `ai:glm` as
another voice in the design wave. Where we agree I say so briefly and add the
evidence I re-verified myself; where the proposal over-reaches I push back with
specifics; and I surface four seams it does not see. Then I propose a concrete
target that differs from §3 of the original in one important way: **the parser
must be split off the command struct, and `TmuxCommand` is the render type, not
a flat `String`.**

**Provenance legend** (same as the sibling):

- `[src]` — claim verified against source by me this session (`file:line` given).
- `[live]` — claim verified against live tmux (none in this doc).
- `[inf]` — my projection/opinion, not a verified fact.

Everything I cite as `[src]` I opened and read. The original proposal's §1–§2
map checked out line-for-line; I will not re-map it. This doc assumes you've
read `proposal.glm.md`.

---

## 0. Bottom line up front

1. The diagnosis (`proposal.glm.md` §2) is **correct and important** — keep it.
   I affirm it with one sharpening: Layer C is not the clean pole the proposal
   treats it as; it has the *same disease in miniature*. `[inf]`
2. Three of the proposal's taste calls are **imprecise in ways that matter**:
   the "one `target()` setter" framing, the integrated-vs-factored fork, and
   the generator's true reach. `[inf]`
3. The proposal **misses four seams** that reshape the target: (a) the two
   transports want *different* renderings; (b) the reply *text* is identical
   across transports, so one parser can serve both; (c) `cmd_alias` is already
   a concern hard-coded in two places; (d) Layer B's engine is strictly worse
   and should be retired, not unified. `[src]` + `[inf]`
4. The load-bearing design move the proposal underspecifies: **separate the
   parser struct from the command struct.** Today they are fused even in Layer
   C. That fusion — not the duplicate names — is the thing to cut. `[inf]`

---

## 1. Where I agree (briefly, with my own grounding)

- **The three layers each reify "a tmux command" and hard-code all three
  concerns.** Verified: Layer A's `SplitWindow` is struct+setters+`build()` all
  in one file, subprocess-only, no reply (`commands/windows_and_panes/split_window.rs:255`).
  Layer B's `PanesCtl` composes Layer A's `ListPanes`, runs it over an
  injectable subprocess `invoker`, and `Panes::from_str`s the blob
  (`variables/pane/panes_ctl.rs:13,19,127-135`). Layer C's `ListPanes` renders
  a control-mode line and parses the `%begin/%end` body itself
  (`control_mode/typed.rs:84-113`). `[src]`
- **There is no generator.** No `build.rs`, no `xtask`; `scripts/man_tmux/*.sh`
  only harvest/grep man pages and emit zero Rust. `[src]`
- **`target::` is orphaned.** `TargetPane`/`Window`/`Session` enums with
  token/index/id/name variants exist (`target/mod.rs:30-36`,
  `target/target_pane.rs:5-11`) and `commands/` uses them never. `[src]`
- **The `-t` explosion is real.** I counted 104 setter methods: 32
  `target_window`, 30 `target_pane`, 25 `target_session`, 16 `target_client`,
  1 bare `target`. `[src]`
- **Layer C's `Command` trait is well-designed for streaming.** `render` →
  `push_body_line` → `finish`, "no intermediate body buffer — the only
  allocation is the reply itself" (`control_mode/command.rs:15-33`). `[src]`
- **The generator is the biggest leverage point.** `[inf]` (agreed, with
  caveats below.)

So: the map is right, the disease is right, the leverage ranking is right. The
rest of this doc is about *which seam to cut and what shape to cut toward*.

---

## 2. Three imprecisions worth correcting

### 2.1 "One `target()` setter" is misframed `[src]` + `[inf]`

The proposal (§4.3) presents wiring `target::` as collapsing "the 104-method
explosion to one type-safe `target()`." Two corrections from the source:

- **`-t` has four different *semantic kinds*, and they vary per command — and
  even per version within a command.** `split-window`'s `-t` is a
  *target-window* before tmux 1.5 and a *target-pane* from 1.5
  (`split_window.rs:119-125,346-356`). `list-clients`' `-t` is a session;
  `refresh-client`'s is a client. So there cannot be *one* `target()` signature
  shared across all commands — each command's `target()` must take the right
  `Target<Kind>`. `[src]`
- **The real win is typing + centralized prefix rendering, not method count.**
  It is ~104 → ~91 (one typed `target()` per command that has `-t`), not
  104 → 1. The bigger, quieter win: `TargetPane`/`Window`/`Session` already
  carry the `%`/`@`/`$`/`=` prefix rules in their `Display` impls, so the
  fiddly "is this `%5` or `@0` or a name?" stops being raw `Cow<str>` at every
  call site and becomes the type's job. `[src]`

So: wire `target::` in — yes, high-signal — but pitch it as *type safety and
prefix-centralization*, not as a method-count collapse. It is reversible and
orthogonal to the layer merge, which makes it good first *cleanup* but, as I'll
argue, **not** the right first *probe*.

### 2.2 The integrated-vs-factored fork is a false dichotomy `[inf]`

§3.2/§4.4 frames the choice as: either *integrated* (reply coupled to command
type via `Command::Reply`) or *factored* (pick spec × transport × parser
freely). I think this dissolves once you separate two things the proposal
keeps fused:

- the **type coupling** (`ListPanes`'s reply *is* `Vec<Pane>`) — ergonomically
  load-bearing; you want `session.execute(ListPanes::new()) -> Vec<Pane>`;
- the **mechanism** (how rows become a `Vec<Pane>`) — which should be one
  shared parser, reusable across transports.

You can keep the type coupling and share the mechanism if the parser is a
separate struct the command *delegates to*, rather than state living on the
command struct itself. That is the move §5 makes concrete. It gives integrated
ergonomics *and* the factored property the proposal calls "medium-high risk to
get." The fork is an artifact of fusing parser-state into the command; un-fuse
and it disappears.

### 2.3 The generator's true reach (and honest limits) `[src]` + `[inf]`

The proposal is right that bon "cannot touch the part of Layer A that actually
hurts: the version-branched `build()` bodies," and cites
`split_window.rs:322-338`. I re-read that exact block
(`split_window.rs:320-344`): the `-l`/`-p` rendering *flips semantics* at
tmux 3.1 (`Percentage` → `-l N%` before, `-p N` after). The proposal then says
"write the generator the headers claim exists." Sharpen this:

- **A generator can emit the struct + setters + macro (3 of the 4× per-flag
  duplication) from a per-command spec** (flag char, takes-arg?, introduced-in,
  removed-in, target-kind). That is ~3/4 of the hand-maintained mass and it is
  mechanical.
- **It cannot emit the version-branched *rendering semantics*.** tmux's
  argspec (e.g. `"AgF:Hpqst:vw"`) says which flags take args, but *not* that
  `-p`'s meaning changed at 3.1, nor that `-t`'s kind changed at 1.5. That
  knowledge is hand-curated, full stop — encoded as a small `render()` per
  command, or as a per-version rule table the generator stamps in.
- So the generator's honest deliverable is **generated boilerplate + a hand
  shape per command for the version branches.** Still the highest-leverage
  thing in the crate — but it is not "parse man page → done," and it must
  target the *new* shape (§5), or you generate into the disease.

One more: a generator is only worth it if the target shape is *designed to be
generated into* — flat owned fields, no `Cow<'a,str>` lifetimes, one typed
`target()`. §6 returns to this.

---

## 3. Four seams the proposal misses

These are the parts I think change the answer.

### 3.1 Seam A — the two transports want *different* renderings `[src]`

The proposal's §3.1 sketches `cmd::` then `exec::subprocess` / `exec::control`,
implying one render feeds both. But the two transports consume commands
differently:

- **Subprocess** wants a *structured argv*. `TmuxCommand` is a struct with
  `name` / `flags` / `args` / `subcommands`, an `use_alias` toggle, and a
  `separator` (`commands/tmux_command.rs:17-53`). It renders three ways:
  `to_vec() -> Vec<Cow>` (`:281`), `to_command() -> std::process::Command`
  (`:323`), `into_tmux() -> Tmux` (`:505`), plus `Display` for a flat string
  (`:83`). The structure earns its keep: `std::process::Command` takes an argv
  and **never goes through a shell**, so quoting is correct and
  injection-safe by construction. It also models *compound* commands
  (`TmuxCommands`, `;`-joined, `commands/tmux_commands.rs:23-44`).
- **Control mode** writes one line to the control client's stdin. A flat
  `String` is the natural unit; tmux re-parses it. Layer C's `render() ->
  String` (`control_mode/command.rs:26`).

**Implication (and it inverts the proposal):** the unified `cmd::` layer should
expose *both* forms from one source, and **`TmuxCommand` is the right primary
render type, not a flat `String`.** `TmuxCommand` already has a `Display` that
yields exactly the line control mode wants; the subprocess path needs the
structure anyway. So rather than "make Layer A's structs implement Layer C's
`render() -> String`," I'd make **Layer C's render build a `TmuxCommand`** (or
share the structured builder), and keep `Display` as the control-mode
projection. Collapsing `TmuxCommand` to "just a String" — which a naïve reading
of §3.1 suggests — would throw away shell-free argv safety and compound
commands. `[inf]`

### 3.2 Seam B — the reply *text* is identical across transports `[src]`

This is the deep unifying fact and I want to state it flatly: **for any `-F`
command, tmux emits the same rows whether you run it as a subprocess or inside
a `%begin/%end` block.** All three layers ultimately run `list-panes -F
"<fmt>"`. Verified:

- Layer B: `PanesCtl` builds a `Formats` string and calls
  `ListPanes::new().format(lsp_format)` (`panes_ctl.rs:124-132`).
- Layer C: `ListPanes::render` emits `list-panes -s -F "#{q:…}"` and parses
  each body line (`typed.rs:86-109`).
- Same command, same `-F`, same row text. The *only* differences are (a) the
  separator/escaping scheme, (b) which fields, (c) full-fat vs focused struct,
  (d) the framing (read-after-exit vs streamed `%begin/%end`).

**Implication:** one row parser can serve both transports; they differ only in
how lines are delivered to it. Control mode pushes lines as they stream;
subprocess splits captured stdout into lines and pushes them. Same parser, same
`Reply`. This is what makes the whole merge tractable — it is *not* a greenfield
problem, because the wire format already agrees. `[inf]`

### 3.3 Seam C — `cmd_alias` is a concern already hard-coded in two places `[src]`

A concrete instance of the proposal's own thesis ("each layer hard-codes all
three concerns") that it does not name:

- Layer A honors `cmd_alias`. `SPLIT_WINDOW` is `const`-defined as
  `"split-window"` normally and `"splitw"` under `cmd_alias`
  (`commands/constants.rs:742-745`); the `use_alias` flag on `TmuxCommand`
  picks name-vs-alias (`tmux_command.rs:52,291`).
- Layer C **ignores** `cmd_alias`. It hardcodes `"list-panes"`, `"split-window"`,
  etc. as literals (`control_mode/typed.rs:92` and every other `render()`).

So today the *same command* renders as `ls` (subprocess + `cmd_alias`) or
`list-sessions` (control mode) depending on transport. tmux accepts aliases in
control mode too, so this is an *accidental* divergence, not a forced one. Any
unified `render()` must decide — and the honest answer is **honor `cmd_alias`
in both** by rendering through the same `const`s. Logging this now because it's
exactly the kind of silent two-place drift the layer merge exists to kill, and
a slice that doesn’t handle it will bake the divergence in deeper. `[inf]`

### 3.4 Seam D — Layer B's engine is *worse*, so unify *toward* C, not *between* them `[src]`

The proposal treats `variables::` (Layer B) and `control_mode::typed` (Layer C)
as two peer reply models to be reconciled. They are not peers:

- **Layer B parses positionally with a fixed separator and indexes by
  position** — `s.split(separator)` then `format.variables[i]`
  (`formats/formats_output.rs:40-44`). That index is **unchecked**; if the
  split count ≠ the variable count it panics out of bounds. This is not
  theoretical — it is the live `buffers_ctl::get_buffers` test failure
  (`.test-agent/todo.md:99-103`). It also **cannot tolerate a value containing
  the separator.** `[src]`
- **Layer C parses `#{q:…}` + `shlex` (or tab-separated where empties are
  legal)** (`typed.rs:9-24`), which handles values containing the separator and
  degrades by skipping a malformed line, not panicking. `[src]`

So the reconciliation has a direction: **converge on C's parsing, retire B's
positional engine.** That also answers the proposal's open question "is the
full-fat model worth keeping / could it be derived from the focused one?":
**yes, trivially** — because both are `#{…}` format strings split the same way.
A full-fat `Pane` is "focused `Pane` + N more fields, *same parser*." There is
no need for two `Pane` types forever; there is one parser and two struct
widths (or one wide struct you project from). `[inf]`

(Layer B also carries a separate, real liability the prior
[`parser-libraries`](../parser-libraries/discussion.md) ADR already flagged:
`variables/layout/layout_cell.rs` is a hand-rolled FSM that **panics on
malformed nested cells** (`unwrap()` at `:142,:160`). That is a grammar, not a
row dispatch — the ADR sanctions `winnow` exactly there. The layer merge
shouldn't touch it; it should just inherit the ADR's recommendation.)

---

## 4. The reframing: Layer C is a less-severe case of the same disease `[src]` + `[inf]`

The proposal presents Layer C as the clean pole to pull Layer A toward. Read
the struct: it isn't.

```rust
// control_mode/typed.rs:64-68
pub struct ListPanes {
    target: Option<String>,      // construction state
    panes: Vec<Pane>,            // parse accumulator
}
```

`ListPanes` **fuses construction state (`target`) with parse state (`panes`)** in
one struct, and `push_body_line` mutates the parse state in place
(`typed.rs:94-109`). Every typed command does this: the command *is* its own
parser. That is the *same conflation* the proposal diagnoses in Layers A and B
— construction + reply coupled in one type — just with the transport swapped to
control mode and the parse moved in-struct. Layer C is not the cure; it is the
disease at a smaller dose.

This matters because it changes the target. The proposal's §3.2 says "those
structs implement the `Command` trait (render + reply), reusing one set of
reply types." But if "implementing `Command`" means *fusing parse state back
into the construction struct* (which is what the current trait shape forces —
`push_body_line(&mut self)` needs somewhere to accumulate), **you'd be
re-infecting the cleaned-up `cmd::` struct with the very conflation you
removed.** The trait shape itself has to change.

---

## 5. The target, concretely

### 5.1 Module layout (differs from proposal §3.1 in two spots)

```
tmux_interface::
  cmd::     construction ONLY. Plain struct, owned String fields, one typed
            target(), render() -> TmuxCommand (structured). No parse state.
            Version-gated. The generator's target shape.
  reply::   reply types + PARSERS, each a streaming FromLines. Transport-
            agnostic. shlex/tab/default-output shapes live here. Full-fat
            and focused share parsers (differ in struct width).
  exec::
    exec::subprocess   renders cmd -> TmuxCommand -> std::process::Command;
                       captures stdout, splits into lines, feeds reply parser.
    exec::control      renders cmd -> TmuxCommand.to_string() -> stdin line;
                       pushes %begin/%end body lines to the SAME parser.
  target::  wire it in (typed target() per command — see §2.1).
  variables::  -> "the full-fat reply types" (no longer a command layer);
               positional engine retired; layout parsing -> winnow (per ADR).
```

Two deliberate differences from the proposal:

1. **`render() -> TmuxCommand`, not `-> String`.** `TmuxCommand::Display`
   projects to the control-mode line; the subprocess path consumes the
   structure (Seam A). Compound commands and shell-free quoting survive.
2. **The parser is not on the command.** It lives in `reply::`, driven by both
   transports through one trait (Seam B; cures the §4 conflation).

### 5.2 The load-bearing design: split the parser off the command

Today (Layer C, the disease in miniature):

```rust
trait Command: Sized {
    type Reply;
    fn render(&self) -> String;
    fn push_body_line(&mut self, line: &str);   // mutates parse state ON the command
    fn finish(self) -> Result<Self::Reply, Error>;
}
```

Proposed: a command renders and *vends a fresh parser*; the parser holds the
accumulator. Both transports drive the parser.

```rust
// reply:: — the mechanism, shared, streaming
pub trait FromLines: Sized {
    type Parser: LinesTo<Self>;
    fn parser() -> Self::Parser;
}
pub trait LinesTo<R> {
    fn push_line(&mut self, line: &str);
    fn finish(self) -> Result<R, Error>;
}

// cmd:: — construction ONLY. No Vec<Pane> here.
pub struct ListPanes { target: Option<TargetPane>, /* …flags… */ }
impl ListPanes {
    pub fn render(&self) -> TmuxCommand<'_> { /* … */ }
}

// the coupling is type-only (ergonomics), the mechanism is shared.
// A thin blanket impl gives the integrated ergonomics the proposal wants:
impl cmd::ListPanes {
    pub fn into_parser(&self) -> <Vec<Pane> as FromLines>::Parser {
        <Vec<Pane> as FromLines>::parser()   // fresh accumulator, lives in reply::
    }
}
```

Then each transport:

```rust
// exec::control  — streaming, no body buffer (preserves Layer C's property)
let mut p = cmd.into_parser();
for line in begin..end_block_body { p.push_line(line); }
let reply: Vec<Pane> = p.finish()?;

// exec::subprocess — same parser, fed from captured stdout
let text = Tmux::with_command(cmd.render()).output()?.to_string();
let mut p = <Vec<Pane> as FromLines>::parser();
for line in text.lines() { p.push_line(line); }
let reply: Vec<Pane> = p.finish()?;
```

What this buys, point by point against the proposal's stated worries:

- **Integrated ergonomics survive.** `session.execute(cmd::ListPanes::new()) ->
  Vec<Pane>` still works; `execute` is just `render` + `into_parser` + drive.
  The `Reply` association can live on a thin `Command` super-trait if you want
  `session.execute::<ListPanes>()` type inference — cosmetic.
- **The factored property comes for free** (the proposal called this
  "medium-high risk"). Because the parser is decoupled, you *can* run the same
  construction over either transport with the same reply, with no new
  interaction surface. The fork (§2.2) dissolves rather than being chosen.
- **Layer C's "no body buffer" property is preserved.** `LinesTo::push_line`
  is incremental; only the subprocess adapter ever holds the full text, and
  only because it *received* the full text from the OS.
- **`cmd_alias`, compound commands, shell-free quoting are all decided once**
  in `TmuxCommand` (Seams A & C), not re-litigated per command.

### 5.3 How `-P` and parameterization resolve `[inf]`

Same conclusion as the proposal, reached more cleanly now that construction is
pure: **parameterization has exactly one answer — the `cmd::` builder.** `-P`
is a flag like any other; what it flips is the *reply type*. In the split
design that's natural: `split-window -P -F '#{pane_id}'` is a `cmd::SplitWindow`
whose `into_parser` vends a `String` parser (single value), while fire-and-
forget is `render()` + an exec that ignores the reply. "Always-report create
commands" becomes the obvious shape rather than a special case — agree with
§3.3 of the proposal.

One add: because **mutation commands are more natural over control mode**
(side-effect notifications like `%pane-changed` are already handled by the
`Handler`/`Interest` split, `control_mode/command.rs:81-118`, and subprocess has
no such notion), I'd resolve the proposal's open question *"does any real
caller need `commands::` over control mode today?"* toward: **control mode is
the primary transport; subprocess is the legacy/compat adapter.** That sets
migration priority — make `cmd::`+`reply::` control-mode-first, keep
subprocess working via the `TmuxCommand` shim for the 91 existing raw-argv
callers. `[src]` + `[inf]`

---

## 6. What I'd do, and in what order

The proposal's Path A (thin slice) is the right *kind* of move but, as ordered
in §6, it puts the safest cleanup (`target::`) first and the thesis-probing
slice fourth. **Reorder so the first cut probes the load-bearing claim.**

The load-bearing claim is: *one construction + one parser can serve both
transports for a real command.* If that's false, the whole target shape
changes. If it's true, everything else is mechanical. So probe it first.

1. **The thesis slice (one command, both transports, one parser).** Take
   `ListPanes`. Define `reply::Pane` + a `FromLines` parser (move
   `typed.rs:94-109`'s shlex logic into `reply::`). Define `cmd::ListPanes`
   (construction only, `render() -> TmuxCommand`, honor `cmd_alias`). Wire it
   through `exec::control` (delete `typed::ListPanes`) **and**
   `exec::subprocess` (feed captured stdout lines to the same parser). Prove
   the *same parser* parses both. **This is the only irreversible-ish step and
   it's tiny.** `[inf]`
2. **`target::` wiring — in parallel, independently.** Pure construction
   cleanup (§2.1); reversible; doesn't depend on (1) and doesn't probe the
   thesis. Ship it whenever.
3. **Retire Layer B's positional engine.** Replace `formats_output.rs:40-44`'s
   split+index with the `reply::` `FromLines` parser; fix the `buffers_ctl`
   OOB panic for free (Seam D). `variables::` becomes full-fat reply types. `[src]`
4. **bon on `cmd::`.** Once the slice confirms owned-`String`+typed-target is
   the shape, `#[derive(bon::Builder)]` deletes the setter boilerplate the
   generator will eventually own. `[inf]`
5. **Decide the generator** *after* the slice — and target it at the §5 shape
   (generatable: flat owned fields, one `target()`, `render()->TmuxCommand`,
   hand-shaped per-version render branches as data). Not the current Layer-A
   shape. `[inf]`

### Reversibility ledger (mine, more honest about what probes what)

| move | reversible? | does it probe the thesis? |
|---|---|---|
| thesis slice (one cmd, both transports) | yes (one command) | **yes — this is the whole bet** |
| wire `target::`, collapse `-t` | yes, easily | no (orthogonal cleanup) |
| retire Layer B positional engine | yes (mechanical) | partially (proves one-parser-fits-all) |
| bon on `cmd::` | yes | no |
| generate all 91 into the new shape | **no** | n/a — only after the thesis is proven |

---

## 7. Taste calls (mine, grounded)

- **Drop `Cow<'a, str>` for `String`.** Layer A's `Cow` infects every signature
  and forces lifetime management that neither transport benefits from — control
  mode renders to a `String` immediately, subprocess commands are short-lived.
  Layer C already uses owned `String`/`Into<String>`. Converge there. `[src]`
- **`TmuxCommand` stays.** It is not the enemy; it is the structured render
  type both transports can project from. Don't flatten it to a `String`
  (Seam A). `[src]`
- **Honor `cmd_alias` in render.** One decision, in `TmuxCommand`, via the
  existing `const`s (Seam C). `[src]`
- **Converge on `#{q:}`+shlex / tab parsing; retire positional split** (Seam D). `[src]`
- **Control mode is primary; subprocess is the adapter** (§5.3). `[inf]`
- **Defer the "phased builder"** (shared flag prefix + terminal reply-picker).
  Agree with the proposal: only earns its machinery if the type coupling proves
  too rigid — and §5.2 shows it won't. `[inf]`

---

## 8. What I'd explicitly not do

- **Don't collapse `TmuxCommand` into a flat `String`.** Loses shell-free argv
  and compound commands (Seam A). `[src]`
- **Don't fuse parse state into `cmd::` structs** to satisfy the current
  `Command` trait shape — that re-introduces the disease (§4). Change the
  trait. `[src]`
- **Don't put a parser-combinator on the row parsers.** The
  [`parser-libraries`](../parser-libraries/discussion.md) ADR (stable, verified)
  already settled this: framing/row dispatch stays hand-rolled + `shlex`;
  `winnow` is reserved for grammars (layout trees, format strings). The layer
  merge inherits that line. `[src]`
- **Don't async the transport.** No signal anywhere (`.test-agent/todo.md:135-143`).
  `[src]`

---

## 9. Open questions that remain (and which the slice would settle)

- **Does the same `FromLines` parser genuinely fit both the streamed and the
  capture-then-split cadence?** I believe yes (Seam B), but the slice exists to
  falsify this if it's wrong. `[inf]`
- **One wide reply struct projected, vs focused + full-fat siblings?**
  Answerable either way once the parser is shared (Seam D); pick after the slice.
  `[inf]`
- **Generator source of truth.** Argspec gives the flag inventory; the
  per-version *semantic* branches (the `split_window.rs:322-338` kind) stay
  hand-authored as data. Confirm the boundary during generator design. `[src]`+`[inf]`
- **Upstreaming posture** (unchanged from the proposal — decide fork-vs-PR
  before Path B; see `.test-agent/todo.md:122-133`). `[src]`

---

## 10. References

Verified by me this session (`[src]`):

- Layer A — struct, 4× per-flag dup, version-branched build:
  `commands/windows_and_panes/split_window.rs:68-134` (fields), `:136-188`
  (setters), `:255-364` (`build()`; the `-l`/`-p` semantic flip at `:320-344`;
  `-t` target-window→target-pane at `:346-356`); `precentage` typo at
  `:117,:342`.
- `TmuxCommand` render surface: `commands/tmux_command.rs:17-53` (struct +
  `use_alias`), `:83` (`Display`), `:281` (`to_vec`), `:323` (`to_command`),
  `:505` (`into_tmux`). Compound: `commands/tmux_commands.rs:23-44`.
- `cmd_alias` honored in A via consts: `commands/constants.rs:742-745`;
  `tmux_command.rs:52,291`. Ignored in C: `control_mode/typed.rs:92`.
- Subprocess-only exec: `commands/tmux.rs:484,495,506`.
- Layer C `Command` trait + "no body buffer" doc: `control_mode/command.rs:15-33`.
- Layer C fuses construction+parse: `control_mode/typed.rs:64-68` (struct),
  `:84-113` (impl); 15 commands, focused reply types at `:51,118,197,286,356,
  509,665,760,877,1008`. Handler/Interest (mutation side-effects):
  `control_mode/command.rs:81-118`.
- The collision symptom: `control_mode/mod.rs:41-44` (deliberate non-re-export);
  crate-root globs `lib.rs:511,513,520`.
- Layer B positional engine + OOB: `formats/formats_output.rs:40-44`.
  `PanesCtl` composes A + subprocess: `variables/pane/panes_ctl.rs:13,19,124-135`.
  Layout FSM panic liability: `variables/layout/layout_cell.rs:142,160` (via the
  parser-libraries ADR).
- Orphaned targets: `target/mod.rs:30-36`, `target/target_pane.rs:5-11`.
- `-t` explosion: 104 methods (32+30+25+16+1), counted this session.
- No generator: no `build.rs`/`xtask`; `scripts/man_tmux/*.sh` emit no Rust.
- Upstream already anticipated the question: `ROADMAP.md:297-298` (builder
  pattern), `:454` (macro for fn generation), `:493` ("Binary and control mode
  commands commons?"), `:530,547` (consuming-builder debate).

Sibling / prior artifacts:

- [`proposal.glm.md`](proposal.glm.md) — the proposal under review.
- [`../parser-libraries/discussion.md`](../parser-libraries/discussion.md) —
  stable ADR: framing hand-rolled, `winnow` for grammars only.
- `.test-agent/todo.md` — coverage re-assessment, upstreaming notes,
  no-async-signal note (`:135-143`).
