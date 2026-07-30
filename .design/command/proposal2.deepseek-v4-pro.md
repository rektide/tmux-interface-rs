---
type: Design review / counter-proposal
title: The coupling is the trait — a response to proposal.glm.md
description: The GLM proposal correctly identifies three-layer conflation but its "integrated" Command-trait recommendation preserves the same coupling it diagnoses, just widened to cover more commands. This review explores an alternative factoring, reframes the generator question around what would actually be emitted, and proposes a more reversible step order.
resource: .design/command/proposal2.deepseek-v4-pro.md
tags: [architecture, commands, control-mode, variables, parameterization, factoring]
status: draft
generated: { by: ai:deepseek-v4-pro, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: proposal-glm
    title: Command architecture proposal (GLM)
    author: ai:glm
  - id: todo-addendum
    title: ".test-agent/todo.md"
    author: ai:glm + ai:deepseek-v4-pro
  - id: source-exploration
    title: Deep exploration of the full crate
    author: ai:deepseek-v4-pro (explore subagent)
---

# The coupling is the trait

A response to [`proposal.glm.md`](proposal.glm.md), written as an independent
voice in the design wave. The GLM proposal did solid mapping work (§1–§2). This
response challenges its recommended direction (§3–§6) and offers an alternative.

---

## 0. What the GLM proposal gets right

Acknowledge these before disagreeing:

1. **The three-concern decomposition is the right lens.** Construction,
   transport, and reply genuinely are what the three layers each conflate.
   This is a durable framing that will outlast any particular solution.

2. **The `target::` module is orphaned and wiring it in is the highest-signal,
   lowest-risk first move.** The types exist, the collapse of 104 hand-written
   `-t` setters into one type-safe `target()` is pure construction-layer cleanup,
   and it touches no transport logic. Step 1 in any plan.

3. **The code generator is missing.** The `// auto-generated file` headers on
   ~297 files are aspirational. No `build.rs`, no `xtask`, no generator. The
   `scripts/man_tmux/` scripts are research aids, not emitters. Fixing this
   is the single biggest leverage point in the crate.

4. **`bon` on Layer C is low-risk and deletes real boilerplate.** No argument.

5. **The step order is sensible for proving things before scaling.** The
   reversible-first, irreversible-later framing is correct. The dispute is
   about *which* shape is being proven.

---

## 1. The central tension: the `Command` trait is the conflation, not the cure

The GLM proposal's disease diagnosis (§2):

> Each layer independently reifies "a tmux command" and "a pane/session/…"
> because it hard-codes all three concerns (construction, transport, reply)
> into one type.

And its prescription (§3.2):

> Make Layer A's structs implement Layer C's trait, sharing reply types.

**These two statements are in tension**. The `Command` trait
(`[src/control_mode/command.rs:21-33]`) couples `render()` (transport-format)
with `push_body_line()`/`finish()` (reply-parsing) in a single impl. That
coupling exists in Layer C *because there was no factoring* — `render()` and
`finish()` were simply placed in the same trait as a convenience. The proposal
wants to extend that coupling to all 91 Layer A commands.

This is not "factoring." It is **replicating the coupling at larger scale**.
The three concerns are still hard-coded into one type; they just share reply
types now.

Concretely, here is what implementing `Command` for a Layer-A struct looks like
in the proposed model:

```
impl Command for commands::ListPanes<'_> {
    type Reply = Vec<reply::Pane>;    // reply concern
    fn render(&self) -> String { ... } // transport concern: render to argv
    fn push_body_line(&mut self, line: &str) { ... } // reply concern: parse
    fn finish(self) -> Result<Self::Reply, Error> { ... } // reply concern: finalize
}
```

The construction concern (`ListPanes` struct + `build()`) remains separate from
the `Command` impl — but `render()` IS the transport concern, and
`push_body_line`/`finish()` IS the reply concern. The `Command` trait *is* two
concerns glued together. There's no separation to gain.

### 1.1 The irony: `RawCommand` already shows what factoring looks like

Sitting in the same file, four lines above the `Command` trait
(`[src/control_mode/command.rs:50-79]`), is `RawCommand` — a type that
separates construction from reply:

```rust
pub struct RawCommand {
    cmd: String,                         // construction
    body: Vec<String>,                   // reply accumulator
}
impl Command for RawCommand {
    type Reply = Vec<String>;            // reply type
    fn render(&self) -> String { ... }   // transport: just the string
    fn push_body_line(...) { ... }       // reply: accumulate lines
    fn finish(self) -> ... { ... }       // reply: return accumulated
}
```

`RawCommand` is proof that *you can already separate construction from reply*
within the existing `Command` trait — the `cmd` is arbitrary, the reply is
generic. The typed commands (`ListPanes` etc.) re-couple construction and reply
because they chose to, not because the trait forces it.

This is the pattern the unified layer should build on: **a `Command`
implementation that is parameterised by an external reply parser, not one that
bakes the parser into the struct's own impl.**

---

## 2. What the GLM proposal under-examines

### 2.1 The `Formats`/`FormatsOutput` system (3806 lines across 3 files)

The GLM proposal says "bon does not help here" (§4.1) and moves on. But
`FormatsOutput` is the second-largest body of repetitive code in the crate
(after `commands/`) and arguably the more fragile one — the index-out-of-range
bug in `buffers_ctl` (`[.test-agent/todo.md:99-102]`) at
`src/formats/formats_output.rs:43` is a direct result of the manual positional
registry pattern.

The proposal's `reply::` module (§3.1) would need to address this. The question
is: **does the positional-separator-split parser model survive into `reply::`,
or does it get replaced?** Layer C already switched to `#{q:}`+`shlex` parsing
(quoting-safe, tab-separated). A unified reply layer that keeps both parsers
has two parsing strategies per command; a unified layer that drops positional
parsing has to redesign how `variables::` works.

Neither path is wrong, but the proposal doesn't acknowledge that this is a
decision point as large as the integrated-vs-factored choice.

### 2.2 The macro layer is a parallel duplication axis

Every command builder has a companion `_macro.rs` file providing `macro_rules!`
inline syntax (`split_window!{ ... }`), with identical `#[cfg]` gating. The
proposal doesn't mention this at all. Any unified construction layer needs an
answer for the macro surface: keep it, drop it, generate it too? The macros are
used by callers; they can't silently vanish.

### 2.3 The `&'a` lifetime clouds the merge

Layer A command builders use `Cow<'a, str>` for flag values — they can borrow
from the caller. Layer C uses owned `String` — no lifetime, no borrowing. The
proposed merge (§3.2) says "cleaned-up `commands::` structs: private fields,
bon setters, one `target()`, `target::` wired in" but doesn't address whether
they keep the lifetime or go owned.

If they go owned (like Layer C), the `Command` trait impl is straightforward
but every existing `commands::` caller that passes borrowed strings breaks. If
they keep `Cow<'a, str>`, the `Command` trait gains a lifetime parameter
(`Command<'a>`) that contaminates the entire transport layer, or the structs
need to own their data for the `Command` impl while still presenting a
borrowing API. This is a real design tension worth its own section.

### 2.4 `-P` mutations are the highest-value gap, not an edge case

The `.test-agent/todo.md` addendum (§Addendum item 1) correctly identifies
`-P` mutations (`split-window -P`, `new-window -P`, etc.) as the biggest
user-facing gap — callers genuinely want the new id back. The GLM proposal
mentions `-P` only in passing (§3.3) as "the only thing special about `-P` is
that it flips the reply shape" and recommends deferring the "phased builder"
approach.

But `-P` makes a mutation command *become* a read command — it adds stdout
where there was none. In the integrated model (reply coupled to command type),
this means you need **two command types** for the same tmux operation:
`SplitWindow` (mutation, `Reply = ()`) and `SplitWindowAndReport` (mutation
with `-P + -F`, `Reply = String`). Or the reply is `Option<T>` and the caller
checks. Neither is satisfying.

The factored model handles this naturally: the reply parser is chosen at the
call site. `split_window(...).with_flag("-P").with_flag("-F", "#{pane_id}")`
run through `control_session.execute_parsed::<String>(cmd)` works because the
reply type is an explicit type parameter, not an associated type on the command.

This is the *first concrete use case* for "same construction, different reply."
The GLM proposal says to revisit if one appears; it already exists.

### 2.5 The error model divergence

Layer A (subprocess) returns `Result<TmuxOutput, Error>` — raw bytes,
success-or-failure based on exit code.

Layer C (control mode) returns `Result<C::Reply, Error>` — typed replies,
success-or-failure based on `%error` blocks, reader EOF, etc.

These are different error models. `TmuxOutput` has no reply type. The `Error`
type (`[src/error.rs]`) currently wraps process exit codes (Layer A) and
control-mode protocol errors (Layer C). A unified execution layer would need
to reconcile: does `exec::subprocess` also parse replies (from stdout bytes)?
Or does it stay raw-bytes and leave parsing to the caller? The proposal says
"the reply comes from `reply::Panes`" but doesn't specify how the subprocess
transport feeds bytes into the reply parser.

### 2.6 Co-location of changes

In the current layout, when tmux 3.7 changes a flag on `list-panes`, the change
touches one file: `commands/windows_and_panes/list_panes.rs` (field + setter +
build). In the proposed layout (`cmd::` + `reply::`), the same change touches
three files: the construction struct (field + setter), the render method (if
separate from construction), and the reply type (if the flag affects output).

The current per-command file layout is bad for duplication but good for
co-locating all aspects of a command. A generator that emits per-command files
containing construction, render, and reply would preserve co-location while
eliminating duplication — and because the generator produces the files, the
"duplication" is in the generator's templates, not in the crate source.

---

## 3. An alternative: the spec + dispatch model

Instead of making every command implement a coupled `Command` trait, define
three traits that compose at the call site:

```rust
/// Something that can produce a tmux command argv.
trait IntoSpec {
    fn into_spec(&self) -> CommandSpec;
}

/// Something that can parse reply lines into a typed value.
trait FromReply: Sized {
    fn push_line(&mut self, line: &str);
    fn finish(self) -> Result<Self, Error>;
}

/// Convenience: pair a spec builder with a reply parser and execute.
struct TypedCommand<S, R> {
    spec: S,
    reply: R,
}
```

The transport layer has one method per transport, generic over reply type:

```rust
impl ControlSession {
    fn execute<S: IntoSpec, R: FromReply>(&self, cmd: S, reply: R)
        -> Result<R, Error>;
}

impl Exec {
    fn execute_subprocess<S: IntoSpec, R: FromReply>(&self, cmd: S, reply: R)
        -> Result<R, Error>;
}
```

The call site looks like:

```rust
// Factored: explicit type parameters
let panes = session.execute(
    ListPanes::new().all(),
    PanesParser::new()
)?;

// Or: convenience wrapper (still factored underneath)
let panes = session.execute_typed::<ListPanes, PanesParser>(
    ListPanes::new().all()
)?;
```

The key difference from the GLM integrated model:

| concern | integrated (GLM) | factored (this) |
|---|---|---|
| construction | `ListPanes` struct | `ListPanes` struct |
| transport coupling | `Command::render()` is on the struct | `IntoSpec::into_spec()` returns a value type |
| reply coupling | `Command::Reply` associated type | `FromReply` trait, separate from construction |
| `-P` mutation | two command types or `Option<T>` reply | different `FromReply` impl at call site |
| subprocess replies | undefined in the proposal | `FromReply` impl that reads from `TmuxOutput` bytes |

This is the same number of types as the integrated model (one construction
struct + one reply impl per command), but they compose at the call site instead
of being glued together in a trait impl. The cost is a type parameter at the
call site instead of an associated type. The benefit is genuine factoring:
construction is transport-agnostic, reply is transport-agnostic, and the caller
chooses the pair.

### 3.1 The ergonomics gap is a library concern, not a type-system concern

The GLM proposal argues that `session.execute(ListPanes::new()) -> Vec<Pane>`
is better ergonomics than an explicit type parameter. This is true for the
simplest case but **is achievable in either model**:

In the factored model, a convenience wrapper restores the ergonomics:

```rust
// Library provides this blanket impl:
impl ControlSession {
    fn list_panes(&self, cmd: ListPanes) -> Result<Vec<Pane>, Error> {
        self.execute(cmd, PanesParser::new())
    }
}
```

This costs one convenience method per command, which is what you'd write
anyway. The difference is that the coupling lives in the convenience layer
(which is optional), not in the trait (which is compulsory).

---

## 4. The generator question, reframed

The GLM proposal casts the generator as Path B — a strategic but risky
alternative to the integrated model. This frames generator and factoring as
competing choices. They are orthogonal.

### 4.1 What would a generator actually emit?

The current 91 command builder structs are ~132 lines each on average
(hand-written). A generator would emit:

1. **The struct** — fields, visibility, cfg gates, doc comments. Derives bon.
2. **The builder impl** — setters (covered by bon) + `target()` (wired to `target::` types).
3. **The render method** — `into_spec()` returning `CommandSpec` or
   `render()` returning `String`. This contains the version-conditional flag
   ordering that bon cannot generate.
4. **The reply parser** — if coupled to the command (integrated model), the
   `push_body_line`/`finish` impl. If factored (this model), a separate
   `XxxReply` parser type.
5. **The macro** — `macro_rules!` companion.

The generator emits items 1-5 from tmux's source (`cmd-*.c` argspecs) or man
pages (`SYNOPSIS` section). Items 1-3 are mechanical. Item 4 is where the
integrated-vs-factored choice matters: in the integrated model, the generator
emits the `Command` impl in the same file; in the factored model, it emits a
separate `XxxReply` type.

**The generator is the forcing function for the architecture decision, not a
competing path.** If you're going to emit 91 structs, you need to know the
target shape before you write the emitter. Path A (thin slice) validates the
shape; Path B (generator) scales it. They are a sequence, not a choice.

### 4.2 The `Formats` system is the generator's hardest target

The current `FormatsOutput` (positional registry) and Layer C's `shlex`-based
parsers are both hand-written. A generator that emits reply parsers from tmux's
format variable definitions (`#{pane_id}`, `#{pane_title}`, etc.) would be
higher-leverage than a generator for command structs — there are far more
format variables (~200) than commands (~90), they have type annotations (bool,
string, usize), and the parsing is more repetitive.

This is unexplored territory. Neither the GLM proposal nor the current codebase
has a story for generating the `Formats`/`FormatsOutput` system. It's worth
keeping the question open: **does the generator target commands, format
variables, or both?**

---

## 5. A revised step order

The GLM proposal's step order is reasonable but front-loads the integrated
`Command` trait adoption before the generator decision. A more conservative
order that proves factoring without locking into a coupling model:

### Phase 1 — construction-only (reversible, ship immediately)

1. **Wire `target::` into command builders.** Replace the 104-method `-t`
   explosion with `target(&TargetPane)`/`target(&TargetSession)`/etc. Pure
   construction-layer cleanup. Nothing else changes.
2. **Adopt `bon` on the control-mode typed commands only.** Prove the idiom.
   Ships immediately as an improvement to Layer C.
3. **Extract `IntoSpec` trait** (construction → `CommandSpec`). Layer A structs
   implement it. This is the factoring seam — construction is now
   transport-agnostic. Does not change any existing API; `build()` still works.

### Phase 2 — transport bridging (reversible, one command at a time)

4. **Implement `FromReply` for existing reply types** (both full-fat
   `variables::Pane` and focused control-mode `Pane`). Each parser is a separate
   type, not coupled to a command struct.
5. **Bridge: run `commands::ListPanes` through control mode** using the factored
   pattern (`IntoSpec` + `FromReply` composed at call site). Prove that
   construction and reply are genuinely independent. Works alongside existing
   APIs; nothing breaks.
6. **Delete the Layer-C duplicate `ListPanes`** once the bridge works. One
   command at a time, fully reversible.

### Phase 3 — generator (the point of no return)

7. **Decide generator input** — tmux `cmd-*.c` argspecs vs man page SYNOPSIS.
   The argspec is precise (`"AgF:Hpqst:vw"` gives you flag names, types, and
   required/optional status mechanically). The man page gives descriptions and
   ordering. Recommend argspec for structure + man page for docs.
8. **Decide generator output shape** — by this point, Phase 2 has validated
   whether `IntoSpec` + `FromReply` (factored) or a coupled `Command` impl
   (integrated) is the right target. The generator emits into the proven shape.
9. **Build the emitter.** Parse tmux source → emit Rust structs + parsers +
   macros. Replace all 91 hand-written command files at once. Keep a
   `generated/` directory separate from hand-maintained code so the generator
   output is auditable.

### Phase 4 — reply system (once the transport is solid)

10. **Reconcile `variables::` and `reply::`.** Decide whether the full-fat
    positional-separator model survives or is replaced by `#{q:}`+`shlex`. If
    replaced, the `Formats` system shrinks to format-string generation only
    (no parsing) and `FormatsOutput` is deleted. If kept, `FormatsOutput` lives
    alongside `FromReply` parsers.

### Why this order instead of the GLM order

| GLM step | This step | difference |
|---|---|---|
| 4. Bridge via `Command` trait (integrated) | 4. Bridge via `IntoSpec` + `FromReply` (factored) | The trait doesn't couplerender and reply; the call site does |
| Generator after bridge | Generator after bridge | Same — both agree the shape must be proven first |
| `reply::` extraction before bridge | `reply::` after transport bridge | Reply types exist in both models; extracting them before proving the transport seam is premature |
| No `Formats` analysis | `Formats` decision in Phase 4 | The proposal ignores the second-largest code body in the crate |

---

## 6. Open questions the GLM proposal already identified (endorse)

These are good questions from §5 of the proposal; they remain open:

- **Does any real caller need `commands::` over control mode today?** The answer
  determines whether subprocess is a legacy adapter or a peer transport.
- **Upstreaming posture.** A merge this large likely forecloses upstreaming to
  `AntonGepting/tmux-interface-rs` as one PR. Decide fork-vs-upstream before
  committing to the generator.
- **Generator input.** Argspec vs man page. My addition: the argspec is
  mechanically precise — `cmd-list-panes.c`'s argspec is `"aF:f:st:"`. A parser
  for this format would be ~200 lines and covers all commands.

---

## 7. Reversibility ledger (extended)

| move | reversible? | notes |
|---|---|---|
| wire `target::`, collapse `-t` | yes | existing types, construction-only |
| bon on Layer C | yes | hand-revertible |
| `IntoSpec` trait on command builders | yes | additive; `build()` still works |
| `FromReply` trait on existing reply types | yes | additive; existing parsers still work |
| bridge one command (factored) | yes | delete the bridge, keep the original |
| delete a Layer-C duplicate after bridge | yes | git revert |
| generate all 91 structs | no | large, hard to undo |
| reconcile `variables::` and `reply::` | no | affects callers of `variables::` |
| `Formats` system replacement | no | affects callers of `variables::` |

The recommendation is to keep everything reversible through Phase 2, make the
generator decision consciously in Phase 3, and defer the `Formats` question to
Phase 4 when the transport architecture is settled.

---

## 8. Summary: the one real fork

The GLM proposal framed the choice as "integrated vs factored" — a single
`Command` trait that couples render and reply, vs explicit type parameters.
Both are valid; both can deliver good ergonomics.

The deeper fork is: **does the `Command` trait as currently defined (`render +
push_body_line + finish`) survive?** If yes, the integrated model is the natural
extension — one trait impl per command, reply as an associated type. If no, the
trait is split into `IntoSpec` (construction → render) and `FromReply` (lines
→ typed value), and they compose.

My recommendation is the latter, for two reasons:

1. **`RawCommand` already proved it works.** The separation is already in the
   codebase, used for 59 mutation commands.

2. **The `-P` mutation problem is a genuine use case for "same construction,
   different reply,"** and the integrated model has no clean answer for it
   beyond doubling the number of command types.

Prove it on one command (Phase 2, `ListPanes`). If the ergonomics are
unacceptable, the integrated model hasn't been precluded — the `IntoSpec` +
`FromReply` types can be wrapped in a convenience `Command` impl that recouples
them. Going the other direction (starting integrated, trying to factor later)
is harder because the coupled `Command` impls would all need to be rewritten.

---

## 9. References

Codebase citations from the explore sub-agent and direct reads:

- `Command` trait + `RawCommand`: [`src/control_mode/command.rs:21-79`](/src/control_mode/command.rs#L21)
- `BodySink` trait: [`src/control_mode/command.rs:41-48`](/src/control_mode/command.rs#L41)
- `typed.rs` (15 typed commands): [`src/control_mode/typed.rs:1-1304`](/src/control_mode/typed.rs#L1)
- Intentional non-re-export: [`src/control_mode/mod.rs:41-44`](/src/control_mode/mod.rs#L41)
- `TmuxCommand` struct: [`src/commands/tmux_command.rs:17-53`](/src/commands/tmux_command.rs#L17)
- Layer A example (`ListPanes`): [`src/commands/windows_and_panes/list_panes.rs:31-52`](/src/commands/windows_and_panes/list_panes.rs#L31)
- Orphaned `target::` types: [`src/target/mod.rs:30-36`](/src/target/mod.rs#L30), [`src/target/target_pane.rs:1-50`](/src/target/target_pane.rs#L1)
- Version-gated `build()` (split_window): [`src/commands/windows_and_panes/split_window.rs:323-338`](/src/commands/windows_and_panes/split_window.rs#L322)
- `FormatsOutput` (3806 lines total): [`src/formats/formats_output.rs:7-11`](/src/formats/formats_output.rs#L7), [`src/formats/variable.rs`](/src/formats/variable.rs), [`src/formats/variable_output.rs`](/src/formats/variable_output.rs)
- `PanesCtl` (variables controller): [`src/variables/pane/panes_ctl.rs:7-14,45-136`](/src/variables/pane/panes_ctl.rs#L7)
- Feature chain: [`Cargo.toml:14-108`](/Cargo.toml#L14)
- `scripts/man_tmux/` (research aids, not generators): [`scripts/man_tmux/`](/scripts/man_tmux/)
- `FormatsOutput` index bug: [`.test-agent/todo.md:99-102`](/.test-agent/todo.md#L99)

Sibling artifacts:
- [`.design/command/proposal.glm.md`](proposal.glm.md) — the proposal this responds to
- [`.test-agent/todo.md`](/.test-agent/todo.md) — coverage analysis and addendum
