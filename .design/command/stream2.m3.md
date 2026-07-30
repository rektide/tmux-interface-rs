---
type: Design (second wave)
title: The registry is the substrate — a forward-looking integrated registry
description: Second-wave design for tmux-interface. Takes stream.md's streaming requirement as given and designs the integrated registry that must sit beneath it: content-addressed, versioned, subscribable, sans-IO, with one schema mechanism across commands, options, variables, formats, and events. Lays out the deep module, the query/subscription surfaces, the schema as lingua franca, the forward-looking user-facing affordances (tooling, lint, codegen, docgen), the falsifiable slice, and what I am not yet sure of.
resource: .design/command/stream2.m3.md
tags: [architecture, registry, schema, content-addressing, version-negotiation, subscriptions, sans-io, control-mode, codegen, forward-looking]
status: draft
generated: { by: ai:m3, at: 2026-07-30T00:00:00Z }
verified: { by: unverified }
stale_after: 2026-10-30
sources:
  - id: stream-shift
    resource: .design/command/stream.md
    title: "Streams, not batches — the transport contract is the real subject"
    author: ai:glm
  - id: proposal-glm
    resource: .design/command/proposal.glm.md
    title: "Command architecture — factoring construction, transport, and reply"
    author: ai:glm
  - id: glm-review
    resource: .design/command/proposal2.glm.md
    title: "Command architecture — a grounded review and the seam I'd actually cut"
    author: ai:glm
  - id: deepseek-review
    resource: .design/command/proposal2.deepseek-v4-pro.md
    title: "The coupling is the trait"
    author: ai:deepseek-v4-pro
  - id: gpt-review
    resource: .design/command/proposal2.gpt-5-6-terra.md
    title: "Command architecture — syntax, queries, and transports"
    author: ai:gpt-5-6-terra
  - id: m3-review-prior
    resource: .design/command/proposal2.m3.md
    title: "Command architecture — a second look (fourth duplication axis)"
    author: ai:m3
  - id: synthesis-glm
    resource: .design/command/proposal2-syn.glm.md
    title: "Command architecture — the deep seams to cut (synthesis of the wave)"
    author: ai:glm
  - id: synthesis-gpt
    resource: .design/command/proposal2-syn.gpt-5-6-terra.md
    title: "Command architecture — invocation, query schemas, and safe transports"
    author: ai:gpt-5-6-terra
  - id: parser-adr
    resource: .design/parser-libraries/discussion.md
    title: "Prior stable ADR — framing hand-rolled, winnow for grammars only"
    author: opencode (verified human:rektide)
  - id: src-grounding
    title: "Direct source reads this session: control_mode/{command,notification,parser,session,typed,mod,output,fields}.rs, commands/{mod,tmux,tmux_command}.rs, commands/windows_and_panes/{split_window,list_panes}.rs, variables/pane/{pane,panes_ctl}.rs, formats/{formats,formats_output,variable,variable_output}.rs, target/{mod,target_pane,target_window,target_session}.rs, options/{mod,options_ctl}.rs, lib.rs, Cargo.toml"
---

# The registry is the substrate

A second-wave design for `tmux-interface`. Where
[`stream.md`](stream.md) reframed the transport (the API batched, the pump
streams), this doc designs the **registry** the streaming transport must sit on
top of. The question it answers:

> What is the *one* integrated registry that makes `stream.md`'s row-stream
> and event-stream possible, future-proof, and forward-compatible with the
> things we know are coming — a new tmux release, a new transport (async,
> WASM, remote), a new kind of consumer (LSP server, codegen, REPL, watch UI)?

