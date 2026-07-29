---
type: Design proposal
title: Command architecture — factoring construction, transport, and reply
description: A map of the current three-layer duplication in tmux-interface-control and a proposal to factor it into composable concerns, with taste calls on bon, codegen, and the integrated-vs-factored fork.
resource: .design/command/proposal.glm.md
tags: [architecture, commands, control-mode, variables, parameterization, bon]
status: draft
generated: { by: ai:glm, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: explore-variables
    title: Sub-agent map of the variables layer
    author: ai:glm (explore subagent)
  - id: explore-commands
    title: Sub-agent map of the commands layer architecture
    author: ai:glm (explore subagent)
  - id: explore-parameterization
    title: Sub-agent survey of parameterization idioms + bon fit
    author: ai:glm (explore subagent)
  - id: todo-addendum
    title: ".test-agent/todo.md addendum (coverage re-assessment)"
    author: ai:glm
---

# Command architecture — a proposal

A design artifact for reconciling the `commands` / `variables` /
`control_mode::typed` layers. Written by `ai:glm` as one voice in a design
wave; expect sibling `proposal.<model>.md` files to compare against.

**Provenance legend** (carried from `.test-agent/todo.md`):

- `[src]` — claim verified against tmux-interface source (`file:line` given).
- `[live]` — claim verified against live tmux.
- `[assistant-inferred]` — projection/opinion, not a verified fact.

The *factual map* in §1–§2 is `[src]` (grounded by three explore sub-agents).
The *reframe, taste calls, and ways forward* in §3–§6 are `[assistant-inferred]`.

---

## 0. Status & scope

This is a **scoping proposal**, not a spec. Its job is to (a) establish a shared
map of where things are, (b) name the disease precisely, and (c) lay out the
credible target shapes with a recommended direction — so that follow-up work
(grilling, a slice implementation, or a codegen effort) has a stable artifact to
react to.

Scope is the **command-construction + execution + reply** architecture of the
crate. It does **not** cover: the control-mode transport internals (parser,
session pump — those are sound), the notification/output event model, or
upstreaming strategy (covered in `.test-agent/todo.md`).

---

## 1. Background: where stuff is now

The crate has three layers that each reify "a tmux command" and (for read
commands) "a pane/session/…". They are not copies of one another — they are
three answers to three different questions, each hard-coding all three answers
into one monolith. That conflation is the disease; the duplicate names
(`ListPanes`, `Pane`) are the symptom.

### 1.1 The three layers

**Layer A — `commands/`** — *the command-line builder catalog.*

- ~91 per-tmux-command builder structs, organized in subdirectories that mirror
  the tmux man page headings (`windows_and_panes/` 40, `clients_and_sessions/`
  17, `buffers/` 10, …). `[src commands/mod.rs:171]`
- Each command is a **quartet of files**: `<name>.rs` (struct + builders +
  `build()`), `<name>_macro.rs` (`split_window!{ … }` macro), `<name>_tests.rs`,
  and a re-export in the subdir `mod.rs`.
- Consuming builder (`mut self -> Self`), **`pub` fields**, `Cow<'a, str>` for
  values. Example: `[src commands/windows_and_panes/split_window.rs:69,136,255]`.
- **Pervasive `#[cfg(feature = "tmux_X_Y")]` gating** on each field, each setter,
  each `build()` arm, and each macro arm — **4× duplication per flag**, kept in
  sync by hand.
- Version chain is linear in `Cargo.toml` (`tmux_0_8` → … → `tmux_3_6a`,
  `tmux_stable = tmux_3_6`, `tmux_latest`); default features are
  `[tmux_stable, cmd_alias, control_mode, serde]`. `[src Cargo.toml:22-108]`
- `build()` returns a **`TmuxCommand`** — which is a **struct, not a trait**
  (`[src commands/tmux_command.rs:17]`). It is both an argv renderer
  (`to_vec()` `:281`) and a `std::process::Command` factory (`to_command()` `:323`,
  `into_tmux()` `:505`).
- **Execution is subprocess-only**: `Tmux::output()/spawn()/status()`
  (`[src commands/tmux.rs:484,495,506]`) fork/exec the `tmux` binary and hand
  back a raw `TmuxOutput` byte pipe. **Zero awareness of control mode's
  `%begin/%end` framing** — the only notion of control mode is the boolean `-C`
  flag on the `Tmux` binary struct.

**Layer B — `variables/`** — *the full-fat read model over CLI stdout.*

- Strongly-typed projection of tmux's entire `#{...}` FORMATS table: `Pane`
  (~35 fields, `[src variables/pane/pane.rs:23]`), `Session`, `Window`, `Client`,
  `Buffer`, plus `Layout`/misc/cursor/mouse/selection helpers.
- Pure `FromStr` parser of **already-captured text**. Parse engine lives in
  `src/formats/`: `Formats` builds the `#{...}` query string, `FormatsOutput`
  decodes the reply **positionally, separator-split**
  (`[src formats/formats_output.rs:40]` — `s.split(separator)` + zip). Order is
  positional, **no quoting/escaping** — which is exactly why this layer cannot
  tolerate values containing the separator.
- Accessed via `*Ctl` controllers (`PanesCtl` `[src variables/pane/panes_ctl.rs:7]`)
  that compose Layer A's `ListPanes` + an injectable subprocess `invoker` fn,
  call `Panes::from_str(&output)`, and **always query every field** for the
  entity. `[src variables/pane/panes_ctl.rs:45,127,135]`
- **Zero awareness of control mode.** A grep for `%begin/%end/ControlSession`
  under `src/variables/` returns only the *format variable name*
  `client_control_mode`.

**Layer C — `control_mode/typed.rs`** — *the focused, transport-aware read
commands (a fork addition, gated by the `control_mode` feature).*

- 15 typed commands: `ListPanes`, `ListSessions`, `ListWindows`, `ListClients`,
  `ListBuffers`, `DisplayMessage`, `CapturePane`, `ShowOptions`, `ListKeys`,
  `ShowEnvironment`, `ShowHooks`, `ListCommands`, `FindWindow`, `ShowBuffer`,
  `HasSession`.
- Private fields, `String`/`Option<String>` (no lifetime), consuming builder
  (`mut self -> Self`) with `impl Into<String>` setters. `[src control_mode/typed.rs:64,535]`
- Implements the **`Command` trait** (`[src control_mode/command.rs:21]`):
  `type Reply; fn render(); fn push_body_line(); fn finish()`. This is the
  streaming `%begin/%end` parser interface — the polar opposite of Layer A's
  argv + byte-pipe model.
- Executor: `ControlSession::execute` (`[src control_mode/session.rs:354]`).
- Reply parsing is **quoting-safe** (`#{q:}` + `shlex` or tab-separated rows),
  unlike Layer B. Serde on reply structs.
- **Deliberately NOT re-exported** to avoid a name collision:
  `[src control_mode/mod.rs:41-44]` — its `Pane/Session/ListPanes/ListSessions`
  would collide at the crate root with both `variables::` and `commands::`.

### 1.2 Three concerns, each layer hard-codes all three

| concern (axis) | `commands/` (A) | `variables/` (B) | `control_mode/typed` (C) |
|---|---|---|---|
| **construction** (build a command w/ flags, version-correct) | version-gated `pub`-field builders + `tt`-macros; `Cow<'a,str>`; 4× per-flag duplication | none of its own — composes A via `*Ctl` | private-field builders; `String`; `impl Into<String>`; **no cfg gating** (latest tmux only) |
| **transport** (subprocess argv vs control-mode streaming) | **subprocess only** | subprocess (injectable invoker) | **control mode only** |
| **reply** (what comes back, how parsed) | none — raw `TmuxOutput` bytes | **full-fat** structs, positional separator-split `FromStr`, no quoting | **focused** structs, `#{q:}`+shlex, serde |

Each row is a *monolith*. A caller cannot, today, take a Layer-A `ListPanes`
construction and run it over control mode, nor get a Layer-B `Pane` from a
control-mode block body. Layer C exists as a parallel world precisely because
Layer A doesn't speak the protocol and returns bytes, not typed replies.

### 1.3 Key facts that reshape the problem `[src]`

These three facts should change how you think about the "duplication":

1. **There is no code generator.** The `// auto-generated file` header on ~297
   files is aspirational/historical. Evidence: scattered `// XXX:` notes,
   commented-out experimental code, the `precentage` typo propagating across
   files (`split_window.rs:115,220` + the macro), a hand-written `mod.rs` test
   harness. `scripts/man_tmux/` only harvests per-version man pages for the
   author to read — **it emits no Rust**. No `build.rs`, no `xtask`. This is
   hand-maintained repetitive code wearing a generator's clothes. **It is the
   single biggest leverage point hiding in the crate.**
2. **`src/target/` has typed targets that are completely orphaned.**
   `TargetPane`/`TargetWindow`/`TargetSession` enums exist with token/index/id/
   name variants (`[src target/mod.rs:30-36]`, `[src target/target_pane.rs:5-50]`)
   but **`commands/` uses them zero times** — everything is `Cow<str>`.
   Meanwhile tmux's `-t` flag is expressed by **5 different setter names across
   104 hand-written methods** (`target_window` 32, `target_pane` 30,
   `target_session` 25, `target_client` 16, plus one lone `target` at
   `list_panes.rs:89`). Layer C already collapsed this to a single `target()`.
   **The fix already exists; it is just not wired in.**
3. **No builder crate is a dependency.** No `bon`/`typed-builder`/
   `derive_builder`/`clap` anywhere (confirmed against `Cargo.toml` and
   `Cargo.lock`). The only derive in play is `serde::Serialize`. Every builder
   method in the crate is hand-written.

---

## 2. The disease, stated precisely `[assistant-inferred]`

> Each layer independently reifies "a tmux command" and "a pane/session/…"
> because it hard-codes all three concerns (construction, transport, reply)
> into one type. The duplicate names are the symptom; the conflation is the
> disease.

So "merge the three layers into one" is the wrong frame — you'd be merging
things that do different jobs. **Factor the three concerns apart so each has
exactly one home and they compose.** Once they're separable, the duplicate
`ListPanes`/`Pane` vanish because there is only one construction and the reply
types are reusable across transports.

---

## 3. Target shape (opinion) `[assistant-inferred]`

### 3.1 Module layout

```
tmux_interface::
  cmd::      construction — the ONLY home for "what flags does command X have,
             in which tmux versions." Version-gated, transport-agnostic.
             bon-derived setters. ONE target() wired to target:: types.
  exec::     transports, each consuming a cmd::
    exec::subprocess   (today's Tmux::output/spawn/status)
    exec::control      (today's ControlSession)
  reply::    reply types + parsers, transport-agnostic (each a FromLines).
             full-fat and focused variants both live here, both reusable.
  target::   (exists today, orphaned) — wire it in.
```

**Mental test:** `cmd::ListPanes` builds the spec; you hand the *same* spec to
either `exec::subprocess` or `exec::control`; the reply comes from
`reply::Panes`. Today this is impossible. Making it possible is the whole game.

### 3.2 The one real fork: integrated vs factored

The cleanest *factored* model (pick construction × transport × reply
independently) is maximally flexible but verbose. Layer C's `Command` trait
(render + reply coupled in one type) is *integrated* and gives great ergonomics:
`session.execute(ListPanes::new()) -> Vec<Pane>`.

**My taste: lean integrated, but factor only the reply types out.** The
render+reply coupling is the right ergonomic default — most callers want "run
ListPanes, get Panes." The pain is not the coupling; it is that the coupling
exists in **two places** (Layer A's argv-without-reply, Layer C's
reply-with-argv) for the same commands. Concretely:

- **ONE construction layer** — cleaned-up `commands::` structs: private fields,
  bon setters, one `target()`, `target::` wired in. Canonical "what flags X
  has." These are the things the (someday) generator emits.
- Those structs **implement the `Command` trait** (render + reply), reusing ONE
  set of reply types. Subprocess stays available via `build() -> TmuxCommand`
  for raw-argv callers.
- **Reply types in one place** (`reply::`, or commit `variables::` as that
  home) — full-fat and focused both present, each a transport-agnostic parser
  (a `FromLines`, not coupled to a transport).
- `variables::` stops being a parallel command layer; it becomes "the full-fat
  reply types + parsers." The `*Ctl` controllers collapse into transport-choice
  wrappers or are absorbed.

**Why this is tractable, not a rewrite:** Layer A already did the hard
version-gating work (91 structs); Layer C already wrote the `Command` trait and
the focused parsers. The merge is "make Layer A's structs implement Layer C's
trait, sharing reply types" — a bridge, not a greenfield.

### 3.3 How `-P` and parameterization resolve under this `[assistant-inferred]`

Once construction is its own concern, **"parameterization" has one answer** —
the unified `cmd::` builder idiom (bon-derived, one `target()`), and `-P` is
just another flag on it. The only thing special about `-P` is that it flips the
*reply* shape — and that is now purely a `Command`-trait/reply question, fully
decoupled from construction.

In the integrated model `Reply` is fixed per struct, so a create-command-that-
reports is a **distinct typed command** (always `-P`, `Reply = String`), and
fire-and-forget is the raw `build()` + subprocess/exec-without-reply path. This
makes "always-report for create commands" (UI A in earlier discussion) the
*natural consequence* of the architecture rather than a special case.

The "phased builder" alternative (shared flag prefix + terminal method that
picks reply type) only earns its machinery if the integrated coupling proves too
rigid. Recommend deferring it.

---

## 4. Taste calls `[assistant-inferred]`

### 4.1 bon — where it fits, where it doesn't

- **Not used anywhere today.** Confirmed against deps.
- **Best fit: Layer C.** No cfg gating, private fields, consuming builder.
  `#[derive(bon::Builder)]` on `ShowOptions`/`ListPanes` deletes ~30% of
  `typed.rs` with zero semantic loss. **Low-risk; recommend.**
- **Good fit: the unified `cmd::` layer**, *if* adopted as the construction
  standard. bon survives `#[cfg]` field gating (cfg runs before macro
  expansion), so version-gated fields Just Work, and it kills the 4×-per-flag
  setter duplication.
- **Cannot touch the part of Layer A that actually hurts**: the version-branched
  `build()` bodies (e.g. `[src split_window.rs:322-338]` renders `-l size` two
  different ways gated on `tmux_3_1`). No derive generates that. So bon is a
  ~40% LoC cut on construction structs, not the ~75% it first appears.
- **Wrong fit: `variables::` `Formats`** — that is a `Vec<Variable>` builder,
  not a struct-field builder; bon does not help.

### 4.2 The generator is the bigger leverage than bon `[assistant-inferred]`

If you are going to touch 91 structs anyway, **write the generator the headers
already claim exists** — emitting the structs from tmux's source/man-page (the
`scripts/man_tmux/` machinery already harvests per-version man pages). That is
far higher leverage than hand-applying bon to each file.

