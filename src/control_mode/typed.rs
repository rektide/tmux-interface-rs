//! Typed control-mode commands: [`Command`] impls that render a tmux command
//! line and parse the `%begin..%end` body into focused reply types.
//!
//! # Parsing shapes
//!
//! tmux emits a few different output shapes and this module meets each where
//! it is, rather than forcing one scheme:
//!
//! - **`#{q:}` + shlex rows** (`ListPanes`, `ListSessions`, `ListWindows`,
//!   `ListBuffers`): tmux's `q:` format modifier shell-quotes each value, so
//!   joining fields with a space lets a single `shlex::split` recover them —
//!   handling values containing the separator, spaces, or shell metacharacters.
//!   Caveat: `#{q:}` does not quote empty values, so this only works when
//!   every field is reliably non-empty.
//! - **Tab-separated rows** (`ListClients`): some fields (e.g. `client_tty`
//!   for control-mode clients) are legitimately empty, which `#{q:}`+shlex
//!   collapses and loses alignment on. Raw `#{...}` fields joined with `\t`
//!   preserve alignment; tabs never appear in tmux name/tty/session values.
//! - **Single-buffer** (`DisplayMessage`, `CapturePane`): the body lines ARE
//!   the reply, joined with `\n`.
//! - **Default-output parsing** (`ShowOptions`, `ListKeys`): these commands
//!   lack `-F` on the tmux versions this crate targets (`ShowOptions` only
//!   gained `-F` in the post-3.7b development tree), so we parse their native
//!   `name value` / `bind-key -T …` output directly.
//!
//! Optional/bool/numeric field extraction across the row shapes is shared via
//! the [`fields`](crate::control_mode::fields) helpers.
//!
//! These reply types are deliberately focused (the fields each command
//! queries). The crate's [`variables`](crate::variables) layer (`Pane`,
//! `Session`, …) is the full-fat alternative for the default `list-*` format
//! and its own parsing model.

use crate::Error;

use super::command::Command;
use super::fields::{flag, opt_parse};

/// Shell-quote a value for interpolation into a tmux command line. Falls back
/// to the raw string on the only error (NUL byte), which tmux will reject with
/// a `%error` block at the session level anyway.
fn shell_quote(s: &str) -> String {
    match shlex::try_quote(s) {
        Ok(cow) => cow.into_owned(),
        Err(_) => s.to_string(),
    }
}

/// One pane, as reported by [`ListPanes`]. Fields are exactly those the command
/// queries — focused, not the full `variables::Pane`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Pane {
    pub pane_id: String,
    pub window_index: String,
    pub window_name: String,
    pub current_command: String,
    pub current_path: String,
    pub pane_pid: Option<u32>,
}

/// `list-panes -s` as a typed control-mode command. Renders a `#{q:...}` format
/// and parses each body line into a [`Pane`].
#[derive(Default)]
pub struct ListPanes {
    target: Option<String>,
    panes: Vec<Pane>,
}

const LIST_PANES_FMT: &str =
    "#{q:pane_id} #{q:window_index} #{q:window_name} #{q:pane_current_command} #{q:pane_current_path} #{q:pane_pid}";

impl ListPanes {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session (`-t`). If omitted, defaults to the attached session.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

impl Command for ListPanes {
    type Reply = Vec<Pane>;
    fn render(&self) -> String {
        let target = self
            .target
            .as_ref()
            .map(|t| format!(" -t {}", shell_quote(t)))
            .unwrap_or_default();
        format!("list-panes{target} -s -F \"{LIST_PANES_FMT}\"")
    }
    fn push_body_line(&mut self, line: &str) {
        let Some(fields) = shlex::split(line) else {
            return; // skip malformed line rather than fail the whole query
        };
        if fields.len() < 5 {
            return;
        }
        self.panes.push(Pane {
            pane_id: fields[0].clone(),
            window_index: fields[1].clone(),
            window_name: fields[2].clone(),
            current_command: fields[3].clone(),
            current_path: fields[4].clone(),
            pane_pid: opt_parse(&fields, 5),
        });
    }
    fn finish(self) -> Result<Vec<Pane>, Error> {
        Ok(self.panes)
    }
}

/// One session, as reported by [`ListSessions`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Session {
    pub session_id: String,
    pub session_name: String,
}

/// `list-sessions` as a typed control-mode command.
#[derive(Default)]
pub struct ListSessions {
    sessions: Vec<Session>,
}

const LIST_SESSIONS_FMT: &str = "#{q:session_id} #{q:session_name}";