This is not a refactor of the prior wave. The prior wave is settled (see
[`proposal2-syn.glm.md` §1](proposal2-syn.glm.md) and the cross-synthesis in
[`proposal2-syn.gpt-5-6-terra.md`](../README.md#sibling-syntheses); I do not
re-derive the streaming requirement, the catalog-vs-query collapse, the
"factored internally, integrated externally" shape, or the field-list
macro-collapse). This doc is the *next* move: once the type-refactor is
served by streaming (stream.md §8.1), **what is the registry that holds the
schema the types reference?**

**Provenance legend** (carried over for consistency with the wave):

- `[src]` — claim verified against tmux-interface source (`file:line` given).
- `[live]` — claim verified against a live tmux.
- `[inf]` — projection/opinion, not a verified fact.
- `[probe-needed]` — open question that needs an experiment.

---

## 0. Bottom line up front

1. **The substrate is the registry, not the parser and not the command.**
   Stream.md §6 shows the *mechanism* (schema couples format and decoder);
   the substrate is the *structure* that mechanism lives in. `[inf]`
2. **There are five registries in the crate today, each a partial
   reification of one underlying registry.** They are: `commands/`
   (subprocess argspec catalogue), `variables/` (full-fat typed replies),
   `control_mode::typed` (focused typed replies), `options/`
   (server/session/window/pane option tables), `formats/`
   (the `#{...}` field catalogue). The `Notification` enum
   `[src control_mode/notification.rs:13-99]` is a sixth partial: events.
   `[src]`
3. **A registry for a forward-looking tmux-interface has five properties,
   not one.** It is **content-addressed** (every entry is a CID), **versioned**
   (entries carry tmux-version affinity and the registry negotiates), **subscribable**
   (the registry is itself a reactive store, not a frozen blob), **sans-IO**
   (the registry is pure data + pure transitions; transport is an adapter),
   and **typed-invalid-states-first** (Incomplete, Deprecated, Unsupported,
   Stale, Incompatible are sum-type variants, not strings). `[inf]`
4. **The schema is the registry's lingua franca.** One declarative
   representation emits (a) the command/option/variable/event catalogue, (b)
   the `#{...}` format string, (c) the row decoder, (d) the typed reply
   struct, (e) the LSP/CIPublishDiagnostics/cipd/JSON Schema externalizations.
   Five products, one source. This is `stream.md` §6.3's mechanism made
   load-bearing. `[inf]`
5. **The path is content-addressing first, schema-unification second,
   reactive-subscriptions third.** Each is independently valuable and
   independently reversible. The first proves we can address a single entry
   immutably; the second proves the five-product unification; the third
   proves the registry is reactive. Each gates the next. `[inf]`

The rest of this doc walks the properties, the deep module, the surfaces,
the slice, and what I am not yet sure of.

---

## 1. What "registry" means here, and what it does not

The crate has many "catalogues" today. They are not the same thing, and the
distinctions matter. Let me pin them:

| concept | what it is today | what it is in this design |
|---|---|---|
| **command catalogue** | 91+ hand-written structs in `commands/windows_and_panes/`, `commands/clients_and_sessions/`, … | one `Registry<Command>` of all tmux commands, content-addressed, with per-version metadata |
| **variable catalogue** | 35 fields on `variables::Pane`, hand-curated `[src variables/pane/pane.rs:23-126]` | one `Registry<Variable>` of all tmux format variables, with type and version metadata |
| **option catalogue** | server/session/window/pane option tables in `options/{server,session,window,pane}/` | one `Registry<Option>` of all tmux options, with scope and value-type |
| **format catalogue** | the 1374-line `formats/formats_output.rs` builder method catalogue `[src formats/formats_output.rs]` | folded into the **schema**; the format catalogue is the schema catalogue, not a separate one |
| **event catalogue** | the 21-variant `Notification` enum + 21-bit `NotificationSet` `[src control_mode/notification.rs:13-151]` | one `Registry<Event>` of all tmux notifications, with payload schema |
| **format language** | implicit; scattered across `formats.rs` and `format.pane_X(...)` calls | one declarative **Schema** that emits the format string, the decoder, the typed struct, and externalizations |

The **registry** in this design is a *family* of typed indices over a single
underlying schema graph. The five product-registry types
(`Registry<Command>`, `Registry<Variable>`, `Registry<Option>`,
`Registry<Event>`, `Schema`) are *views* over the same graph, parameterized
by what kind of node they index. They share a node-identity system
(content-addressed), a version-negotiation protocol, and a subscription
mechanism. They are not five separate things; they are one graph with five
faces.

This is a deliberate choice. The five-catalogues-in-five-places scatter is
the *current* disease on the *reply* side, the same way the
`commands/`+`variables/`+`control_mode::typed` scatter is the disease on
the *command* side. The prior wave's synthesis proposes one construction
layer; this design proposes one registry layer underneath it.

---

## 2. Five properties a forward-looking registry must have

Each property is load-bearing: removing any one of them and a real use
case becomes impossible or unsafe. Each is independently implementable and
independently reversible.

### 2.1 Content-addressed

Every entry in the registry is identified by a **content identifier (CID)**
— a hash of its canonicalized declaration. The declaration is the schema
node (e.g. "the `pane_pid` variable, type u32, since tmux 1.5") and the
hash is over its canonical CBOR (or similar) form.

**Why:** the registry is a graph, and graphs need stable identity. Today
identity is by *name* (`pane_pid` as a string) which has at least four
failure modes: case (`PANE_PID` vs `pane_pid`), version (the field existed
with different meaning at different tmux releases), format (the same name
might be a command in one place and a variable in another), and rename
(`session_name` was `session` once). A CID over the canonical declaration
collapses all four into one identity.

**What it buys:**

- **Deduplication.** Two declarations that hash to the same CID *are* the
  same declaration. The "is this the `pane_pid` I think it is?" question
  becomes a comparison of bytes, not a negotiation over names.
- **Reproducible builds.** A consumer says "I depend on `cid:QmFoo…`." The
  registry can resolve that; the version history is auditable.
- **Cache-friendly transport.** The session can `If-None-Match: cid:QmFoo…`
  against a remote registry and avoid re-transmitting what hasn't changed.
- **Cross-language interop.** A future TypeScript or Python binding hashes
  the same declaration the same way; identity is universal.

**What it does not buy:** it does not solve the *negotiation* problem
("does my running tmux support this entry?"). That is §2.2.

**Source grounding:** none yet — the crate has no CID machinery today.
The *concept* is borrowed from IPFS/ATProto/DAG-CBOR, which is mature and
has Rust crates (`cid`, `multihash`, `multiformats`). This is the lowest
risk of the five properties because it is a leaf dependency. `[probe-needed]`
for which CID profile to adopt (DASL strict SHA-256-only vs full
multiformats including BLAKE3).

### 2.2 Versioned, with negotiation

Every entry declares its **tmux-version affinity** — the range of tmux
releases in which it exists, and any version-conditional semantics. The
registry, given a running tmux version, **negotiates** the schema
appropriate for that version: the set of entries that *are* supported, with
their version-conditional semantics resolved.

**Why:** the crate today has 35+ `#[cfg(feature = "tmux_X_X")]` guards
across the catalogue
(`[src control_mode/notification.rs:14-99, formats/variable.rs:1-N, options/mod.rs:1-N]`).
This is compile-time versioning. It works for the *crate*, but it does
not work for the *registry*: the registry at runtime needs to answer
"is `pane_pid` supported by the tmux I'm talking to?" without the user
having to pick the right feature flag.

**What it buys:**

- **One crate build, many tmux versions.** The user's `Cargo.toml` does
  not pick `tmux_3_3`; the registry figures it out at session start.
- **Liveness checks at session start.** "The running tmux is 2.6; here is
  the schema slice for 2.6; here are the entries your query referenced that
  are not in 2.6; here is the closest match in 2.6." A typed
  `Unsupported` variant carries the rest.
- **Forward compatibility.** A tmux 3.5 introduces `pane_new_thing`; the
  registry learns this; the consumer's query that names `pane_new_thing`
  against a 3.4 server gets a typed `Unsupported { reason: Newer,
  available_since: "3.5" }`, not a silent failure.
- **Schema-evolution in the crate itself.** A breaking schema change
  becomes "old CID is `Deprecated`, new CID is `Stable`; here is the
  migration." No more `// auto-generated file` headers with hand-kept
  alignment.

**Source grounding:** the existing `#[cfg(feature = "tmux_X_X")]` system
is compile-time version selection, which is one half of this property. The
other half — *runtime* negotiation against a live tmux — does not exist
and must be designed. The natural probe is `tmux -C` then a `list-commands`
or `list-options` query; the answer is the version. The schema then indexes
into the version-conditional graph. `[probe-needed]`

### 2.3 Subscribable (the registry is a reactive store)

The registry is **not** a frozen blob. It is a *store* that emits
*change-events* when entries are added, deprecated, or change semantics.
Consumers subscribe to the registry the same way they subscribe to pane
output: an object-scoped subscription over a stream.

**Why:** tmux's command language is not stable across versions. A consumer
that caches a schema snapshot at session start is correct *now*; if a
watch UI keeps the session open across a tmux restart or a config-reload,
its view of the world is stale. The registry must signal when its view of
the world changes.

**What it buys:**

- **Live schema introspection.** A tool that lists all available variables
  can show a count that *updates* when a new tmux version adds one.
- **Cache invalidation.** A consumer with a derived view (e.g. a
  documentation page) can refresh on `RegistryEvent::EntryAdded`.
- **Toolability.** An LSP server that gives completions for `#{...}` is
  a registry consumer; completions that go stale silently are a UX bug.

**Source grounding:** today, every consumer of tmux's command language
hard-codes the catalogue they think exists and re-reads the man page
when something doesn't parse. There is no registry subscription surface.
This property is the one that opens the door to a `tmux-interface-lsp`
binary as a downstream project — a registry subscribable over LSP. `[inf]`

### 2.4 Sans-IO

The registry is **pure data + pure transitions**. It does not own a
transport, a thread, or a channel. It can be constructed from a snapshot
(no I/O), queried synchronously, and cloned cheaply.

**Why:** a registry is a thing a lot of consumers want to *have* in
memory: the LSP server wants one, the codegen tool wants one, the test
harness wants one, the runtime session wants one, the docs want one. If
the registry's API is bound to a network or process, every consumer
incurs that cost. If it is sans-IO, the cost is paid once and the
registry is shared.

**What it buys:**

- **Testability.** A registry can be built from a `tests/fixtures/registry.cbor`
  file and exercised deterministically, no tmux required.
- **Layering.** The runtime session *wraps* the registry with I/O; the
  codegen tool *reads* the registry from disk; the LSP server *streams*
  the registry over JSON-RPC. Same data, three consumers, three adapters.
- **Type safety.** The pure-data API cannot accidentally grow a
  `&mut self` channel reference. The `Registry` type is `Send + Sync`
  by construction, not by `unsafe`.

**Source grounding:** the prior wave's choice to put the parser off the
command (and have the parser be the producer of a stream the consumer
owns) is the same principle applied to the reply side. The sans-IO
property here is the same choice applied to the registry. `[inf]`

### 2.5 Typed-invalid-states-first

The registry does not pretend every entry is present and valid. Every
queryable view is a sum type that *includes* the invalid states:

```rust
enum EntryRef<K> {
    Stable(K),
    Deprecated { entry: K, since: Version, migration: Option<Cid> },
    Unsupported { name: Name, since: Version, reason: Reason },
    Pending { name: Name, expected_by: Version },
    Unknown { name: Name },
}
```

**Why:** the today code handles the "this field doesn't exist on this
tmux version" case by either panicking (`[src formats/formats_output.rs:43]`
index-out-of-bounds when the field list and the parser disagree) or by
returning a default and silently corrupting the result. The
`variables::Pane` 35-`Option<T>`-field design *is* an attempt to encode
"might not be present" — but it does so by making every field optional,
which is information loss: a `None` could mean "not requested" or
"tmux didn't return it" or "the field doesn't exist on this version,"
and the consumer cannot tell.