bon and the generator compose: the generator emits `#[derive(bon::Builder)]`
plus a hand-written `render()`/`build()` body that captures the per-version
dispatch. bon is the tactical win; the generator is the strategic one.

### 4.3 Wiring `target::` is the highest-signal, lowest-risk first move

Collapse the 104-method `-t` explosion to one type-safe `target()` that takes
`target::TargetPane`/`TargetWindow`/`TargetSession`/`TargetClient`. The types
already exist and are orphaned. Pure construction-layer cleanup, touches no
transport logic. This is reversible and immediately improves every command.

### 4.4 Integrated vs factored — the call to make consciously

| | integrated (recommend) | factored |
|---|---|---|
| ergonomics | excellent (`execute(X) -> Reply`) | verbose (pick spec × transport × parser) |
| flexibility | reply coupled to command type | any combination |
| migration cost | bridge Layer A → `Command` trait | rewrite the seams |
| risk | low (both halves already exist) | medium-high (new interaction surface) |

The integrated path wins because the coupling is ergonomic and the pieces
already exist. Revisit *only* if a real use case appears for "same construction,
different reply" beyond `-P` (none identified yet).

---

## 5. Ways forward to explore `[assistant-inferred]`

Four credible paths, ordered by my preference. None is free; each is worth
stating so the choice is conscious.