impl ListSessions {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Command for ListSessions {
    type Reply = Vec<Session>;
    fn render(&self) -> String {
        format!("list-sessions -F \"{LIST_SESSIONS_FMT}\"")
    }
    fn push_body_line(&mut self, line: &str) {
        let Some(fields) = shlex::split(line) else {
            return;
        };
        if fields.len() < 2 {
            return;
        }
        self.sessions.push(Session {
            session_id: fields[0].clone(),
            session_name: fields[1].clone(),
        });
    }
    fn finish(self) -> Result<Vec<Session>, Error> {
        Ok(self.sessions)
    }
}

/// `display-message -p <message>` as a typed control-mode command. The reply is
/// the expanded message (body taken verbatim — `#{...}` expansion is tmux's
/// job, and the result may contain spaces, so no shlex here).
#[derive(Default)]
pub struct DisplayMessage {
    message: String,
    body: Vec<String>,
}

impl DisplayMessage {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            body: Vec::new(),
        }
    }
}

impl Command for DisplayMessage {
    type Reply = String;
    fn render(&self) -> String {
        format!("display-message -p {}", shell_quote(&self.message))
    }
    fn push_body_line(&mut self, line: &str) {
        self.body.push(line.to_string());
    }
    fn finish(self) -> Result<String, Error> {
        Ok(self.body.join("\n"))
    }
}

// === list-windows =======================================================

/// One window, as reported by [`ListWindows`]. Fields are exactly those the
/// command queries. `session_id` is always populated: tmux resolves
/// `#{session_id}` against the window's session even without `-a`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Window {
    pub window_id: String,
    pub window_index: String,
    pub window_name: String,
    pub window_active: bool,
    pub window_panes: Option<u32>,
    pub session_id: String,
}

/// `list-windows` as a typed control-mode command. By default lists windows in
/// the current (or `-t`) session; with [`all_sessions`](ListWindows::all_sessions)
/// it lists across every session.
#[derive(Default)]
pub struct ListWindows {
    target: Option<String>,
    all_sessions: bool,
    windows: Vec<Window>,
}

const LIST_WINDOWS_FMT: &str = "#{q:window_id} #{q:window_index} #{q:window_name} #{q:window_active} #{q:window_panes} #{q:session_id}";

impl ListWindows {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session (`-t`). Mutually exclusive with
    /// [`all_sessions`](Self::all_sessions); if both are set, `-a` wins
    /// (matching tmux's own behavior).
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    /// `list-windows -a`: list windows across all sessions.
    pub fn all_sessions(mut self) -> Self {
        self.all_sessions = true;
        self
    }
}

impl Command for ListWindows {
    type Reply = Vec<Window>;
    fn render(&self) -> String {
        let mut s = String::from("list-windows");
        if self.all_sessions {
            s.push_str(" -a");
        } else if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s.push_str(" -F \"");
        s.push_str(LIST_WINDOWS_FMT);
        s.push('"');
        s
    }
    fn push_body_line(&mut self, line: &str) {
        let Some(fields) = shlex::split(line) else {
            return;
        };
        if fields.len() < 4 {
            return;
        }
        self.windows.push(Window {
            window_id: fields[0].clone(),
            window_index: fields[1].clone(),
            window_name: fields[2].clone(),
            window_active: flag(&fields, 3),
            window_panes: opt_parse(&fields, 4),
            session_id: fields.get(5).cloned().unwrap_or_default(),
        });
    }
    fn finish(self) -> Result<Vec<Window>, Error> {
        Ok(self.windows)
    }
}

// === list-clients =======================================================

/// One client, as reported by [`ListClients`]. `client_name` and `client_pid`
/// require tmux ^2.1; `client_control_mode` requires ^2.1; on older tmux they
/// come back empty / `None` (the parser is lenient).
///
/// Note: `client_tty` is legitimately empty for control-mode (`-C`) clients,
/// which have no real TTY, and `client_height` can be empty too. For that
/// reason [`ListClients`] uses a **tab-separated** format with raw (un-`q:`)
/// fields rather than the `#{q:} + shlex` scheme used by the other list-*
/// commands: `#{q:}` does not shell-quote empty values, so space-delimited
/// fields would collapse under `shlex::split` and lose alignment. Tabs never
/// appear in tmux name/tty/session values, so this is safe in practice.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Client {
    pub client_name: String,
    pub client_tty: String,
    pub client_session: String,
    pub client_pid: Option<u32>,
    pub client_control_mode: bool,
    pub client_width: Option<u32>,
    pub client_height: Option<u32>,
}

/// `list-clients` as a typed control-mode command.
#[derive(Default)]
pub struct ListClients {
    target: Option<String>,
    clients: Vec<Client>,
}

const LIST_CLIENTS_FMT: &str = "#{client_name}\t#{client_tty}\t#{client_session}\t#{client_pid}\t#{client_control_mode}\t#{client_width}\t#{client_height}";