The typed-invalid-states design makes the question *answerable* without
loss: the registry can tell you which case is which.

**What it buys:**

- **No silent corruption.** A `Unsupported { reason: Newer }` is a typed
  result; a panic is impossible because the *type* of an entry that
  doesn't exist is `Unsupported`, not `K`.
- **Forward compat without a release cycle.** A consumer that names
  `pane_new_thing` against a 3.4 server gets
  `Unsupported { available_since: "3.5" }` — they can show "this would
  work on 3.5; want to upgrade?" without a try/catch and without a panic.
- **Linting.** A tool that statically checks a query can flag
  `Unknown { name: "pane_id" }` — a typo, not a real field.

**Source grounding:** the `Notification::Unknown` variant does not exist
today; the parser falls back to skipping unknown lines. The `Pane` 35-field
optional model is a *non-typed* attempt at this and the failure mode is
visible in the test fixtures (`.test-agent/todo.md:99-102`). `[src]`

---

## 3. The deep module: `Registry`

The deep module is a single type that ties the five properties together.
The signature sketch (illustrative, not a spec):

```rust
/// The single source of truth for tmux's command language, option space,
/// variable space, format language, and event surface. Sans-IO, content-
/// addressed, version-aware, subscribable. Cloning is cheap (it's a graph
/// of CIDs).
pub struct Registry {
    inner: Arc<RegistryInner>,
}

struct RegistryInner {
    /// Map from entry kind to map from CID to Entry.
    by_kind: HashMap<Kind, HashMap<Cid, Entry>>,
    /// Reverse: from name to CID, for lookup. Names are not stable identity
    /// (CIDs are); this index is convenience.
    by_name: HashMap<(Kind, Name), Cid>,
    /// Schema graph: every entry's relationships (a Command's required
    /// targets, a Variable's containing type, an Event's payload).
    graph: SchemaGraph,
    /// Version index: per tmux release, which CIDs are supported.
    versions: BTreeMap<Version, VersionView>,
    /// Subscription state: registry-level change events.
    subs: SubscriptionTable,
}

pub enum Entry {
    Command(CommandDecl),
    Variable(VariableDecl),
    Option(OptionDecl),
    Event(EventDecl),
    Schema(SchemaDecl),
}

impl Registry {
    /// Construct from a canonical serialization. No I/O.
    pub fn from_cbor(bytes: &[u8]) -> Result<Self, RegistryError>;
    /// Construct from a tmux-version-specific subset (negotiated).
    pub fn for_version(&self, v: Version) -> VersionView;
    /// Query by CID (stable).
    pub fn get(&self, cid: &Cid) -> Option<&Entry>;
    /// Query by name + kind (convenience; may be ambiguous across versions).
    pub fn lookup(&self, kind: Kind, name: &str) -> EntryRef;
    /// Subscribe to registry changes (see §2.3).
    pub fn subscribe(&self) -> RegistrySubscription;
    /// Iterate entries of a kind (sans-IO; no allocation beyond the iterator).
    pub fn iter_kind(&self, kind: Kind) -> impl Iterator<Item = (&Cid, &Entry)>;
    /// The version this registry was negotiated against.
    pub fn version(&self) -> Version;
}
```