### Path A — thin vertical slice first *(recommended)*

Prove the target shape on one command end-to-end before any mass change:

1. Wire `target::` into one `target()` setter; collapse that command's `-t`.
2. Extract `reply::Pane` as a transport-agnostic `FromLines` (full-fat +
   focused variants).
3. Make `commands::ListPanes` implement the `Command` trait using `reply::Pane`.
4. Run the *same* `ListPanes` through both `exec::subprocess` and
   `exec::control`; delete the Layer-C duplicate `ListPanes`.

**Cost:** small. **Value:** proves (or falsifies) the integrated model on a real
command before scaling. If the slice feels right, the generator is mechanical;
if not, little was spent.

### Path B — generator-first *(strategic, higher risk)*

Build the codegen that the headers claim exists: parse tmux per-version man
pages/source → emit `cmd::` structs with `#[derive(bon::Builder)]` + hand-shaped
`render()`. Replaces all 91 structs at once.

**Pro:** removes the largest mass of hand-maintained code in the crate; makes
version support a data problem instead of a code problem. **Con:** big build to
land before any user-visible win; the target architecture (§3) is unproven, so
you risk generating into the wrong shape. Recommend **after** Path A validates
the shape.

### Path C — declarative target layer first *(safe increment)*

Land `target::` wiring + the `target()` collapse + bon-on-Layer-C as standalone
improvements, *without* the layer merge. Defers the hard architectural call.

