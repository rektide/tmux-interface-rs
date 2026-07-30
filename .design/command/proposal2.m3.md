---
type: Design review
title: Command architecture — a second look
description: Cross-review of proposal.glm.md; pushes back on the integration framing, surfaces a fourth duplication axis, and recommends a different load-bearing slice.
resource: .design/command/proposal2.m3.md
tags: [architecture, commands, control-mode, variables, parameterization, bon, review]
status: draft
generated: { by: ai:m3, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: glm-proposal
    resource: .design/command/proposal.glm.md
    title: Command architecture — factoring construction, transport, and reply
    author: ai:glm
  - id: todo-addendum
    resource: .test-agent/todo.md
    title: Control-mode coverage + addendum
    author: ai:glm
  - id: src-grounding
    title: Verified against the source: control_mode/{command,typed,mod,session}.rs, commands/{mod,tmux,tmux_command}.rs, commands/windows_and_panes/{split_window,list_panes}.rs, variables/pane/{pane,panes_ctl}.rs, formats/formats_output.rs, target/{mod,target_pane}.rs, Cargo.toml
---

# Command architecture — a second look

A second voice in the design wave, reacting to
[`proposal.glm.md`](/.design/command/proposal.glm.md). The glm proposal
correctly identifies the disease and the broad shape of the cure; this
review argues three things, then proposes a different first move.

**Provenance legend** (carried over for consistency):

- `[src]` — claim verified against tmux-interface source (`file:line` given).
- `[live]` — claim verified against live tmux.
- `[assistant-inferred]` — projection/opinion, not a verified fact.

The factual observations in §1 are `[src]`. The framing, pushback, and
proposed slice in §2–§4 are `[assistant-inferred]`.

---

## 0. What I agree with, up front

Before pushback, an honest ledger of where glm is right so the rest of
this is read as refinement, not rejection:

- **The disease framing is correct.** Three layers (`commands/`,
  `variables/`, `control_mode::typed`) each reify "a tmux command + a
  reply" and hard-code all three concerns (construction, transport,
  reply) into one type. `[src control_mode/mod.rs:41-44]`
  documents this as a known symptom — `typed::*` cannot be re-exported
  because names collide with both `variables::*` and `commands::*`.
- **The leverage is real.** 297 files carry the `// auto-generated file`
  header but `scripts/man_tmux/` only contains shell harvesters
  (`build_all.sh`, `generate_manpages.sh`, `grep_options.sh`,
  `grep_variables.sh`, `versions.var`) — no `build.rs`, no `xtask`, no
  Rust generator. Hand-maintained code wearing a generator's clothes.
  `[src commands/windows_and_panes/split_window.rs:1, scripts/man_tmux/]`
- **The `target::` orphan is real and tragic.** `TargetPane`/
  `TargetWindow`/`TargetSession` enums with token/index/id/name variants
  and `Display` impls exist
  `[src target/target_pane.rs:73-124, target/mod.rs:30-36]` but
  `commands/` uses them **zero times** — 104 hand-written
  `pub fn target_*` setters in 5 different names (target_window 32,
  target_pane 30, target_session 25, target_client 16, plus one
  unprefixed `target` at `list_panes.rs:89`). The fix is already in
  the crate, just not wired. `[src commands/windows_and_panes/list_panes.rs:89, commands/tmux.rs]`
- **bon is a good fit for Layer C and for the unified construction layer.**
  Confirmed: zero builder-crate deps in `Cargo.toml`. `bon` survives
  `#[cfg]` (cfg runs before macro expansion), so version-gated fields
  just work. Layer C has no version gating by design (latest-tmux-only
  is the deliberate choice), so it's the cleanest target.
- **The "integrated" model is the right ergonomic default.** `session.execute(X) -> Reply` is the API users want. The factored form (pick spec × transport × parser) is verbose enough to be a footgun.
- **The four `Path A → B → C → D` ordering is sensible.** Reversible
  first, irreversible last.

