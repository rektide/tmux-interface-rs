---
type: ADR
title: Parser libraries for control-mode command/notification parsing
description: Should control_mode adopt a parser-combinator/grammar library? Options, honest value, recommendation.
status: stable
generated: { by: opencode, at: 2026-07-28 }
verified: { by: human:rektide, at: 2026-07-28 }
stale_after: 2027-01-28
---

# Parser libraries for `control_mode`

## The actual parsing surface today

After the typed-command + refactor work, control_mode has ~5 distinct parsing
shapes, totalling roughly 200 lines of hand-rolled parsing:

| shape | where | code shape | failure semantics |
|---|---|---|---|
| notification dispatch | `parser.rs::parse_notification` | `match` on leading `%token` + per-arm `split_once`/`split` | skip malformed line |
| octal output decode | `output.rs::decode_octal` | byte loop with `\nnn` escape handling | preserve unrecognized bytes |
| block framing | `parser.rs::Parser::pump_*` | tiny 2-state machine (`in_block`) | block never closes → reply never resolves |
| shlex rows | `typed.rs` (4 commands) + `fields.rs` | `shlex::split` + `opt_parse`/`flag` | skip malformed line |
| tab rows | `typed.rs` (ListClients) | `split('\t')` + `opt_parse`/`flag` | skip malformed line |
| single-buffer | `typed.rs` (DisplayMessage/CapturePane) | `body.push` + `join('\n')` | n/a |
| shlex name/value | `typed.rs` (ShowOptions) | `shlex::split`, f0=name, rest=value | skip malformed line |
| prefix-strip rows | `typed.rs` (ListKeys) | `strip_prefix` + `split_once(whitespace)` chain | skip non-matching line |

We already use two domain micro-libraries that are the *right* abstraction
boundaries: **`shlex`** for shell quoting/unquoting and **`bitflags`** for the
interest mask. The question is whether a *general* parser library would earn
its keep on top of those.

## Candidate libraries

### nom
The classic Rust parser combinator. Mature, huge ecosystem, works on `&[u8]`
and `&str`, no_std, zero-alloc possible. Macro-heavy (`tag!`, `delimited!`,
`alt!` …). Good for state machines and tokenization.

- **Pros:** battle-tested, tons of examples, zero deps, fast.
- **Cons:** macro noise, the `IResult`/`Err` system is awkward for the lenient
  "skip this line" semantics we want, version-gating combinators with `#[cfg]`
  is uglier than `#[cfg]`-gated match arms.

### winnow
Modern fork/successor of nom, led by the same maintainer. Fewer macros, better
error recovery, faster compiles, cleaner ergonomics. Increasingly the
recommended choice for new projects in 2024–2026.

- **Pros:** nom's strengths with better DX, active development, real error
  recovery, faster compiles.
- **Cons:** smaller doc/example base than nom (growing), API still settling.

### chumsky
Zero-boilerplate combinator with excellent error recovery, designed for
user-facing parsers (compilers, languages).

- **Pros:** beautiful errors, expressive.
- **Cons:** heavier (compile + sometimes runtime), overkill for line dispatch.

### pest
PEG-grammar-based: declarative `.pest` file, pest generates the parser.

- **Pros:** grammar is separate and readable; good for stable formats.
- **Cons:** separate grammar file, harder to do the "dispatch to one of 20
  handlers" pattern, awkward with tmux-version `#[cfg]` gating.

### logos
Fast *lexer* (tokenizer) generator via derive. Only solves lexing, not parsing.

- **Pros:** extremely fast tokens.
- **Cons:** we already have shlex for tokenizing most commands; logos only
  earns its keep when you have a large stable token set and need speed.

### lalrpop / tree-sitter
Full grammar parser generators. Massive overkill for line-oriented control mode.

## Where each shape would/wouldn't benefit

**Would benefit (marginally):**
- *Notification dispatch (~80 lines):* a combinator would make the line grammar
  declarative and give structured errors instead of silent skips. But the
  current `match` on `%token` with per-arm field splits is already readable, and
  the per-notification `#[cfg(feature = "tmux_X_X")]` gating is *more natural*
  on match arms than on combinatorially-built parsers.
- *ListKeys prefix-strip (~10 lines):* a 4-combinator sequence
  (`tag("bind-key") >> ws >> tag("-T") >> ws >> ident >> ws >> ident >> rest`)
  would be clearer than the hand-rolled strip chain. It's the most "brittle"
  hand-rolled piece.