The **deep module's quality** is measured by how well its surface
*hides* the implementation choices. The five properties are not
"things the user has to do"; they are "things the user gets." A
consumer who says `registry.lookup(Kind::Variable, "pane_pid")` does
not think about content addressing, version negotiation, or invalid
states — they get back a typed `EntryRef<VariableDecl>` and the
`Unsupported` variant is a typed result, not a panic.

### 3.1 The version negotiation protocol (sketch)

When a session starts and learns the running tmux's version, the
registry selects a view:

```mermaid
flowchart LR
    A[Session start] --> B[Send list-commands / list-options]
    B --> C[Parse version + catalogue]
    C --> D[Registry::for_version v]
    D --> E{Entry present?}
    E -->|yes| F[Stable]
    E -->|no, newer| G[Unsupported<br/>available_since]
    E -->|no, older| H[Unsupported<br/>removed_since]
    E -->|no, name unknown| I[Unknown]
    E -->|name exists, semantics differ| J[Stable<br/>+ version_pin]
    F & G & H & I & J --> K[typed EntryRef]
```

The *protocol* is the small set of questions the registry asks
tmux. The *data* is the version-conditional graph. The *result* is a
`VersionView` that subsequent queries use. This is the load-bearing
slice for §2.2.

### 3.2 Where this lands relative to the prior wave