Where the glm proposal is correct, do not re-litigate. The rest of
this review assumes all of the above and pushes on what's missing or
misweighted.

---

## 1. Three refinements the proposal under-describes

### 1.1 The duplication count is higher than the proposal says

The proposal says "the duplicate `ListPanes`/`Pane` vanish" as if there
were two of each. Verified `[src]`:

| name | where | shape |
|---|---|---|
| `ListPanes` (struct) | `commands::windows_and_panes::list_panes::ListPanes` `[src:32]` | 5 flags, version-gated, `pub` fields, `build() -> TmuxCommand` |
| `ListPanes` (struct) | `control_mode::typed::ListPanes` `[src control_mode/typed.rs:64]` | 1 flag, latest-tmux-only, private fields, `impl Command`, `Reply = Vec<Pane>` |
| `Pane` (struct) | `variables::pane::pane::Pane` `[src variables/pane/pane.rs:23]` | 35 fields, all-`Option`, separate `FromStr` |
| `Pane` (struct) | `control_mode::typed::Pane` `[src control_mode/typed.rs:51]` | 6 fields, mixed `String`/`Option<u32>`, derived by parser |

**Two `Pane` types. Two `ListPanes` types.** Plus the *parse* logic for
Layer B's `Pane` is spread across three files (`pane.rs::from_str`,
`panes_ctl.rs::get_all_ext`, and the entire
`formats/formats_output.rs`), all in lock-step on the same 35 fields.

The count matters because it tells you how many call sites a merge
has to keep working. The name collision is at the type level (one
`ListPanes`, one `Pane` at the crate root); the merge has to *also*
collapse the parse duplication, not just the type.

### 1.2 Format-string construction is a fourth duplication axis the proposal misses

The glm frame is **construction × transport × reply**. I'd add a fourth:
**format-string construction** (the assembly of `#{...}` queries and the
mirror `format.pane_X(&mut pane.X)` parse side).

Walk it through:

- **Layer B's `PanesCtl::get_all_ext`** explicitly builds a format string
  by calling 30+ `format.pane_X(&mut pane.X)` methods in sequence
  `[src variables/pane/panes_ctl.rs:55-122]`. The output is a
  `#{...}...` string, which it hands to `ListPanes::new().format(...)`.
- **Layer B's `Pane::from_str`** then *re-declares* the same 30+ field
  set via the *parser* side: another 30+ `format.pane_X(&mut pane.X)`
  calls, but this time storing into a fresh `Pane`
  `[src variables/pane/pane.rs:136-203]`.
- **Layer C's `ListPanes::render`** bakes the format into a `const`
  string of `#{q:...}` references
  `[src control_mode/typed.rs:70-71]`. The focus differs (Layer C
  queries 6 fields; Layer B queries 30+), but the *shape* is the same
  data structure: a list of field names.

So there is a **third copy of "which fields are on a Pane"** lurking
behind the two `Pane` structs and the two `ListPanes`: the field
list lives in (a) the `formats_output.rs` 1374-line `pane_X` method
catalogue, (b) the `PanesCtl` `format.pane_X(...)` call sequence, and
(c) the `Pane::from_str` `format.pane_X(&mut pane.X)` call sequence.

A "merge the layers" plan that doesn't also collapse this axis leaves
the bulk of the maintenance cost in place. The honest full-fat
`variables::Pane` is ~35 cfg-gated pairs *three* times over. A macro
that takes the field list once and emits all three is the move.

### 1.3 The `Command` trait in the current code is already the proposal's "integrated" model

The proposal says:

> **ONE construction layer** — cleaned-up `commands::` structs ...
> Those structs **implement the `Command` trait** (render + reply) ...
> [§3.2]

