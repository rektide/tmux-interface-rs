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