impl ListClients {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session (`-t`): only clients attached to that session.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

impl Command for ListClients {
    type Reply = Vec<Client>;
    fn render(&self) -> String {
        let mut s = String::from("list-clients");
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s.push_str(" -F \"");
        s.push_str(LIST_CLIENTS_FMT);
        s.push('"');
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // Tab-separated: preserves empty-field alignment (see struct doc).
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 3 {
            return;
        }
        self.clients.push(Client {
            client_name: fields[0].to_string(),
            client_tty: fields[1].to_string(),
            client_session: fields[2].to_string(),
            client_pid: opt_parse(&fields, 3),
            client_control_mode: flag(&fields, 4),
            client_width: opt_parse(&fields, 5),
            client_height: opt_parse(&fields, 6),
        });
    }
    fn finish(self) -> Result<Vec<Client>, Error> {
        Ok(self.clients)
    }
}

// === list-buffers =======================================================

/// One paste buffer, as reported by [`ListBuffers`]. `buffer_name` requires
/// tmux ^2.3 and `buffer_created` requires ^2.6; on older tmux they come back
/// empty / `None`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Buffer {
    pub buffer_name: String,
    pub buffer_size: Option<u64>,
    pub buffer_created: Option<u64>,
}

/// `list-buffers` as a typed control-mode command.
#[derive(Default)]
pub struct ListBuffers {
    target: Option<String>,
    buffers: Vec<Buffer>,
}

const LIST_BUFFERS_FMT: &str =
    "#{q:buffer_name} #{q:buffer_size} #{q:buffer_created}";

impl ListBuffers {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session (`-t`): only buffers associated with that session.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

impl Command for ListBuffers {
    type Reply = Vec<Buffer>;
    fn render(&self) -> String {
        let mut s = String::from("list-buffers");
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s.push_str(" -F \"");
        s.push_str(LIST_BUFFERS_FMT);
        s.push('"');
        s
    }
    fn push_body_line(&mut self, line: &str) {
        let Some(fields) = shlex::split(line) else {
            return;
        };
        if fields.is_empty() {
            return;
        }
        self.buffers.push(Buffer {
            buffer_name: fields[0].clone(),
            buffer_size: opt_parse(&fields, 1),
            buffer_created: opt_parse(&fields, 2),
        });
    }
    fn finish(self) -> Result<Vec<Buffer>, Error> {
        Ok(self.buffers)
    }
}

// === capture-pane =======================================================

/// `capture-pane -p` as a typed control-mode command. Reply is the captured
/// pane text, body lines joined with `\n` (tmux's own line breaks; pass
/// [`join_wrap`](CapturePane::join_wrap) to additionally collapse soft wraps).
///
/// `-p` (print to stdout) is always set: in control mode we read the capture
/// from the `%begin..%end` body, so the other flags control *what* tmux
/// captures, not how it's delivered.
#[derive(Default)]
pub struct CapturePane {
    target: Option<String>,
    start: Option<String>,
    end: Option<String>,
    escapes: bool,
    join_wrap: bool,
    alternate: bool,
    body: Vec<String>,
}

impl CapturePane {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target pane (`-t`), e.g. `%5` or `@0.1`.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    /// Start line (`-S`). Negative for scrollback history (e.g. `-10`); `0`
    /// (default) is the top of the visible pane.
    pub fn start(mut self, start: impl Into<String>) -> Self {
        self.start = Some(start.into());
        self
    }
    /// End line (`-E`). Negative for scrollback; `-` for the last line (default).
    pub fn end(mut self, end: impl Into<String>) -> Self {
        self.end = Some(end.into());
        self
    }
    /// `-e`: include terminal escape sequences in the capture.
    pub fn escapes(mut self) -> Self {
        self.escapes = true;
        self
    }
    /// `-J`: join wrapped lines — remove newlines created by soft-wrapping.
    pub fn join_wrap(mut self) -> Self {
        self.join_wrap = true;
        self
    }
    /// `-a`: capture the alternate screen (tmux ^3.3).
    pub fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }
}

impl Command for CapturePane {
    type Reply = String;
    fn render(&self) -> String {
        let mut s = String::from("capture-pane -p");
        if self.alternate {
            s.push_str(" -a");
        }
        if self.escapes {
            s.push_str(" -e");
        }
        if self.join_wrap {
            s.push_str(" -J");
        }
        if let Some(start) = self.start.as_ref() {
            s.push_str(&format!(" -S {}", shell_quote(start)));
        }
        if let Some(end) = self.end.as_ref() {
            s.push_str(&format!(" -E {}", shell_quote(end)));
        }
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        self.body.push(line.to_string());
    }
    fn finish(self) -> Result<String, Error> {
        Ok(self.body.join("\n"))
    }
}

// === show-options =======================================================