**Pro:** each step ships value immediately and is independently reversible.
**Con:** does not address the core duplication; Layer C keeps re-implementing
Layer A commands. Buys time, not convergence.

### Path D — stop the bleeding *(minimal)*

Accept Layer C as a parallel world; just stop *adding* to the duplication. Add a
test/lint that no new typed command re-creates a `commands::` struct's flags by
hand — instead, future typed commands must be built atop a shared construction
helper.

**Pro:** no rewrite. **Con:** the disease persists; the `mod.rs:41-44` re-export
hack stays forever.

### Open questions to validate before committing

- **Does any real caller need `commands::` over control mode today?** If the
  subprocess path is legacy and control mode is the future, the merge priority
  inverts (control mode becomes the primary transport; subprocess is the
  adapter). `[probe-needed]`
- **Is the `variables::` full-fat model worth keeping alongside focused
  replies?** Both shapes have users; but two `Pane` types forever is costly.
  Could the full-fat model be *derived from* the focused one + a field list?
  `[probe-needed]`
- **Upstreaming posture.** A merge of this magnitude probably forecloses
  upstreaming to `AntonGepting/tmux-interface-rs` as one PR (see `.test-agent/todo.md`
  §Upstreaming). Decide fork-vs-upstream before committing to Path B.
  `[probe-needed]`
