//! The command/reply model plus the unsolicited-stream seam.
//!
//! [`Command`] renders to a tmux command line and parses its `%begin..%end`
//! body into a typed reply, streamed one line at a time (no intermediate body
//! buffer). [`Interest`] and [`Handler`] cover the *unsolicited* stream —
//! notifications and pane output. Blocks (replies) are never surfaced as
//! events; they are returned to the [`Command`] issuer, so there is no
//! `on_block`.

use crate::Error;

use super::notification::{Notification, NotificationSet};
use super::output::PaneOutput;

/// A tmux command and its typed reply parser.
///
/// Body lines are fed one at a time via [`push_body_line`](Command::push_body_line)
/// as the `%begin..%end` block streams in, then [`finish`](Command::finish)
/// produces the typed reply. Because the parser sees the lines directly, there
/// is no allocated body intermediate — the only allocation is the reply itself.
pub trait Command: Sized {
    /// The fully-parsed reply type.
    type Reply;

    /// Render the command line to send to the control client's stdin.
    fn render(&self) -> String;

    /// Feed one body line (between `%begin` and `%end`/`%error`).
    fn push_body_line(&mut self, line: &str);

    /// Consume accumulated state and produce the typed reply (or an error).
    fn finish(self) -> Result<Self::Reply, Error>;
}

/// Type-erased in-flight command. The (non-generic) [`Parser`] drives this
/// without knowing `C`; a session wraps a [`Command`] in an `ErasedCommand`
/// (see the transport layer) so body lines can be pushed across the type
/// boundary and the typed reply retrieved when the block completes.
///
/// [`Parser`]: super::parser::Parser
pub trait BodySink {
    fn push_line(&mut self, line: &str);
    fn finish_ok(&mut self);
    fn finish_err(&mut self, error: Error);
    /// Take the stashed reply, if the block has finished. Once taken, the sink
    /// is spent.
    fn take_reply(&mut self) -> Option<Result<Box<dyn std::any::Any + Send>, Error>>;
}

/// A generic command that returns its raw body lines verbatim. Useful when no
/// typed reply parser is (yet) implemented for a command, or for fire-and-forget
/// commands whose body you only want to check for `%error`.
#[derive(Default)]
pub struct RawCommand {
    cmd: String,
    body: Vec<String>,
}

impl RawCommand {
    pub fn new(cmd: impl Into<String>) -> Self {
        Self {
            cmd: cmd.into(),
            body: Vec::new(),
        }
    }
}

impl Command for RawCommand {
    type Reply = Vec<String>;
    fn render(&self) -> String {
        self.cmd.clone()
    }
    fn push_body_line(&mut self, line: &str) {
        self.body.push(line.to_string());
    }
    fn finish(self) -> Result<Vec<String>, Error> {
        Ok(self.body)
    }
}

/// What the consumer wants from the unsolicited stream. Blocks (replies) are
/// not part of this — you always get blocks for commands you execute.
#[derive(Debug, Clone, Copy)]
pub struct Interest {
    /// Govern `%output` / `%extended-output`. When `false`, the session should
    /// set tmux's `no-output` flag and the parser skips them entirely (no
    /// decode, no allocation).
    pub output: bool,
    /// Which notification kinds to surface via [`Handler::on_notification`].
    pub notifications: NotificationSet,
}

impl Default for Interest {
    fn default() -> Self {
        Self {
            output: false,
            notifications: NotificationSet::empty(),
        }
    }
}

impl Interest {
    /// Surface everything: all notifications and pane output.
    pub fn all() -> Self {
        Self {
            output: true,
            notifications: NotificationSet::all(),
        }
    }

    /// Surface all notifications, no pane output.
    pub fn notifications_only() -> Self {
        Self {
            output: false,
            notifications: NotificationSet::all(),
        }
    }
}

/// Receiver for unsolicited control-mode events, called from the pump as the
/// parser dispatches each line. Both methods receive fully-parsed values — no
/// intermediate forms leave the parser.
pub trait Handler {
    fn on_notification(&mut self, notification: Notification);
    fn on_output(&mut self, output: PaneOutput);
}

/// A no-op [`Handler`]; useful as a default and for command-only sessions.
#[derive(Default)]
pub struct NoopHandler;

impl Handler for NoopHandler {
    fn on_notification(&mut self, _: Notification) {}
    fn on_output(&mut self, _: PaneOutput) {}
}