/// One option entry, as reported by [`ShowOptions`]. `scope` is filled in at
/// `finish` time from the scope flags you set on the builder (the option's
/// value line itself does not carry scope).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OptionEntry {
    pub scope: String,
    pub name: String,
    pub value: String,
}

/// `show-options` as a typed control-mode command. Reply is a list of
/// [`OptionEntry`].
///
/// This parses the default `name value` output rather than `-F`: the `-F`
/// flag is absent on released tmux through 3.6 (it appears only in the
/// post-3.7b development tree), and this crate supports older versions, so
/// the native format is the version-safe choice. tmux shell-quotes multi-word
/// values (e.g. `default-command "echo hi there"`), so the whole line is run
/// through `shlex::split`: field 0 is the name, the remaining fields
/// re-joined with a single space are the unquoted value. Scope flags select
/// which option table is queried:
///
/// - [`server`](ShowOptions::server) (`-s`) — server options
/// - [`global`](ShowOptions::global) (`-g`) — global session/window options
/// - [`window`](ShowOptions::window) (`-w`) — window options (default is session)
/// - [`pane`](ShowOptions::pane) (`-p`) — pane options (tmux ^2.6)
///
/// Array options come back as one entry per index (e.g. `command-alias[0]`,
/// `command-alias[1]`, …), each as its own name.
#[derive(Default)]
pub struct ShowOptions {
    target: Option<String>,
    server: bool,
    global: bool,
    window: bool,
    pane: bool,
    hidden: bool,
    inherited_only: bool,
    unset_only: bool,
    options: Vec<OptionEntry>,
}

impl ShowOptions {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session/window (`-t`).
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    pub fn server(mut self) -> Self {
        self.server = true;
        self
    }
    pub fn global(mut self) -> Self {
        self.global = true;
        self
    }
    pub fn window(mut self) -> Self {
        self.window = true;
        self
    }
    pub fn pane(mut self) -> Self {
        self.pane = true;
        self
    }
    /// `-H`: include hidden options.
    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
    /// `-A`: only options inherited from the parent scope (tmux ^3.0).
    pub fn inherited_only(mut self) -> Self {
        self.inherited_only = true;
        self
    }
    /// `-U`: only options unset in this scope (tmux ^3.0).
    pub fn unset_only(mut self) -> Self {
        self.unset_only = true;
        self
    }

    /// Human-readable scope label for the flags currently set. Drives the
    /// `scope` field stamped onto each [`OptionEntry`] at `finish`.
    fn scope_label(&self) -> &'static str {
        if self.server {
            "server"
        } else if self.pane {
            "pane"
        } else if self.window {
            "window"
        } else if self.global {
            "global"
        } else {
            "session"
        }
    }
}

impl Command for ShowOptions {
    type Reply = Vec<OptionEntry>;
    fn render(&self) -> String {
        let mut s = String::from("show-options");
        if self.server {
            s.push_str(" -s");
        }
        if self.global {
            s.push_str(" -g");
        }
        if self.window {
            s.push_str(" -w");
        }
        if self.pane {
            s.push_str(" -p");
        }
        if self.hidden {
            s.push_str(" -H");
        }
        if self.inherited_only {
            s.push_str(" -A");
        }
        if self.unset_only {
            s.push_str(" -U");
        }
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // `name value` — value is shell-quoted by tmux when it contains spaces.
        let Some(fields) = shlex::split(line) else {
            return;
        };
        if fields.is_empty() {
            return;
        }
        let name = fields[0].clone();
        let value = fields[1..].join(" ");
        self.options.push(OptionEntry {
            scope: String::new(),
            name,
            value,
        });
    }
    fn finish(mut self) -> Result<Vec<OptionEntry>, Error> {
        let scope = self.scope_label();
        for opt in &mut self.options {
            opt.scope = scope.to_string();
        }
        Ok(self.options)
    }
}

// === list-keys ==========================================================

/// One key binding, as reported by [`ListKeys`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct KeyBinding {
    pub key_table: String,
    pub key: String,
    pub command: String,
}

/// `list-keys` as a typed control-mode command.
///
/// `list-keys` does **not** support `-F`, so this parses the default
/// `bind-key -T <table> <key> <command>` output. tmux aligns columns with runs
/// of spaces and the bound command may itself contain spaces (and `\;`), so the
/// parser strips the fixed `bind-key -T <table>` prefix and then peels the
/// `<key>` token off the front of the remainder, taking everything after the
/// gap as the `command`. Notes (`-N`) are a different output shape and are not
/// captured here.
#[derive(Default)]
pub struct ListKeys {
    table: Option<String>,
    all: bool,
    first_only: bool,
    bindings: Vec<KeyBinding>,
}