- **Generator input.** If Path B, what is the source of truth — tmux `cmd-*.c`
  argspecs, or the man page SYNOPSIS? The argspec is precise (`"AgF:Hpqst:vw"`);
  the man page is human-readable. `[probe-needed]`

### Reversibility ledger

| move | reversible? |
|---|---|
| wire `target::`, collapse `-t` | yes, easily |
| bon on Layer C | yes |
| extract `reply::` as `FromLines` | yes |
| make a command impl `Command` trait (Path A slice) | yes, one command |
| generate all 91 structs (Path B) | no — large, hard to undo |

The recommendation is to do the reversible moves first and defer the
irreversible one until the shape is proven.

---

## 6. Suggested step order

1. **Wire `target::` into one `target()` setter; collapse `-t`.** Pure
   construction-layer cleanup. Reversible.
2. **Adopt bon on Layer C only.** Lowest-risk proof of the idiom; deletes real
   boilerplate; informs whether to roll it into `cmd::`.
3. **Extract reply types to `reply::`** as transport-agnostic `FromLines`
   parsers. Unblock for sharing types across transports.
4. **Bridge: make `commands::ListPanes` implement the `Command` trait** using
   the shared reply type; delete the Layer-C duplicate. *(Path A slice.)*
5. **Decide generator** (Path B) vs. hand-extend the bridge, based on how the
   slice felt.

---

## 7. References

Layer map (sub-agent reports, summarized in §1):
- `commands/` catalog & execution: `commands/mod.rs:171`, `commands/tmux_command.rs:17,281,323,505`, `commands/tmux.rs:484,495,506`
- `commands/` example (struct/macro/build): `commands/windows_and_panes/split_window.rs:69,136,255,322-338`, `…/split_window_macro.rs:62`
- Version feature chain: `Cargo.toml:22-108` (default `:108`)
- `variables/` structs + parse engine: `variables/pane/pane.rs:23,131`, `formats/formats_output.rs:40`, `formats/variable.rs:604`, `formats/variable_output.rs:628`
- `variables/` controllers: `variables/pane/panes_ctl.rs:7,45,127,135`
- `control_mode` `Command` trait & executor: `control_mode/command.rs:21`, `control_mode/session.rs:354`
- The intentional non-re-export (the symptom): `control_mode/mod.rs:41-44`
- Orphaned typed targets: `target/mod.rs:30-36`, `target/target_pane.rs:5-50`
- The `-t` explosion: 104 methods / 5 names; lone un-prefixed `target` at `commands/windows_and_panes/list_panes.rs:89`
- Deps (no builder crate): `Cargo.toml:108-124`

Sibling artifacts:
- `.test-agent/todo.md` (coverage re-assessment addendum; upstreaming notes)
- `.design/parser-libraries/` (prior parser-library swap decision)