**Would NOT benefit:**
- *Block framing:* a state machine, not a grammar.
- *Octal decode:* a byte loop.
- *shlex/tab rows:* `shlex::split` + index is already minimal; a combinator
  adds nothing over `fields::opt_parse`/`flag`.
- *single-buffer / name-value:* too small to abstract.

## Honest cost/benefit

**Cost of adopting (say) winnow:**
- New non-optional dep of `control_mode` (small, ~compiles fast, but breaks the
  current "only `shlex` + `bitflags`" leanness).
- Two parsing styles coexist unless we migrate everything — churn for little
  gain on the row/simple shapes.
- Version-gating (`tmux_X_X` features) becomes awkward: combinators are built
  at compile time, so `#[cfg]`-gating individual parser branches fights the
  library's composition model.
- Error semantics mismatch: we want "skip malformed line and keep the session
  alive"; combinators want to bubble `Err`. We'd spend code fighting the lib.

**Benefit:** ~80 lines of notification parsing becomes declarative, and the
ListKeys grammar becomes explicit. That's it — maybe 90 lines made slightly
nicer, against a new dependency and a style split.

## Opinion

**Don't adopt a general parser library for the current control-mode surface.**
The parsing is small (≈200 lines), mostly not grammar-shaped, and the lenient
failure semantics fit a streaming protocol where one bad line must not kill the
session. The recent `fields` extraction was the right move — keep mining
repetition into small domain helpers rather than reaching for a framework.

The two existing micro-libraries (`shlex`, `bitflags`) sit at the *right*
abstraction boundary. A general combinator is a bigger commitment for little
payoff here.

**Where to reconsider:**
1. **Layout-tree parsing** (`variables/layout/layout_cell.rs`): that's a
   *recursive* grammar with brackets and nesting — exactly what combinators
   are built for. If control mode ever needs to parse `#{window_layout}` /
   layout-cell trees, **winnow** there would be a clear, non-premature win.
   That's the `variables` layer, not control mode.
2. If the notification set doubles and the `match` becomes unwieldy.
3. If we want structured parse-error reporting (an enum of
   `MalformedNotification { line, token }` etc.) — though that's orthogonal to
   the engine and better than swapping it.

**If forced to pick one for the future: winnow.** It's nom's successor, cleaner,
faster to compile, and the maintainers recommend it for new code. nom would be
the conservative second choice for its doc/ecosystem depth.

## Bottom line

The right next investment in parsing is **structured error reporting** (make
silent skips observable via `tracing::warn!` with the offending line + a typed
`ParseError`), not a new engine. The parsing surface here does not justify the
dependency or the style split.

---

# Addendum: what full-throated winnow adoption would actually look like

Raised in review: the recommendation above scoped winnow out for *line
parsing*, which is right — but "DIY parsing is ill" is also right, and the two
feel contradictory. They aren't, once you separate the two layers parsing
happens at. This addendum sketches a full-throated (but not unreasonable)
adoption so the decision is concrete rather than vibes-based.

## The reframe: framing layer vs grammar layer

Control-mode parsing actually lives at two very different granularities, and
the failure-domain argument only applies to one of them:

| layer | what it does | failure semantics | winnow fit |
|---|---|---|---|
| **framing** | turn tmux's byte stream into lines, dispatch each line by leading `%token`, split rows into fields | **must stay lenient** — one bad line must not kill the session; skip + log + carry on | **poor** (we'd fight the library's `Err` bubbling) |
| **grammar** | parse a *single known-structured value* out of one field: a layout tree, a format string, a style spec | a bad parse here is a **localized field error** — fall back to "keep the raw string" and the session is fine | **excellent** (this is what combinators are for) |

The original recommendation held because it only looked at the framing layer.
Once you notice the grammar layer exists *inside* individual fields, the
calculus flips for those pieces: a strict, declarative, structured-error
parser is strictly better than hand-rolled recursion there, and the
"limited failure domain" property is preserved by catching the grammar's
errors at the field boundary and degrading to the raw string.

So: **keep the framing hand-rolled; adopt winnow for the grammars.** That is
the "full-throated but not unreasonable" position.

## Where winnow would genuinely win (concrete, with code refs)

### 1. Layout trees — `src/variables/layout/layout_cell.rs` (the headline case)

tmux layout strings are a recursive grammar:

```
<checksum>,<W>x<H>,<x>,<y>[ <cell>,<cell>,… ]   // TopBottom split
                | { <cell>,<cell>,… }            // LeftRight split
                | ,<pane-id>                      // leaf (WindowPane)
```

The current parser is a 186-line hand-rolled finite-state machine
(`LayoutFSMState`, 9 states) that recurses via `fsm(&mut self, chars, state)`
and — critically — **panics on parse errors in nested cells**:

```rust
// layout_cell.rs:142 and :160
state = child.fsm(chars, LayoutFSMState::X).unwrap();   // TODO: remove unwrap
```

A malformed layout string from a notification can take the whole process
down. That is the strongest possible signal that DIY is the wrong call here.
A winnow version is ~40 lines, recursive, panic-free, and gives a structured
error instead of `unwrap()`:

```rust
use winnow::{combinator::*, prelude::*, token::*};

fn layout_cell(input: &mut &str) -> PResult<LayoutCell> {
    // checksum,WxH,x,y then either a split group or a leaf id
    let _checksum = take_until(1.., ",").parse_next(input)?;
    let _ = ','.parse_next(input)?;
    let w = dec(input)?;
    'x'.parse_next(input)?;
    let h = dec(input)?;
    ','.parse_next(input)?;
    let x = dec(input)?;
    ','.parse_next(input)?;
    let y = dec(input)?;

    let kind = alt((
        '[' => LayoutType::TopBottom,
        '{' => LayoutType::LeftRight,
    ));
    // … split group recurses into layout_cell; leaf reads ',<id>'
}
```

This is the clearest, least-controversial win in the codebase. It is the
`variables` layer, not `control_mode`, but control-mode notifications carry
layout strings (`%layout-change @win <layout> …`), so it still lands on our
plate.

### 2. Format strings — `src/formats/`

tmux's format language (`#{session_name}`, `#{?cond,then,else}`,
`#{q:pane_id}`, `#{s/pat/rep/}`, `#{=20:pane_name}`, nested
`#{...#{...}...}`) is a real nested grammar. The `formats` module currently
only *builds* format strings (the giant `push(Variable::…)` builder); parsing
them back lives in `formats_output.rs` and is the place DIY would hurt as the
feature set grows (modifiers, conditionals, substitutions, nesting). A winnow
format-string parser would make the modifier/conditional/substitution
alphabet explicit and version-gate cleanly per tmux release.

### 3. Style specs — `src/styles/`

`default fg=red,bold,bg=terminal:10` is a small but real grammar (key=value
pairs, bare flags, ranges, `terminal:N` colour specs). `styles/` already has
typed structs (`Style`, `StyleList`, `Range`, `Align`, `Colour`); the parser
glue is where winnow would tidy things up. Smallest win of the three.

## What stays hand-rolled (and why that's correct)

- **`parser.rs` line dispatch + `pump_block_line`** — framing. Lenient
  skip-on-malformed is the whole job; a combinator's `Err` model is the wrong
  shape.
- **`output.rs::decode_octal`** — a byte loop, not a grammar.
- **`control_mode::typed` row parsers + `fields` helpers** — `shlex` + index
  is already minimal and the lenient field-count guard is a feature.
- **`ListKeys` prefix-strip** — borderline; could go either way, but it's 8
  lines and the failure domain is "skip the line," so leave it.

## Phased adoption (so it's not a big-bang rewrite)

1. **Layout trees.** Replace `layout_cell.rs::fsm` with a winnow parser. This
   alone removes the two `unwrap()` panics and is independently mergeable.
   Biggest single win, smallest blast radius.
2. **Format strings.** When (if) we add format-string *parsing* to back the
   builder in `formats.rs`, write it in winnow from day one rather than
   growing another FSM.
3. **Styles.** Opportunistic, when `styles` parsing gets touched for another
   reason.
4. **Framing layer: never.** Document the seam in the module docs so future
   contributors know where winnow is welcome and where it isn't.

Add `winnow` as a non-optional dep (it's small, compiles fast, no runtime for
non-grammar users of the crate) at step 1; the framing layer keeps using
`shlex` + `bitflags` + our own `fields` helpers.

## Honest verdict, revised

The original "don't adopt" was right for the framing layer and wrong as a
blanket statement. The corrected position:

- **Adopt winnow for the grammar layer**, starting with layout trees (which
  are currently a panic-on-malformed liability). The "limited failure domain"
  property survives because grammar parsers are called *per field* and their
  errors degrade to "keep the raw string" at the field boundary.
- **Don't touch the framing layer with winnow** — the lenient skip semantics
  are load-bearing and a combinator would fight them.
- "DIY parsing is ill" is correct *for grammars*. For line framing, DIY is
  the right tool because the job isn't a grammar, it's a fault-tolerant
  dispatcher.

The seam is **recursive/nested value grammars = winnow; flat line dispatch =
hand-rolled**. Hold that line and the codebase gets the grammar rigor without
the framing brittleness.