impl ListKeys {
    pub fn new() -> Self {
        Self::default()
    }
    /// Restrict to one key table (`-T`), e.g. `prefix` or `copy-mode-vi`.
    pub fn table(mut self, table: impl Into<String>) -> Self {
        self.table = Some(table.into());
        self
    }
    /// `-a`: include all bindings (tmux ^3.3).
    pub fn all(mut self) -> Self {
        self.all = true;
        self
    }
    /// `-1`: only the first binding when several match (tmux ^3.2).
    pub fn first_only(mut self) -> Self {
        self.first_only = true;
        self
    }
}

impl Command for ListKeys {
    type Reply = Vec<KeyBinding>;
    fn render(&self) -> String {
        let mut s = String::from("list-keys");
        if self.all {
            s.push_str(" -a");
        }
        if self.first_only {
            s.push_str(" -1");
        }
        if let Some(t) = self.table.as_ref() {
            s.push_str(&format!(" -T {}", shell_quote(t)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // `bind-key <gap> -T <table> <key> <gap> <command...>`
        let Some(rest) = line.strip_prefix("bind-key") else {
            return;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("-T") else {
            return;
        };
        let rest = rest.trim_start();
        let Some((table, rest)) = rest.split_once(char::is_whitespace) else {
            return;
        };
        let rest = rest.trim_start();
        let Some((key, command)) = rest.split_once(char::is_whitespace) else {
            return;
        };
        self.bindings.push(KeyBinding {
            key_table: table.to_string(),
            key: key.to_string(),
            command: command.trim_start().to_string(),
        });
    }
    fn finish(self) -> Result<Vec<KeyBinding>, Error> {
        Ok(self.bindings)
    }
}

// === show-environment ===================================================

/// One environment variable, as reported by [`ShowEnvironment`]. `value` is
/// `None` when the variable is **unset** in the queried scope (tmux emits those
/// as `-NAME`); `Some("")` means the variable is set to an empty string (tmux
/// emits `NAME=`); `Some(v)` is any other value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct EnvironmentVar {
    pub name: String,
    pub value: Option<String>,
}

/// `show-environment` as a typed control-mode command. Reply is a list of
/// [`EnvironmentVar`].
///
/// `show-environment` does **not** support `-F`, so this parses the default
/// output directly. Each line is one of:
///
/// - `-NAME` — the variable is unset in this scope; `value` becomes `None`.
/// - `NAME=value` — the variable is set; the line is split on the **first**
///   `=` only, so values may contain `=` (e.g. `EQ=a=b=c`) and spaces
///   (e.g. `FOO=bar baz`). `NAME=` (no value) yields `Some("")`.
///
/// Scope flags select which environment is queried:
/// [`global`](ShowEnvironment::global) (`-g`) for the global environment,
/// [`target`](ShowEnvironment::target) (`-t`) for a specific session (the
/// default is the attached session).
///
/// The `-s` (shell-output) flag is intentionally **not** exposed: it changes
/// the output to `NAME="value"; export NAME;` / `unset NAME;`, a different
/// shape than the `name=value` parser above expects.
#[derive(Default)]
pub struct ShowEnvironment {
    target: Option<String>,
    global: bool,
    hidden: bool,
    variable: Option<String>,
    entries: Vec<EnvironmentVar>,
}

impl ShowEnvironment {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target session (`-t`). If omitted, defaults to the attached session.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    /// `-g`: query the global environment instead of a session's.
    pub fn global(mut self) -> Self {
        self.global = true;
        self
    }
    /// `-h`: include hidden variables (otherwise hidden ones are skipped, or
    /// with `-h` only hidden ones are shown).
    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
    /// Show only a single named variable (the optional positional). When set,
    /// the reply has at most one entry; an unknown variable becomes a `%error`
    /// block at the session level rather than an empty reply.
    pub fn variable(mut self, variable: impl Into<String>) -> Self {
        self.variable = Some(variable.into());
        self
    }
}

impl Command for ShowEnvironment {
    type Reply = Vec<EnvironmentVar>;
    fn render(&self) -> String {
        let mut s = String::from("show-environment");
        if self.global {
            s.push_str(" -g");
        }
        if self.hidden {
            s.push_str(" -h");
        }
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        if let Some(v) = self.variable.as_ref() {
            s.push_str(&format!(" {}", shell_quote(v)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // Unset variables are emitted as `-NAME` (leading dash, no `=`).
        if let Some(name) = line.strip_prefix('-') {
            // Guard against a value that happens to start with `-`: only treat
            // this as unset when there is no `=` separating name and value.
            if !name.contains('=') {
                self.entries.push(EnvironmentVar {
                    name: name.to_string(),
                    value: None,
                });
                return;
            }
        }
        // Set variable: split on the FIRST `=` so values may contain `=`.
        if let Some((name, value)) = line.split_once('=') {
            self.entries.push(EnvironmentVar {
                name: name.to_string(),
                value: Some(value.to_string()),
            });
        }
        // Lines without `=` and without a leading `-` are ignored (malformed).
    }
    fn finish(self) -> Result<Vec<EnvironmentVar>, Error> {
        Ok(self.entries)
    }
}

// === show-hooks =========================================================

/// One hook, as reported by [`ShowHooks`]. `scope` is filled in at `finish`
/// time from the scope flags you set on the builder. Hooks are array-backed
/// options, so a hook with one command comes back as `name[0]` (the index is
/// kept verbatim in `name`, matching [`OptionEntry`]'s treatment of array
/// options); a hook with no command attached comes back as just `name` with an
/// empty `command`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct HookEntry {
    pub scope: String,
    pub name: String,
    pub command: String,
}

/// `show-hooks` as a typed control-mode command (tmux ^2.2+). Reply is a list
/// of [`HookEntry`].
///
/// `show-hooks` does **not** support `-F`; it is implemented atop the same
/// machinery as `show-options` and shares that output shape — `name command`,
/// shell-quoted by tmux when the command contains spaces. So the whole line is
/// run through `shlex::split`: field 0 is the hook name (which for an attached
/// command carries an array index, e.g. `alert-activity[0]`) and the remaining
/// fields re-joined with a single space are the unquoted command. A hook with
/// no command attached prints only its name, yielding an empty `command`.
///
/// Scope flags select which hook table is queried:
/// [`global`](ShowHooks::global) (`-g`), [`window`](ShowHooks::window) (`-w`),
/// [`pane`](ShowHooks::pane) (`-p`); the default is the session scope. The
/// target (`-t`) is a *pane* target for show-hooks.
#[derive(Default)]
pub struct ShowHooks {
    target: Option<String>,
    global: bool,
    pane: bool,
    window: bool,
    hook: Option<String>,
    hooks: Vec<HookEntry>,
}

impl ShowHooks {
    pub fn new() -> Self {
        Self::default()
    }
    /// Target pane (`-t`). show-hooks resolves targets as panes, so a session
    /// name resolves to its active pane.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    /// `-g`: global hooks.
    pub fn global(mut self) -> Self {
        self.global = true;
        self
    }
    /// `-p`: pane hooks.
    pub fn pane(mut self) -> Self {
        self.pane = true;
        self
    }
    /// `-w`: window hooks.
    pub fn window(mut self) -> Self {
        self.window = true;
        self
    }
    /// Show only a single named hook (the optional positional).
    pub fn hook(mut self, hook: impl Into<String>) -> Self {
        self.hook = Some(hook.into());
        self
    }

    /// Human-readable scope label for the flags currently set. Drives the
    /// `scope` field stamped onto each [`HookEntry`] at `finish`.
    fn scope_label(&self) -> &'static str {
        if self.global {
            "global"
        } else if self.pane {
            "pane"
        } else if self.window {
            "window"
        } else {
            "session"
        }
    }
}

impl Command for ShowHooks {
    type Reply = Vec<HookEntry>;
    fn render(&self) -> String {
        let mut s = String::from("show-hooks");
        if self.global {
            s.push_str(" -g");
        }
        if self.pane {
            s.push_str(" -p");
        }
        if self.window {
            s.push_str(" -w");
        }
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        if let Some(h) = self.hook.as_ref() {
            s.push_str(&format!(" {}", shell_quote(h)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // `name command` — command is shell-quoted by tmux when it has spaces.
        // Hooks with no command attached print only their name.
        let Some(fields) = shlex::split(line) else {
            return;
        };
        if fields.is_empty() {
            return;
        }
        let name = fields[0].clone();
        let command = fields[1..].join(" ");
        self.hooks.push(HookEntry {
            scope: String::new(),
            name,
            command,
        });
    }
    fn finish(mut self) -> Result<Vec<HookEntry>, Error> {
        let scope = self.scope_label();
        for hook in &mut self.hooks {
            hook.scope = scope.to_string();
        }
        Ok(self.hooks)
    }
}

// === list-commands ======================================================

/// One tmux command, as reported by [`ListCommands`]. `alias` and `usage` may
/// both be empty: for example `kill-server` has no alias and no usage
/// arguments, and several commands omit one or the other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct CommandInfo {
    pub name: String,
    pub alias: String,
    pub usage: String,
}

/// `list-commands` as a typed control-mode command. Reply is a list of
/// [`CommandInfo`].
///
/// `list-commands` does support `-F`, but only when the format string is
/// **quoted** on the command line: tmux's control-mode argument parser drops
/// the value of an unquoted `-F #{…}` (it reports `%error parse error: -F
/// expects an argument`), so the format is always wrapped in double quotes
/// here, matching every other `-F` command in this module. The format uses
/// tmux's `command_list_*` variables (see tmux's `cmd-list-commands.c`)
/// joined with **tab** separators rather than `#{q:}`+space: both `alias` and
/// `usage` can legitimately be empty, and `#{q:}` does not quote empty values,
/// which would collapse space-delimited fields under `shlex::split`. Tabs never
/// appear in tmux command names, aliases, or usage strings, so this is safe.
#[derive(Default)]
pub struct ListCommands {
    command: Option<String>,
    commands: Vec<CommandInfo>,
}

const LIST_COMMANDS_FMT: &str =
    "#{command_list_name}\t#{command_list_alias}\t#{command_list_usage}";

impl ListCommands {
    pub fn new() -> Self {
        Self::default()
    }
    /// Restrict to a single command by name (the optional positional). When
    /// set, the reply has at most one entry.
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }
}

impl Command for ListCommands {
    type Reply = Vec<CommandInfo>;
    fn render(&self) -> String {
        let mut s = String::from("list-commands -F \"");
        s.push_str(LIST_COMMANDS_FMT);
        s.push('"');
        if let Some(c) = self.command.as_ref() {
            s.push_str(&format!(" {}", shell_quote(c)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        // Tab-separated: preserves empty alias/usage alignment.
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.is_empty() {
            return;
        }
        self.commands.push(CommandInfo {
            name: fields[0].to_string(),
            alias: fields.get(1).map(|s| s.to_string()).unwrap_or_default(),
            usage: fields.get(2).map(|s| s.to_string()).unwrap_or_default(),
        });
    }
    fn finish(self) -> Result<Vec<CommandInfo>, Error> {
        Ok(self.commands)
    }
}

// === find-window ========================================================

/// `find-window` as a typed control-mode command.
///
/// **This command produces no stdout.** `find-window` searches window names,
/// titles, and visible content for a glob(7) pattern (or, with
/// [`regex`](FindWindow::regex), a regular expression) and presents the matches
/// **interactively** by entering tmux's window mode on the target pane — it is
/// not a `list-*`/`-F` command. Probing tmux 3.6 in control mode confirms this:
/// every invocation yields an empty `%begin..%end` block (a
/// `%pane-mode-changed` notification fires alongside it), and `-F` is rejected
/// as `unknown flag -F`. There is simply nothing to parse.
///
/// The typed [`Reply`](Command::Reply) is therefore `()`. This wrapper exists
/// for ergonomic command construction (flags + shell-quoting of the
/// match-string) and so that a malformed search still surfaces as a `%error`
/// block (e.g. a missing match-string reports `too few arguments`).
///
/// Flag mapping (see tmux's `find-window`): [`content`](Self::content) (`-C`)
/// restricts matching to visible pane contents, [`name`](Self::name) (`-N`) to
/// window names, [`title`](Self::title) (`-T`) to window titles; the default
/// search scope is equivalent to `-CNT`. [`regex`](Self::regex) (`-r`) treats
/// the match-string as a regular expression rather than a glob,
/// [`ignore_case`](Self::ignore_case) (`-i`) makes the match case-insensitive,
/// and [`zoom`](Self::zoom) (`-Z`) zooms the target pane while the mode is
/// active. [`target`](Self::target) (`-t`) is a *pane* target. (Alias: `findw`.)
#[derive(Default)]
pub struct FindWindow {
    target: Option<String>,
    content: bool,
    name: bool,
    title: bool,
    regex: bool,
    ignore_case: bool,
    zoom: bool,
    match_string: String,
}

impl FindWindow {
    /// Construct a `find-window` for the given glob/regex match-string. The
    /// match-string is **required** by tmux, so it is taken here rather than
    /// via a builder method.
    pub fn new(match_string: impl Into<String>) -> Self {
        Self {
            match_string: match_string.into(),
            ..Self::default()
        }
    }
    /// `-t target-pane`: the pane whose session the search is scoped to and
    /// whose pane enters window mode.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    /// `-C`: match only visible window contents.
    pub fn content(mut self) -> Self {
        self.content = true;
        self
    }
    /// `-N`: match only window names.
    pub fn name(mut self) -> Self {
        self.name = true;
        self
    }
    /// `-T`: match only window titles.
    pub fn title(mut self) -> Self {
        self.title = true;
        self
    }
    /// `-r`: treat the match-string as a regular expression (default is a
    /// glob(7) pattern).
    pub fn regex(mut self) -> Self {
        self.regex = true;
        self
    }
    /// `-i`: case-insensitive match.
    pub fn ignore_case(mut self) -> Self {
        self.ignore_case = true;
        self
    }
    /// `-Z`: zoom the target pane for the duration of the window mode.
    pub fn zoom(mut self) -> Self {
        self.zoom = true;
        self
    }
}

impl Command for FindWindow {
    type Reply = ();
    fn render(&self) -> String {
        let mut s = String::from("find-window");
        if self.content {
            s.push_str(" -C");
        }
        if self.name {
            s.push_str(" -N");
        }
        if self.title {
            s.push_str(" -T");
        }
        if self.regex {
            s.push_str(" -r");
        }
        if self.ignore_case {
            s.push_str(" -i");
        }
        if self.zoom {
            s.push_str(" -Z");
        }
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s.push_str(&format!(" {}", shell_quote(&self.match_string)));
        s
    }
    fn push_body_line(&mut self, _line: &str) {
        // find-window enters an interactive mode and emits no body lines; any
        // line that did arrive has no defined shape to parse, so it is ignored.
    }
    fn finish(self) -> Result<(), Error> {
        Ok(())
    }
}

// === show-buffer ========================================================

/// `show-buffer` as a typed control-mode command. Reply is the buffer's
/// contents — the `%begin..%end` body lines joined with `\n`. This is a
/// **single-buffer reply**, shaped like [`DisplayMessage`] and [`CapturePane`]:
/// body lines are accumulated verbatim in
/// [`push_body_line`](Command::push_body_line) and the [`Reply`](Command::Reply)
/// is the joined `String`.
///
/// `show-buffer [-b buffer-name]` prints a paste buffer's contents to stdout.
/// With no `-b` it prints the most recently added buffer;
/// [`buffer`](ShowBuffer::buffer) (`-b <name>`) selects a named one. A
/// nonexistent buffer is reported by tmux as a `%error` block (surfaced to the
/// caller as an [`Error`]), so the `Ok(String)` path only carries real contents.
///
/// Note: `paste-buffer` is the related command for *inserting* a buffer into a
/// pane as keyboard input — it writes to the pane's pty, not stdout, and its
/// `-p` flag toggles bracketed-paste delimiters (it does **not** print). To
/// read a buffer's text, use `show-buffer` (here) or `save-buffer -`. As of
/// tmux 3.6 `show-buffer` is **not** marked deprecated. (Alias: `showb`.)
#[derive(Default)]
pub struct ShowBuffer {
    buffer: Option<String>,
    body: Vec<String>,
}

impl ShowBuffer {
    pub fn new() -> Self {
        Self::default()
    }
    /// `-b buffer-name`: select a named buffer. If omitted, tmux shows the most
    /// recently added buffer.
    pub fn buffer(mut self, buffer: impl Into<String>) -> Self {
        self.buffer = Some(buffer.into());
        self
    }
}

impl Command for ShowBuffer {
    type Reply = String;
    fn render(&self) -> String {
        let mut s = String::from("show-buffer");
        if let Some(b) = self.buffer.as_ref() {
            s.push_str(&format!(" -b {}", shell_quote(b)));
        }
        s
    }
    fn push_body_line(&mut self, line: &str) {
        self.body.push(line.to_string());
    }
    fn finish(self) -> Result<String, Error> {
        Ok(self.body.join("\n"))
    }
}

// === has-session ========================================================

/// `has-session` as a typed control-mode command.
///
/// **This command produces no stdout.** `has-session` checks whether a session
/// exists and signals the result purely through success-vs-`%error`: a found
/// session completes the `%begin..%end` block empty (ok), a missing one yields
/// `%error can't find session: …` (surfaced to the caller as an [`Error`]). The
/// typed [`Reply`](Command::Reply) is therefore `()` — the idiomatic `?` / match
/// on [`execute`](crate::control_mode::ControlSession::execute) carries the
/// "does not exist" case, mirroring [`FindWindow`].
///
/// [`target`](HasSession::target) (`-t`) is a *session* target; if omitted,
/// tmux resolves against the current session (in control mode, the attached
/// one). See tmux's `cmd-new-session.c` (`cmd_has_session_entry`). (Alias:
/// `has`.)
#[derive(Default)]
pub struct HasSession {
    target: Option<String>,
}

impl HasSession {
    pub fn new() -> Self {
        Self::default()
    }
    /// `-t target-session`: the session whose existence is being checked. If
    /// omitted, tmux checks the current session.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

impl Command for HasSession {
    type Reply = ();
    fn render(&self) -> String {
        let mut s = String::from("has-session");
        if let Some(t) = self.target.as_ref() {
            s.push_str(&format!(" -t {}", shell_quote(t)));
        }
        s
    }
    fn push_body_line(&mut self, _line: &str) {
        // has-session emits no body; success vs %error is the whole signal.
    }
    fn finish(self) -> Result<(), Error> {
        Ok(())
    }
}