The prior wave's synthesis
([`proposal2-syn.glm.md` §3](proposal2-syn.glm.md#3-the-four-load-bearing-moves-the-synthesis))
naming: (a) parser off command, (b) structured Invocation with tested
control-line encoder, (c) schema-driven replies. This design is *not*
in tension with any of those; it is what they sit on. Specifically:

- **(a) parser off command** is the right move *for the command*; the
  registry is the right move for the *catalogue* the command references.
- **(b) Invocation with tested encoder** is the right move for the
  *render*; the registry is what the Invocation references when it
  names a flag's `kind`.
- **(c) schema-driven replies** is the right move for the *row*; the
  registry is what the schema is.

In short: the prior wave establishes the type-level and mechanism-level
seams. This design establishes the **substrate** those seams live in.
The two are complementary, not competing.

---

## 4. The schema as the registry's lingua franca

The single most important word in this design is **schema**. Stream.md
§6.3 names it as the substrate for the catalog-vs-query dissolution;
this design treats it as the *primary artifact* the registry holds.

### 4.1 What a schema is, here

A schema is a **declarative description of a shape of data**. Three
concrete examples:

1. **The `Pane` schema.** Names 35 fields, each with a name, a type
   (`u32`, `String`, `Option<u32>`, …), a tmux-version-since, a
   tmux-version-removed-if-any, and a human-readable doc. This is
   `variables::Pane` today, but as data not as Rust code.
2. **The `Command` schema for `list-panes`.** Names the command, its
   aliases, its flags, the types flags take, and the *reply schema* it
   produces (a sequence of `Pane`).
3. **The `Event` schema for `%pane-mode-changed`.** Names the event,
   its payload (`{ pane_id: PaneId }`), and the tmux versions it
   appears in.

The schema is the **same shape of data** for all three. Concretely:

```rust
pub struct SchemaDecl {
    pub cid: Cid,
    pub kind: Kind,                  // Command | Variable | Option | Event
    pub name: Name,                  // "pane_pid" / "list-panes" / ...
    pub version: VersionRange,       // { since: 1.5, until: None }
    pub doc: Doc,
    pub shape: Shape,                // the typed body of the schema
    pub relationships: Vec<Cid>,     // other CIDs this depends on
}

pub enum Shape {
    Scalar(ScalarKind),
    Record(Vec<Field>),
    Sequence(Box<Shape>),
    Sum(Vec<Variant>),
    Flag,                            // presence/absence; e.g. -d
}
```

**One declaration; many products.** A `SchemaDecl` for `Pane` emits:

- the `variables::Pane` struct (Rust product, today)
- the `variables::Pane::from_str` parser (Rust product, today)
- the `PanesCtl::get_all_ext` format-string builder (Rust product, today)
- a JSON Schema file (downstream tool product)
- a TypeScript type (downstream binding product)
- an LSP completion item (downstream tool product)
- the documentation page for the field (downstream doc product)

This is `stream.md` §6.3's mechanism made load-bearing. It is not new
in this design; it is what the prior wave converged on. The *new* move
here is that **the schema is the registry entry**, not a Rust type the
registry references.

### 4.2 What this kills

| today | with schema-as-registry-entry |
|---|---|
| `formats/formats_output.rs` 1374-line builder method catalogue `[src]` | a single schema declaration; the builder is generated |
| `variables::Pane` 35 fields with hand-kept alignment across `pane.rs`, `panes_ctl.rs`, `formats_output.rs` | one schema declaration; the struct, parser, and format-builder are generated |
| `commands::ListPanes` 5 flags hand-written | a command schema declaration; the struct, setters, and parser are generated |
| `Notification` 21-variant enum + 21-bit `NotificationSet` hand-curated | an event schema declaration; the enum, set, and payload struct are generated |
| `options::OptionsCtl` per-scope hand-written | an option schema declaration; the typed accessors are generated |

The "97 files wear an `// auto-generated file` header but no generator
exists" problem
([`proposal.glm.md` §2](../command/proposal.glm.md))
becomes "the generator exists, it reads schema declarations, it emits
the products." The four-axes-of-duplication problem
([`proposal2.m3.md` §3](proposal2.m3.md#3-the-biggest-miss-layer-bs-triple-duplicated-field-list))
becomes "one schema declaration, four emission sites." The
`formats_output.rs:43` index-out-of-bounds bug becomes
"statically impossible: the schema is the field list, and the parser
is generated from it."

### 4.3 What the schema does *not* buy (and why that is fine)

A schema does not solve:

- **Rendering semantics that change across versions.** tmux's `-p` flag
  meaning flipped at 3.1 (`-l N%` before, `-p N` after)
  `[src commands/windows_and_panes/split_window.rs:320-344]`. The
  schema can record *that* the meaning changed; the *render* is still
  hand-curated per version. This is the
  "versioned `Display` impl" pattern
  ([`proposal2.m3.md` §4.4](proposal2.m3.md#44-the-field--display-formatting-belongs-in-the-type-not-the-call-site))
  the prior wave surfaced; the schema can name the rule but not
  generate the version-branched dispatch. Honest limit; accept it.
- **Negotiation against a live tmux.** A schema is a static declaration;
  the registry's view of "what is the running tmux's version" is a
  runtime question. The schema provides the *data* for negotiation; the
  negotiation protocol is a separate design (see §3.1).
- **End-user ergonomics.** A schema is data; users want types. The
  generator emits types *from* the schema, but the schema itself is
  not the type the user holds. This is the right shape — schemas are
  for machines, types are for humans — and it is the same shape the
  TypeScript and Protobuf ecosystems have settled on.

---

## 5. The query and subscription surfaces

Stream.md §7 sketches `Query` and `Subscription` traits. This design
defines how those traits consume the registry. The two are deliberately
the same shape: a *typed query* and a *typed subscription* are both
*queries against the registry*; one is asking for current state, the
other for change events.

### 5.1 The unified `Query` trait

```rust
pub trait Query {
    type Row;
    type Decoder: RowDecoder<Row = Self::Row>;
    fn schema(&self) -> &SchemaDecl;            // what the registry validates
    fn invocation(&self) -> Invocation;        // what gets sent to tmux
    fn decoder(&self) -> Self::Decoder;         // what parses the reply
    /// Pre-flight: does the running tmux support this query?
    /// Returns a typed result; never panics.
    fn preflight(&self, reg: &Registry) -> Preflight;
}

pub enum Preflight {
    Ok,
    Unsupported { cid: Cid, available_since: Version, current: Version },
    Deprecated { cid: Cid, since: Version, migration: Option<Cid> },
    SchemaMismatch { expected: Cid, available: Vec<Cid> },
}
```

The `preflight` method is the **typed answer to "will this query work
right now?"** A consumer that ignores it gets the same result stream.md
describes; a consumer that calls it gets a typed check that names the
exact reason a query would fail and points at the version-conditional
fix.

This is the `Unknown { name: … }` and `Unsupported { … }` variants of
the `EntryRef` sum type (§2.5) applied to *the query itself*. The
registry mediates; the query declares; the answer is typed.

### 5.2 The unified `Subscription` trait

```rust
pub trait Subscription {
    type Event;
    fn schema(&self) -> &SchemaDecl;
    fn filter(&self) -> EventFilter;             // kind + object scope
    /// Pre-flight: does the running tmux support this subscription?
    fn preflight(&self, reg: &Registry) -> Preflight;
    /// Returns a stream of typed events. Drop the handle to unsubscribe
    /// (RAII cancellation).
    fn subscribe(&self, session: &ControlSession) -> SubscriptionHandle<Self::Event>;
}
```

The `EventFilter` is the object-scoped subscription affinity
stream.md §3 calls for. Today `Interest` is a kind-bitmask
(`[src control_mode/command.rs:84-91]`); the new filter is `(Kind,
Option<ObjectId>)`, where `ObjectId` is a `PaneId`, `WindowId`, or
`SessionId` — the stable identifier tmux uses to name objects in
events (`%window-id @3`, `%pane-id %5`, …).

This is also the bridge to **registry-level subscriptions** (§2.3): a
subscription to the registry is just another `Subscription<Event =
RegistryEvent>`. Same trait, same handle, same preflight. One mechanism,
many uses.

### 5.3 The cancellation story is uniform

Both `Query` and `Subscription` are *owned* — the handle is a linear
resource. Drop the handle:

- For a `Query`, the consumer's pull-stream is closed; the pump drains
  the `%begin..%end` body and discards the remainder (stream.md §4.3).
- For a `Subscription`, tmux is sent the unsubscribe; the event stream
  is closed.

Both are RAII. There is no explicit `cancel()`. The handle is
`!Clone` (you cannot accidentally have two copies of a subscription;
one must be dropped, the other survives). This is the
cancellation-safety discipline the prior wave's `no Leaks in the
non-`Clone` sense
([`proposal2-syn.glm.md` §3.3](proposal2-syn.glm.md#33-take-the-parser-off-the-command-struct))
argued for, made uniform across query and subscription.

---

## 6. What this buys the user (forward-looking affordances)

The five properties are not "internal quality." They are *affordances*
the user can lean on. The forward-looking bet is that the right
substrate unlocks products that do not exist today.

### 6.1 `tmux info` becomes a registry query

Today, a consumer that wants to know "what variables does the running
tmux support?" hand-walks a man page or grep's `variables.rs`. With a
registry, the answer is a one-line query:

```rust
let vars = session.query(registry::ListVariables::new()).await?;
```

A pane of UI can render the entire `#{...}` field catalogue as a
live, sortable, filterable list. This is a product that does not
exist today; the substrate makes it trivial.

### 6.2 Linting tools

A consumer that names `#{pane_pidd}` (typo) gets a typed
`Unknown { name: "pane_pidd" }` at the registry level. A tool that
wants to flag this statically — an LSP server, a `cargo tmux-lint`
plugin, a CI step that grep's for `#{...}` — can build a registry
snapshot once and check every query in a codebase against it. The
crash that `formats_output.rs:43` permits at runtime
(`[src formats/formats_output.rs:42-44]`) becomes a compile-time
or static-analysis-time warning.

### 6.3 Cross-language bindings

A TypeScript binding for `tmux-interface` today would need to
re-implement every command and every format field in TypeScript.
With a schema-first registry, the binding is *generated* from the
same schema the Rust crate uses. A Python binding, a Go binding, a
WASM binding — all the same generated code, all guaranteed consistent
with the Rust crate, all versioned against the same registry.

This is the leverage the missing generator
([`proposal.glm.md` §2](../command/proposal.glm.md)) was *trying* to
provide. The prior wave's solution is "generate Rust." This design
extends the generator's mandate: generate Rust *and* every other
binding from the same schema. The generator is not a Rust generator
that happens to also bind TS; it is a schema-emitter that knows how
to emit Rust, TypeScript, JSON Schema, and a human-readable doc.

### 6.4 Documentation that cannot lie

The documentation page for "what variables does tmux 3.3 support?"
is generated from the registry. If a new tmux adds a variable, the
docs update on the next build. If a field is removed, the docs mark
it deprecated and link to the migration. The doc cannot drift from
the code because the doc *is* the registry.

### 6.5 A `tmux-interface` LSP

A `tmux-interface-lsp` binary that speaks language-server-protocol
and gives completions for `#{...}` references, hover-docs for
command flags, and diagnostics for unknown names, all backed by a
registry. The LSP server is a registry consumer; the registry is
sans-IO; the LSP is a transport adapter. This is a small project
once the registry exists; it is impossible today.

### 6.6 A REPL

```text
$ tmux-rs repl
tmux> :vars
[pane_id, pane_pid, pane_current_path, pane_width, pane_height, ...]
tmux> :pane %5
{pane_id: "%5", pane_pid: 12345, pane_current_path: "/home/me", ...}
tmux> :watch %5.output
streaming: b'\033[32mhello\033[0m\r\n' ...
```

A REPL whose completions come from the registry and whose
`:watch` is a `Subscription` against pane output. This is the
"interface-control" in the project name *as a user-facing
surface*; today the crate is library-only and the affordances
are hidden.

---

## 7. The slice — what to build first

A forward-looking design is unfalsifiable as a sketch. The slice is
what makes it falsifiable. I would build it in three gates, each
gating the next.

### 7.1 Gate 1: content-addressing a single entry

**Goal:** prove the CID machinery, the canonical declaration, the
sans-IO `Registry` shell, and the per-entry lookup.

**Concretely:**

1. Pick one entry kind (I would pick `Variable`, because it is
   small, has a clear type, and the per-version gating is
   non-trivial).
2. Hand-write a canonical CBOR declaration for the 35 Pane
   variables. (This is the "schema before generator" move — the
   data is the API.)
3. Implement `Registry::from_cbor(bytes) -> Result<Self,
   RegistryError>`. Sans-IO. The CID of each entry is computed at
   construction.
4. Implement `Registry::get(cid) -> Option<&Entry>` and
   `Registry::lookup(Kind::Variable, "pane_pid") -> EntryRef`.
5. Test: `cargo test` proves the CID is stable across builds; a
   typo in the declaration produces a different CID.

**Gate to pass:** the CID is stable; the lookup works; the
`EntryRef` variants are tested. The crate still uses the *old*
variables/ path; the new registry is a parallel, opt-in module.

**Reversibility:** total. The old code is untouched.

### 7.2 Gate 2: schema-driven emission

**Goal:** prove the schema can be the source for the four-axes
collapse the prior wave identified.

**Concretely:**

1. Take the canonical declaration from Gate 1 and emit the
   `variables::Pane` struct, the `from_str` parser, the
   `PanesCtl::get_all_ext` format builder, and a JSON Schema
   document, all from the *same* schema.
2. Replace the hand-maintained `pane.rs` and `panes_ctl.rs` with
   the generated versions.
3. Run the existing test suite. If green, the schema is the
   source-of-truth; the hand-maintained code is gone.
4. Compare the generated code's line count to the
   hand-maintained code's line count. The leverage is the
   proof.

**Gate to pass:** the generated code passes the same tests as
the hand-maintained code; the line count drops by at least 50%
on the replaced files; the `formats_output.rs:43` index-OOB
is gone (statically impossible). The bug is killed at the type
level.

**Reversibility:** high. The generator can be deleted; the
hand-maintained code can be restored from version control. The
schema is data; reverting means emitting from the *old* hand
code and reading from the schema is no longer required.

### 7.3 Gate 3: subscribable registry

**Goal:** prove the registry is reactive.

**Concretely:**

1. Add a `RegistryEvent` enum and a `Subscription` trait for
   the registry.
2. Implement `Registry::subscribe() -> SubscriptionHandle` that
   emits events when the registry is rebuilt with a new
   version.
3. Build a small CLI (`tmux-rs registry watch`) that prints
   the events as they happen.
4. Test against a tmux that supports `refresh-client` and a
   `set-option -s` trigger.

**Gate to pass:** the watch CLI shows events; the events carry
typed payloads (added, deprecated, removed); dropping the
handle stops the events. Sans-IO; the registry itself is
unchanged; only the *adapter* to tmux's config-reload is new.

**Reversibility:** total. The subscription surface is a new
module; the existing crate does not see it.

### 7.4 What I am not building (and why)

This slice deliberately does **not** include:

- **Replacing the `commands/` layer.** The construction-layer
  rewrite is the prior wave's job (the "load-bearing step 5" in
  [`proposal2.m3.md` §5](proposal2.m3.md#5-a-different-suggested-step-order)).
  This design's slice is *adjacent* to that, not in series.
- **Replacing the parser on the command.** The "parser off
  command" move is the prior wave's
  [`proposal2-syn.glm.md` §3.1](proposal2-syn.glm.md#31-take-the-parser-off-the-command-struct).
  Same reason: the slice is adjacent, not in series.
- **Async everywhere.** Stream.md §4.1 establishes async-neutral
  as a property, not a mandate. The registry's sync surface is
  what Gate 1 builds; the async surface is downstream.
- **A full LSP server.** Gate 3 builds a tiny CLI to *prove*
  the subscription surface. The LSP is a project, not a slice.

This is the prior wave's reversibility discipline applied to
*this* wave's moves. Each gate is independent; the previous
wave's moves are not blocked on these gates, and these gates
do not block the previous wave's moves.

---

## 8. Pushback I'm registering on the prior wave

In the spirit of the wave's discipline — every doc pushes back on
something — these are the three places I disagree with
`stream.md` or the prior synthesis:

### 8.1 Stream.md underspecifies what the schema *is*

`stream.md` §6.3 names the schema as the substrate for
catalog-vs-query dissolution and sketches a typed
`PaneSchema::fields(&[...])` example. The sketch is correct as
far as it goes but underspecifies two things this design pins:

- **The schema is a registry entry, not a Rust type.** Today,
  "the schema for `Pane`" is implicitly the
  `variables::pane::pane::Pane` struct. In this design, the
  schema is data; the struct is a *product* of the schema.
  This matters because the schema is the unit of versioning,
  content addressing, and externalization; the struct is not.
- **The schema's relationships are first-class.** A command
  schema names the reply schema it produces (by CID); an
  event schema names its payload schema; a variable schema
  names its containing scope. Today these relationships are
  implicit in the type system. Making them explicit in the
  schema is what enables the registry's graph shape
  (cyc-detected, dependency-analyzed, deduplicated).

Stream.md §6.3 is right that the schema mechanism dissolves
the batch-vs-stream distinction. It is silent on what the
schema *is*. This design answers: it is the registry's entry.

### 8.2 The synthesis's "schema-driven replies" undershoots

[`proposal2-syn.glm.md` §3.3](proposal2-syn.glm.md#33-take-the-parser-off-the-command-struct)
calls schema-driven replies a load-bearing move, framed in
terms of "the `#{...}` format and the row decoder cannot
disagree." Correct. But the framing is *too small*: it
focuses on the *consistency* property (format ↔ decoder), not
the *content-addressing* property (the schema is a CID, can
be versioned, can be queried). This design makes the
content-addressing property the primary one and the
consistency property a consequence.

Why this matters: a schema-driven reply that is not
content-addressed is a tool that prevents one bug
(format/decoder disagree) but does not unlock any new
affordance (cross-language bindings, LSP, docgen, linting).
A schema-driven reply that *is* content-addressed is the
substrate for the §6 affordances. The synthesis undershoots
because it does not name the addressing; this design names
it.

### 8.3 The "one construction layer" frame needs a peer move on the *reply* side

The synthesis's
[BLUF §4](proposal2-syn.glm.md#0-bottom-line-up-front) calls
for a "factored internally, integrated externally" shape.
True for the *command* side; underspecified for the *reply*
side. The reply side has *more* scattering than the command
side — `variables/`, `control_mode::typed`, the schema-less
`formats/` catalogue, the `formats_output.rs` builder
catalogue, the `Notification` enum — and no synthesis doc
surfaces this. The "schema-as-registry-entry" move in this
design is the load-bearing reply-side move the synthesis
should name but does not.

I am not proposing this *replace* the prior wave's command-side
moves. I am proposing it as the peer move on the other side
that, when both are done, gives the crate one *truly*
integrated surface.

---

## 9. What I am uncertain about

Honest `[probe-needed]` list:

- **CID profile.** DASL strict (SHA-256 only, 32-byte digest) is
  conservative; full multiformats (BLAKE3, etc.) is more flexible
  but introduces codec choices. I lean DASL for interop with
  the broader ATProto/CAS ecosystem the project is adjacent to,
  but this is a one-way choice. The slice's Gate 1 should
  prototype with the `cid` crate and decide.
- **Subscription cancellation semantics on tmux's side.** tmux
  has no first-class "unsubscribe" for `%output` — you turn
  off the pump by `set-option -g no-output` (or via
  `refresh-client -f no-output`). The RAII-drop-unsubscribes
  story is clean on the *crate* side; it requires a
  `set no-output` or a `refresh-client` adapter on the
  *tmux* side. This is a non-trivial design point that needs
  a prototype.
- **Schema graph cycles.** A schema's relationships form a
  graph. Cycles are possible in principle (a `Pane` schema
  references a `Session` schema that references back?). I do
  not think tmux's command language has cycles in practice,
  but the registry's CID scheme requires acyclical canonical
  declarations. The slice should validate this against the
  real catalogue.
- **Versioning granularity.** Per-tmux-release is the obvious
  axis, but the schema might want finer-grained
  versioning — e.g. a particular field's type changed at
  2.2 even though the field existed at 1.8. I lean toward
  per-entry `VersionRange` rather than per-registry
  `Version`, with the registry's `for_version` selecting the
  maximum-CID view. This needs validation against the real
  data.
- **Generator output volume.** The slice's Gate 2 measures
  this. If the generated Rust is *longer* than the
  hand-maintained code (because the schema-emit target
  includes ergonomics wrappers), the leverage is not there
  and the schema-as-source story is a wash. I expect a
  >50% drop on the variables side; I am not certain
  about the commands side.
- **The "schema is a Rust type" temptation.** It is tempting
  to make `SchemaDecl` itself a Rust struct, and it
  legitimately is one in the implementation. But the
  *user-facing* API must treat the schema as data — `&[u8]`
  in, `EntryRef` out — or the affordances of §6 do not
  materialize. The slice should explicitly keep the data
  shape primary and the Rust type secondary. I am
  confident in the principle; I am uncertain whether the
  type system will resist the temptation or whether the
  implementation will leak `&SchemaDecl` references into
  user code.

---

## 10. The forward-looking bet

The crate today is library-quality and command-quality. It
talks to tmux correctly. What it does *not* do is expose a
*substrate* that downstream tools can build on. The bet of
this design is that the right substrate — content-addressed,
versioned, subscribable, sans-IO, typed-invalid-states-first —
is the *one* investment that unlocks LSP, REPL, docgen,
cross-language bindings, and linting, all from the same
schema, all guaranteed consistent, all versioned against the
same registry.

The bet has a falsifiable slice (Gates 1, 2, 3). If Gates
1 and 2 pass, the substrate is real and the affordances
are mechanically derivable. If Gate 2's line-count leverage
is below 50%, the substrate is real but the cost is
questionable; we may decide the schema is a documentation
artifact, not a generation source, and the rest of the
affordances still hold. If Gate 3's subscription surface
is too noisy or too rare to be worth the type machinery,
we have learned that reactivity is not where the value is,
and the design has been pruned, not failed.

The forward-looking part is not "we predict this will
work." It is "we have designed a slice that proves the
bet, one gate at a time, with explicit pass/fail." That is
the discipline the prior wave established; this design
inherits it.

---

## 11. References (my own)

**Transport and command-side (verified this session, `[src]`):**

- The single in-flight slot, blocking `execute`, FIFO queue,
  positional rendezvous:
  `control_mode/session.rs:31-43, 144-157, 197, 201, 282-289, 354-384`;
  module doc `session.rs:1-9`.
- Sans-IO line dispatch, `BodySink`, the `inflight` slot:
  `control_mode/parser.rs:30, 40-48, 69-138`; `control_mode/command.rs:35-48`.
- The two-stream seam: "no `on_block`" — `control_mode/command.rs:1-8`.
- `Handler`/`Interest`/`NotificationSet` (kind-bitmask, no
  object affinity): `control_mode/command.rs:81-135`;
  `control_mode/notification.rs:13-151`.
- The 21-variant `Notification` enum (the "events"
  partial-registry, hand-curated):
  `control_mode/notification.rs:13-99`.
- Unbounded pump channel + all-or-nothing `no-output`:
  `control_mode/session.rs:144-157`.
- `Command` trait, `render`/`push_body_line`/`finish`
  coupling (the conflation DeepSeek named, §1 of the
  prior wave): `control_mode/command.rs:21-33`.
- `RawCommand` showing the factored pattern *already exists
  in the same file*: `control_mode/command.rs:50-79`.
- `Pane`'s 35 fields, hand-curated with three
  duplication sites: `variables/pane/pane.rs:23-126`,
  `variables/pane/panes_ctl.rs:55-122`,
  `formats/formats_output.rs` (1374 lines, the
  `pane_X(&mut self, v: &mut Option<T>)` builder catalogue).
- The active `formats_output.rs:43` index-OOB bug:
  `formats/formats_output.rs:42-44`.
- The "no generator" claim (297 files, `// auto-generated
  file` headers, no `build.rs`): `scripts/man_tmux/`
  contains only `*.sh` harvesters, no Rust emitter.
- The `target::` orphan: `target/mod.rs:30-36`,
  `target/target_pane.rs:5-11`; zero usages in `commands/`.
- The version-branched `build()` body (the irreducible
  hand-curated core): `commands/windows_and_panes/split_window.rs:320-344`.
- Layer A's `ListPanes` 5-flag shape:
  `commands/windows_and_panes/list_panes.rs:31-92`.
- Layer C's `typed::ListPanes` (focused, 6 fields):
  `control_mode/typed.rs:51-60, 64-113`.
- Layer B's `PanesCtl` (full-fat, 30+ format calls):
  `variables/pane/panes_ctl.rs:7, 13, 24-136`.
- `TmuxCommand` `Display` (not a safe control-line encoder):
  `commands/tmux_command.rs:83-89`.

**Wave artifacts I build on (not re-litigated):**

- [`proposal.glm.md`](proposal.glm.md) — the original disease
  diagnosis.
- [`proposal2.glm.md`](proposal2.glm.md) — the "parser off
  command" push.
- [`proposal2.deepseek-v4-pro.md`](proposal2.deepseek-v4-pro.md)
  — "the coupling is the trait."
- [`proposal2.gpt-5-6-terra.md`](proposal2.gpt-5-6-terra.md)
  — the `Invocation` deep module and the
  catalog/query-two-products-one-mechanism shape.
- [`proposal2.m3.md`](proposal2.m3.md) — the fourth
  duplication axis (Layer B's triple field list) and the
  `versioned Display` pattern.
- [`proposal2-syn.glm.md`](proposal2-syn.glm.md) — the
  four load-bearing moves; the `Invocation`+encoder
  load-bearing slice.
- [`proposal2-syn.gpt-5-6-terra.md`](proposal2-syn.gpt-5-6-terra.md)
  — the `Invocation` as syntax boundary; the
  catalog/query two-product framing.
- [`stream.md`](stream.md) — the streaming requirement;
  the row-stream + event-stream + object-stream model;
  the watch scenario; the schema as the catalog-vs-query
  unifier.
- [`.design/parser-libraries/discussion.md`](../parser-libraries/discussion.md)
  — the prior stable ADR on framing vs grammar.

**External references (architectural sensibility):**

- Content addressing: [IPFS CID](https://docs.ipfs.tech/concepts/content-addressing/),
  [DASL CID profile](https://github.com/GoogleCloudPlatform/knowledge-catalog/blob/main/okf/SPEC.md).
- Sans-IO Rust: the [sans-IO](https://sans-io.readthedocs.io/)
  pattern; the `Parser` here is already sans-IO on the
  protocol-side, this design extends it to the registry.
- Versioned schemas: [Protobuf field presence](https://protobuf.dev/programming-guides/field_presence/),
  [JSON Schema 2020-12](https://json-schema.org/draft/2020-12/json-schema-core),
  [FlatBuffers](https://flatbuffers.dev/).
- Reactive stores: the [Observable](https://en.wikipedia.org/wiki/Observer_pattern)
  pattern, refined by the reactive-streams / observable-streams
  specs.
- Schema-driven code generation:
  [Cog](https://nedbatchelder.com/code/cog/),
  [Buildkite's `buf`](https://buf.build/),
  [Anchor IDL](https://www.anchor-lang.com/docs/anchor-idl).