But the `Command` trait as it exists today
`[src control_mode/command.rs:21-33]` is **narrower than that**: it
has *no construction concern at all*. Its three methods are
`render(&self)`, `push_body_line(&mut self, line: &str)`, and
`finish(self) -> Reply`. Construction is just the struct's fields and
their setters; the trait is the *transport-and-reply seam* (a
streaming `BodySink` that emits parsed replies, in concert with the
parser's `BodySink` impl).

So the proposal is *re-discovering* the architecture `control_mode::typed::*` already has, in a different vocabulary. The "integrated model" the proposal recommends for `cmd::*` is, by the proposal's own
description, **what `control_mode::typed::ListPanes` is right now**.

The right frame is therefore narrower than "build an integrated model":
**extend the existing integrated model** to cover the `commands::*`
structs. The shape is not novel; the unification is.

That sounds like a small distinction, but it changes the load-bearing
slice. The proposal's Path A step 3 says "make `commands::ListPanes`
implement the `Command` trait" — this is the right *direction*, but
it is **the last 20% of the work**, not the first 80%. The first 80%
is "make `commands::ListPanes` look like `control_mode::typed::ListPanes`
in its construction idiom (private fields, bon, `target::`) and prove
the same struct can be both `build() -> TmuxCommand` and
`impl Command`."

---

## 2. Three pushbacks on the proposal

### 2.1 The "generator is the biggest leverage" framing overstates

The proposal says `[§4.2]`:

> If you are going to touch 91 structs anyway, **write the generator
> the headers already claim exists** — emitting the structs from
> tmux's source/man-page. That is far higher leverage than hand-applying bon to each file.

This is half-right. A generator that emits the *current* triple of
struct + setters + `build()` is **maintenance relocation, not
maintenance reduction** — the file count drops, the failure modes
shift, but the volume of code to keep right stays about the same. The
real leverage is **changing the shape of the struct** so that the
generator emits less code in the first place. With private fields +
bon + `target::` collapsed, the generator is shorter than the current
hand-written code. But the value of the generator is then *consistency
enforcement* and *automated refresh against new tmux versions*, not
"the same volume of code in a different file."

That makes the generator **the second wave**, not the first. The first
wave is: prove the new shape works on one command end-to-end, so the
generator emits into a known-good idiom.

### 2.2 The "the integrated model is *one* call" hides a real cost

The proposal frames the integrated model as essentially free:

> Concretely: ONE construction layer ... Those structs implement the
> `Command` trait, reusing ONE set of reply types. Subprocess stays
> available via `build() -> TmuxCommand` for raw-argv callers.

`[src]` evidence that this is not free:

- The `Command` trait requires the struct to **own its parser state**
  (`push_body_line` is `&mut self`, accumulating rows into a `Vec<Pane>`
  field). For Layer C this is fine: 6 fields, no cost. For Layer A
  *with bon-derived private fields* plus a `Vec<Pane>`, you have a
  struct that serves two masters — the `build()` path treats the
  `Vec<Pane>` as garbage, the `Command` path treats the `Option<...>`
  flag fields as setup. The two paths are mutually exclusive at
  runtime (you either `build()` *or* `execute()`), but the type
  carries both states.

- `#[derive(bon::Builder)]` and `impl Command` together require
  bon's `#[derive(bon::Builder)]` to be compatible with the trait's
  `&mut self` mutator pattern. **This needs to be validated, not
  assumed.** bon's `Builder` derive produces a setter-builder; the
  produced `*Builder` and the produced *original* struct are
  different types. The natural mapping is
  `impl Command for ListPanes` on the **built** struct (i.e. *after*
  the builder has produced it), with the bon setters in place of the
  hand-written ones. That is a 1:1 swap of construction code; the
  trait impl is unchanged. Plausible — but the proposal does not
  show it works, and bon's documentation changes.

- The `build() -> TmuxCommand` and the `Command::render() -> String`
  both emit a tmux command line. Two ways to serialize the same
  struct. If they diverge, the user gets bugs where "I built this
  and got X, but my old subprocess code expects Y." The integrated
  model has *one* state and *two* output projections; either
  `TmuxCommand` is computed from the same fields as `render`, or you
  have a *de facto* duplication dressed as a single struct. The
  fix: `render()` delegates to `build()` and discards the byte form,
  or vice versa. The proposal should name this rule, not just
  acknowledge "build() is for raw-argv callers."

None of this is a deal-breaker. It is a *cost* the proposal does not
price in, and the slice needs to prove this works before it gets
scaled.

### 2.3 The "Path A slice" undershoots what the slice should prove

Path A as written `[proposal.glm.md §5.0]` has four steps in the
slice:

> 1. Wire `target::` into one `target()` setter; collapse that command's `-t`.
> 2. Extract `reply::Pane` as a transport-agnostic `FromLines` (full-fat + focused variants).
> 3. Make `commands::ListPanes` implement the `Command` trait using `reply::Pane`.
> 4. Run the *same* `ListPanes` through both `exec::subprocess` and `exec::control`; delete the Layer-C duplicate `ListPanes`.

I would re-order and reframe: the load-bearing test is **step 4** —
can a `commands::ListPanes` (cleaned up, with `target::` and bon) be
*the same struct* the `ControlSession::execute` runs, with
`build() -> TmuxCommand` and `impl Command` coexisting on one type,
and **then** is the Layer-C `typed::ListPanes` deleted as the
redundant duplicate it would be?

If the answer is yes, the proposal's "Layer C has 15 typed commands
that re-implement Layer A" problem **collapses by re-use, not by
re-write.** You don't have to *re-implement* Layer C onto Layer A's
structs; you just have to make Layer A's struct look like Layer C's
struct idiom (private fields, `Command` impl, no `pub` fields), and
then `ListPanes` is one type. Path A as written does steps 1-3 in a
sequence where each step is independent; the *real* test is the
deletion of the duplicate, and that requires the integrated struct to
actually carry the reply parser.

The slice I'd actually run, in order:

1. Pick one command (ListPanes is fine; a 5-flag command is the
   right size for a proof). Convert its struct to private fields +
   `target::` for the `-t` flag + `impl Command` carrying a `Vec<Pane>`
   parser. Subprocess path remains via `build()`. **One struct, two
   output projections, one reply type.**
2. Wire `PanesCtl` (or a new wrapper) to call
   `session.execute(list_panes)` and assemble the same
   `variables::Pane` shape (or a derived `FullPane` from the focused
   `typed::Pane`). This proves the "two Pane types" cost is tractable
   via a *derivation* (full-fat = focused + extra fields), not via
   "pick one."
3. Delete `control_mode::typed::ListPanes`. Run the existing tests on
   the unified struct. If green, the load-bearing claim is proven.
4. bon on Layer C *only* (ShowOptions, ListKeys, etc.) — a
   parallel, low-risk proof of the idiom on the unchanged-Layer-C
   commands, *not* on the unified struct. bon wins on Layer C
   independent of the layer-merge.

Codegen, `-P` mutations, full layer merge of all 91 structs, etc., all
defer until the slice above passes.

---

## 3. The biggest miss: Layer B's triple-duplicated field list

This is what I would add to the proposal. It is not in `proposal.glm.md`
at all.

The "3 Pane types / 2 ListPanes" is the visible duplication. The
invisible one is that `variables::Pane` is, in source terms, a
**hand-maintained 1:1 map between field names and three code sites**:

- The `pane_X(&mut self, v: &mut Option<T>) -> &mut Self` catalogue
  in `formats/formats_output.rs` (1374 lines total, of which the
  Pane section is ~250 lines) — each field has an `Option<...>` slot.
- The `format.pane_X(&mut pane.X)` call sequence in
  `variables/pane/pane.rs::from_str` (lines 136-203, ~35 calls, each
  guarded by `#[cfg(...)]`).
- The same `format.pane_X(&mut pane.X)` call sequence in
  `variables/pane/panes_ctl.rs::get_all_ext` (lines 55-122, ~30 calls,
  same `#[cfg(...)]` guards).

The field list is declared **three times**, with hand-kept alignment
across the three. The cost of a 36th field is "add it to `Pane`,
`formats_output.rs`, `pane.rs::from_str`, and `panes_ctl.rs::get_all_ext`
— and the cfg guard must match in all three." This is the same
"4× duplication per flag" the proposal calls out for `commands/`, but
applied to the *reply* side, and not at all in the proposal's frame.

A macro that takes `pane_fields!` once and emits:

1. The `format.pane_X(&mut Option<T>)` builder method.
2. The `Pane { field: Option<T> }` struct field.
3. The `format.pane_X(&mut pane.field)` line in `from_str` (with the
   cfg guard).
4. The same line in `PanesCtl::get_all_ext` (with the same cfg guard).

— collapses all four into one source. The 4× duplication becomes 1×.

This is in some sense *more* leverage than the `commands/` cleanup
the proposal focuses on, because:

- It is **smaller scope** (one struct, one macro, four emission
  sites — versus 91 structs).
- It is **fully reversible** (the macro can be expanded; the result
  is the current code).
- It kills a **real active bug** `[src formats/formats_output.rs:43]`
  — `format.variables[i]` is a raw index without bounds check, and
  the test failures in `.test-agent/todo.md:101` are exactly this
  index-out-of-range when the split count doesn't equal variables
  length. The macro-generated form can statically enforce "fields in
  `from_str` ⊆ fields in `format`," which would have prevented the
  bug at the type level.

I would put this *before* the construction-layer rewrite in the
suggested step order. The reasoning: the proposal is right that the
*visible* duplication (Pane/ListPanes) is the disease, but the
*highest-signal* bug, the *smallest* scope, and the *most reversible*
move is collapsing the field-list duplication on Layer B. The
construction-layer rewrite is bigger, slower to land, and orthogonal.

---

## 4. Other pushbacks, briefly

### 4.1 The "are mutations in scope for typed?" question gets punted, but it shouldn't

The proposal's Path A and integrated-model framing both assume
"the integrated model is one struct, one reply type, one command." The
todo addendum (`.test-agent/todo.md:38-51`) surfaces the actual
real-user question: `split-window -P -F '#{pane_id}'` / `new-window`
/ `new-session` / `break-pane` are *mutations* that return useful
data (the new id), and today users `RawCommand` + hand-parse. The
proposal §3.3 gestures at this:

> a create-command-that-reports is a **distinct typed command**
> (always `-P`, `Reply = String`)

That is the right answer; it should be in the proposal's target
shape, not buried in §3.3. Without this, "one construction layer" has
a hole: the `commands::SplitWindow` struct has `print: bool` as a flag,
but no `Reply` because `build()` returns bytes; if you want the typed
reply, you need a *different* struct (`SplitWindowReported`?) that
forces `-P` and uses `-F` to capture the id. This is fine, but it
doubles the struct count for every mutation that wants a typed reply.
The proposal should name this and pick a convention.

### 4.2 The `target::` collapse has a constraint the proposal doesn't name

`target::` is a `Display` impl on a Rust enum, but the *flag* it goes
on varies by command: `-t target-pane` (split-window), `-t target-window`
(new-window), `-t target-session` (kill-session), `-t target-client`
(list-clients), `-t target` (list-panes), and `-s` (the session
selector, NOT a target). Collapsing to "one `target()` setter" works
if the type parameter is `Into<TargetRef>` where `TargetRef` is the
*flag-appropriate* type. The current `target::` types are
`TargetPane`/`TargetWindow`/`TargetSession`/`TargetClient`, each with
its own `Display`, and the flag is implied by the type. So:

- `split_window.target(tp: TargetPane)` → `-t tp`
- `kill_session.target(ts: TargetSession)` → `-t ts`
- `list_panes.target(tp: TargetPane)` → `-t tp`

The unification is real but it's a generic-by-target-type, not a
single-name. The proposal says "one `target()`" without naming this;
the slice needs to be clear that the method *is* one name on the
user's side but the *type* the method takes disambiguates which `-t`
flag is rendered. The `list_panes.rs:89` `target` setter is already
the right shape (single name, takes the type), but it's the only one.

### 4.3 bon is not a clean win on Layer A's `build()` bodies

The proposal is honest that bon doesn't help the version-branched
`build()` body in `split_window.rs:322-338`. I'd push further: the
`build()` bodies are *the* hand-maintained core, and bon is a
construction-side sugar. A more honest framing:

- bon is a **30-40%** LoC cut on Layer C and on Layer A's
  *declarative* parts (struct fields, flag setters, option setters).
- The `build()` bodies, with their per-version dispatch, are
  **untouched** by bon.
- The `build()` body of `split_window` is ~30 lines of
  `if/else`/`match` for `-l`/`-p`/`-t` rendering. A generator that
  ingests the argspec (`"AgF:Hpqst:vw"`) plus a `[[[version, flag,
  kind]]]` matrix could emit this body mechanically. bon cannot.

So: bon is a 30-40% LoC cut and feels nice; a generator is the
*only* way to cut the 4× per-flag duplication including the build
body. The proposal's ranking is correct on direction but undersells
how much bon leaves on the table.

### 4.4 The `Field → Display` formatting belongs in the type, not the call site

Looking at `split_window.rs:323-337` for the `-l`/`-p` rendering
across tmux versions:

```rust
#[cfg(feature = "tmux_0_8")]
if let Some(size) = &self.size {
    #[cfg(all(feature = "tmux_0_8", not(feature = "tmux_3_1")))]
    match size {
        PaneSize::Size(size) => {
            cmd.push_option(L_LOWERCASE_KEY, Cow::Owned(size.to_string()))
        }
        PaneSize::Percentage(size) => {
            cmd.push_option(L_LOWERCASE_KEY, Cow::Owned(format!("{}%", size)))
        }
    };
    #[cfg(feature = "tmux_3_1")]
    match size {
        PaneSize::Size(size) => cmd.push_option(L_LOWERCASE_KEY, size.to_string()),
        PaneSize::Percentage(size) => cmd.push_option(P_LOWERCASE_KEY, size.to_string()),
    };
}
```

This is the irreducible hand-maintained core. The proposal correctly
identifies it but doesn't name a pattern for it. The pattern is: a
**versioned `Display` impl** on `PaneSize` (or a wrapper). The
*struct* holds the value; the *render* knows the version. A
`render_size(&self, cmd: &mut TmuxCommand)` method on `SplitWindow`
(or a free function) that is itself version-gated is one level of
indirection cleaner than the inline cfg-tree, because:

- The type is named; you can `cargo doc` it.
- The function can be tested with a single `cfg` set per call, not a
  4-arm `cfg` lattice in the body.
- A generator can emit `render_size(cmd)` because it's a single
  function declaration, not an inline expression.

This pattern probably generalizes to other version-branched renderings
(most obviously `-t` → `target::Display`, but also `precentage` →
`-l size | -p percentage` style unions). Naming it as a
*versioned-render seam* in the proposal would make the
"bon + generator" pairing less hand-wavy.

### 4.5 The `variables::Pane` type is too big to be the focused reply

Layer C's `Pane` has 6 fields, all populated, no `Option`. Layer B's
`Pane` has 35 fields, all `Option<T>`, never all populated. The
**focused** reply is the right shape for the *common case*; the
**full-fat** reply is the right shape for the *diagnostic / dump /
`tmux info`* case. They are different products for different jobs.

The proposal hints at a derivation: "Could the full-fat model be
*derived from* the focused one + a field list? `[probe-needed]`" I'd
upgrade this from probe to a concrete observation: a focused `Pane` is
a subset of the full-fat `Pane`'s fields, parsed by a subset of the
`#{q:...}` references. A `FullPane` *is* a focused `Pane` plus a
`Vec<(field_name, value)>` for the rest. This is the right shape
because:

- It does not force the common-case caller to materialize 35
  `Option<...>`s.
- It does not force the diagnostic caller to give up the structured
  view.
- It does not require "pick one" — both can be the same struct
  viewed at different depths.

The current `variables::PanesCtl` is closer to the right idea than
the proposal gives it credit for: it's the *full-fat* query, and the
right move is to keep that as the *depth* axis, not as a separate
type axis. Merge the *transport*, not the *type*.

---

## 5. A different suggested step order

The proposal's §6 step order is good. I'd add one move to the front
and reshuffle:

1. **Macro-collapse the Layer B field list.** A `pane_fields!` macro
   (or equivalent) takes the field list once and emits the four code
   sites. Smallest scope, fully reversible, kills the active
   `formats_output.rs:43` bounds-check bug at the type level.
2. **PanesCtl collapse into typed::ListPanes + `ControlSession::execute`.**
   Replace the 30+ `format.pane_X` calls in `PanesCtl::get_all_ext`
   with a single `session.execute(typed::ListPanes::new())`. *This
   makes Layer B a consumer of Layer C, not a parallel world.* The
   full-fat `variables::Pane` is a separate type (or a
   `FullPane(FocusedPane, &[(name, value)])`) but the *parsing* is
   not duplicated.
3. **Wire `target::` into one command's `-t` setter.** Pick
   `split_window` for the size of the test, but the setter is the
   one. Pure construction cleanup. Reversible.
4. **Adopt bon on Layer C only.** Lowest-risk proof of the idiom
   on the unchanged-Layer-C commands. Informs whether bon is right
   for the construction layer when that work comes.
5. **Convert one command's struct to `impl Command`.** Pick the
   same command from step 3. Prove one struct serves both
   `build() -> TmuxCommand` and `session.execute(struct) -> Reply`.
   Delete the Layer-C duplicate. This is the load-bearing claim.
6. **Decide codegen vs hand-extend, based on how step 5 felt.** If
   the struct idiom is clean and the 4× per-flag duplication is
   bearable, hand-extend to all 91. If not, write the generator
   that emits into the proven shape.
7. **Resolve the `-P` mutation question.** Name a convention
   (`SplitWindowWithId` as a distinct typed command, or
   `SplitWindow::with_id_report()` as a builder method that swaps
   the reply type), and add the four high-value
   `-P` mutations (split-window, new-window, new-session,
   break-pane) with typed replies.

The proposal's step 5 ("Decide generator") moves to my step 6; the
proposal's step 2 ("bon on Layer C") moves to my step 4 and stays a
parallel experiment. The proposal's step 1 ("target:: wiring")
moves to my step 3 but on the *same* command as step 5, so the
load-bearing proof of step 5 also exercises step 3.

I am not in favor of the proposal's step 1 ("Wire `target::` into
one `target()` setter; collapse that command's `-t`") as a
standalone first move. The reason: the `-t` collapse is *easy* and
*low-signal*. It improves the surface of one command but tells you
nothing about the integrated model. Doing it first is
"scaffolding before the experiment," and you risk hitting the
integrated-model problem *after* the scaffold is in. The
load-bearing experiment is the one in my step 5; the scaffolding
belongs next to it, not before it.

---

## 6. What I am uncertain about

Honest list of `[probe-needed]` for this review:

- **Can bon's `Builder` derive co-exist with `impl Command`'s
  `&mut self` methods on the same struct?** I believe yes (bon
  produces a builder; the built struct is a regular struct), but
  this needs validation. If bon's output is a *separate* type, the
  ergonomic story changes: users would build via
  `ListPanes::builder().target(...).build()` and the
  *result* is what implements `Command`. Plausible; not proven.
- **Does the Layer B `PanesCtl` actually have a real user base, or
  is it legacy?** The proposal treats it as a current concern; if
  most users are on Layer A or Layer C, the "Layer B as consumer of
  Layer C" move is a refactor for refactor's sake. The todo addendum
  suggests Layer B is alive but unmeasured.
- **Is the focused/full-fat split real for users, or is it just
  the shape of the data?** A "give me everything" path that
  returns `FullPane(FocusedPane, &[(String, String)])` may be
  overkill if no user wants the in-between. The
  "tmux info"-style diagnostic use case is real, but maybe the
  answer is "one type, no `Option`" (every field a `String`, parse
  failures empty), not "two types."
- **The `formats_output.rs:43` index-out-of-bounds** — is it a
  *real* footgun or a test-fixture-only issue? The todo says it
  panics on `cargo test --tests`; the proposed macro would prevent
  it, but if the practical workaround is "the test fixture
  matches," the macro is over-engineering.

---

## 7. Suggested next artifact

The next design step is **not** more architecture. It is the slice.

Specifically: a small `proposal3.slice.md` that walks through
`PanesCtl::get_all_ext` (137 lines today) collapsing into
`session.execute(typed::ListPanes::new())` (≈ 6 lines), with a
concrete diff that the reviewer can comment on. The slice answers:
"can Layer B be a consumer of Layer C?" If yes, the disease is
already half-cured by existing code; the proposal becomes
"merge Layer A into the integrated model that already exists."

If no — if the focused `typed::Pane` cannot produce the full-fat
`variables::Pane` without losing fields or structure — then the
proposal's frame is right: Layer C and Layer B are parallel
products, not a layered pair, and the architectural call is
different.

Either way, the slice is the load-bearing experiment. Everything
in the proposal (and this review) is scaffolding around deciding
which way the slice lands.

---

## 8. References (my own)

Source grounding used in this review:

- Layer map: `commands/mod.rs:171, 190-219`, `commands/tmux_command.rs:17,281,323,505`, `commands/tmux.rs:484,495,506`, `commands/tmux.rs:14-23, 76-120`
- Layer A example: `commands/windows_and_panes/split_window.rs:1, 32-134, 136-252, 255-371`; `commands/windows_and_panes/list_panes.rs:1, 31-52, 54-92, 95-131`
- Layer C trait: `control_mode/command.rs:21-33, 50-79`
- Layer C impl: `control_mode/typed.rs:51-60, 64-92, 162-188, 197-269, 285-411, 422-500, 507-545`; `control_mode/typed.rs:517` (ShowOptions `-F` claim, see also the `probe-needed` in todo.md:60-74)
- Layer C transport: `control_mode/session.rs:354-384`
- The intentional non-re-export: `control_mode/mod.rs:41-44`
- Layer B (full-fat): `variables/pane/pane.rs:23, 128-208`
- Layer B (controller): `variables/pane/panes_ctl.rs:7, 13, 24-136` — the second format-string construction
- Layer B (parse): `variables/pane/panes_ctl.rs:55-122` vs `variables/pane/pane.rs:136-203` — the third
- The active bug: `formats/formats_output.rs:42-44` (no bounds check on `format.variables[i]`)
- Layer B parse engine: `formats/formats_output.rs:40-45`, the 1374-line `pane_X(&mut self, v: &mut Option<T>)` catalogue
- Orphaned typed targets: `target/mod.rs:30-36`, `target/target_pane.rs:5-104, 73-124`
- The `-t` explosion: 104 methods / 5 names; unprefixed `target` at `commands/windows_and_panes/list_panes.rs:89`
- Deps (no builder crate): `Cargo.toml:111-121`

Sibling artifacts:
- `proposal.glm.md` (this is the second review)
- `.test-agent/todo.md` (control-mode coverage + addendum; surfaced the active `formats_output.rs:43` bug and the `-P` mutation question)
- `.design/parser-libraries/` (prior parser-library swap decision)
