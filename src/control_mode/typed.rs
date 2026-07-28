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
//! - **Default-output parsing** (`ShowOptions`, `ListKeys`): some commands
//!   reject `-F`, so we parse their native `name value` / `bind-key -T …`
//!   output directly.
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
/// `show-options` does **not** support `-F`, so this parses the default
/// `name value` output. tmux shell-quotes multi-word values (e.g.
/// `default-command "echo hi there"`), so the whole line is run through
/// `shlex::split`: field 0 is the name, the remaining fields re-joined with a
/// single space are the unquoted value. Scope flags select which option table
/// is queried:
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
