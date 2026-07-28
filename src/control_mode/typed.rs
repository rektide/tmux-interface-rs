//! Typed control-mode commands: [`Command`] impls that render a fixed
//! `#{q:...}` format and parse the `%begin..%end` body into focused reply
//! types with [`shlex`].
//!
//! Why `#{q:...}` + shlex rather than a custom separator: tmux's `q:` format
//! modifier shell-quotes each value, and joining fields with a space lets us
//! parse the whole body line with one `shlex::split` call — which correctly
//! handles values containing the separator, spaces, or shell metacharacters.
//! Splitting on a literal `|`/tab would silently corrupt on a value that
//! contained it.
//!
//! These reply types are deliberately focused (the fields each command
//! queries). The crate's [`variables`](crate::variables) layer (`Pane`,
//! `Session`, …) is the full-fat alternative for the default `list-*` format
//! and its own parsing model.

use crate::Error;

use super::command::Command;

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
            pane_pid: fields.get(5).and_then(|s| s.parse().ok()),
        });
    }
    fn finish(self) -> Result<Vec<Pane>, Error> {
        Ok(self.panes)
    }
}

/// One session, as reported by [`ListSessions`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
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
            window_active: fields[3] == "1",
            window_panes: fields
                .get(4)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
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
            client_pid: fields
                .get(3)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
            client_control_mode: fields.get(4).is_some_and(|s| *s == "1"),
            client_width: fields
                .get(5)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
            client_height: fields
                .get(6)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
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
            buffer_size: fields
                .get(1)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
            buffer_created: fields
                .get(2)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse().ok()),
        });
    }
    fn finish(self) -> Result<Vec<Buffer>, Error> {
        Ok(self.buffers)
    }
}
