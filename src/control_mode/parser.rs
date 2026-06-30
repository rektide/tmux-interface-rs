//! Sans-IO line dispatcher: combined framing + parse in a single pass with no
//! intermediate `Frame` enum. Each line is routed by its leading token straight
//! to its one consumer — a [`Handler`] method for unsolicited events, or the
//! in-flight [`BodySink`] for a block's body — so nothing is parsed twice and
//! no generic wrapper is allocated for notifications/output.

use crate::Error;

use super::command::{BodySink, Handler, Interest};
use super::constants::*;
use super::notification::{Notification, NotificationSet};
use super::output::{decode_octal, PaneOutput};

/// Outcome of feeding one line to [`Parser::pump_line`].
#[derive(Debug, PartialEq, Eq)]
pub enum PumpStatus {
    /// Line consumed; nothing structural happened.
    Continue,
    /// A `%begin..%end`/`%error` block just completed — call [`Parser::take_reply`].
    BlockFinished,
    /// `%exit` seen (with optional reason). The session should stop.
    Exit(Option<String>),
}

/// One-line parser state machine. Holds the current block state and the
/// in-flight command (if any) so the body lines stream straight into it.
#[derive(Default)]
pub struct Parser {
    in_block: bool,
    inflight: Option<Box<dyn BodySink + Send>>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install the command awaiting the next `%begin..%end` block. Must be set
    /// before the command is sent so the parser knows what reply to expect.
    pub fn set_inflight(&mut self, sink: Box<dyn BodySink + Send>) {
        self.inflight = Some(sink);
    }

    /// Whether no command is currently awaiting its block. The transport uses
    /// this to avoid overwriting an in-flight slot before its block completes.
    pub fn inflight_free(&self) -> bool {
        self.inflight.is_none()
    }

    /// Drop an in-flight command without its block (used on transport errors).
    pub fn clear_inflight(&mut self) {
        self.inflight = None;
    }

    /// Retrieve the reply of a finished block (if any). The sink is consumed.
    pub fn take_reply(
        &mut self,
    ) -> Option<Result<Box<dyn std::any::Any + Send>, Error>> {
        let reply = self.inflight.as_mut()?.take_reply();
        if reply.is_some() {
            self.inflight = None;
        }
        reply
    }

    /// Feed one line (without the trailing newline). Notifications and output
    /// are dispatched to `handler` when `interest` selects them; block body
    /// lines are pushed to the in-flight [`BodySink`].
    pub fn pump_line(
        &mut self,
        line: &str,
        interest: &Interest,
        handler: &mut dyn Handler,
    ) -> PumpStatus {
        if self.in_block {
            return self.pump_block_line(line);
        }

        #[cfg(feature = "tmux_1_8")]
        if line.starts_with(OUTPUT_BLOCK_BEGIN) {
            self.in_block = true;
            return PumpStatus::Continue;
        }
        #[cfg(feature = "tmux_1_8")]
        if line.starts_with(NOTIFICATION_EXIT) {
            let reason = line
                .split_once(' ')
                .map(|(_, rest)| rest.to_string());
            return PumpStatus::Exit(reason);
        }

        #[cfg(feature = "tmux_1_8")]
        if interest.output {
            if let Some(output) = parse_output(line) {
                handler.on_output(output);
                return PumpStatus::Continue;
            }
        }
        #[cfg(all(feature = "tmux_3_2", feature = "tmux_1_8"))]
        if interest.output {
            if let Some(output) = parse_extended_output(line) {
                handler.on_output(output);
                return PumpStatus::Continue;
            }
        }

        if let Some((notification, flag)) = parse_notification(line) {
            if interest.notifications.contains(flag) {
                handler.on_notification(notification);
            }
            return PumpStatus::Continue;
        }

        PumpStatus::Continue
    }

    fn pump_block_line(&mut self, line: &str) -> PumpStatus {
        #[cfg(feature = "tmux_1_8")]
        if line.starts_with(OUTPUT_BLOCK_END) {
            self.in_block = false;
            if let Some(cmd) = self.inflight.as_mut() {
                cmd.finish_ok();
            }
            return PumpStatus::BlockFinished;
        }
        #[cfg(feature = "tmux_1_8")]
        if line.starts_with(OUTPUT_BLOCK_ERROR) {
            self.in_block = false;
            if let Some(cmd) = self.inflight.as_mut() {
                cmd.finish_err(Error::Tmux(line.to_string()));
            }
            return PumpStatus::BlockFinished;
        }
        if let Some(cmd) = self.inflight.as_mut() {
            cmd.push_line(line);
        }
        PumpStatus::Continue
    }
}

// --- output parsing -----------------------------------------------------

#[cfg(feature = "tmux_1_8")]
fn parse_output(line: &str) -> Option<PaneOutput> {
    let rest = line.strip_prefix(NOTIFICATION_OUTPUT)?;
    let rest = rest.strip_prefix(' ')?;
    let mut parts = rest.splitn(2, ' ');
    let pane_id = parts.next()?.to_string();
    let value = parts.next().unwrap_or("");
    Some(PaneOutput {
        pane_id,
        data: decode_octal(value.as_bytes()),
    })
}

#[cfg(feature = "tmux_3_2")]
fn parse_extended_output(line: &str) -> Option<PaneOutput> {
    // `%extended-output pane-id age ... : value`
    let rest = line.strip_prefix(NOTIFICATION_EXTENDED_OUTPUT)?;
    let rest = rest.strip_prefix(' ')?;
    let (head, value) = rest.split_once(" : ")?;
    let pane_id = head.split(' ').next()?.to_string();
    Some(PaneOutput {
        pane_id,
        data: decode_octal(value.as_bytes()),
    })
}

// --- notification parsing -----------------------------------------------

/// Parse a notification line into its typed value plus the interest flag that
/// governs it. Returns `None` for non-notification lines.
fn parse_notification(line: &str) -> Option<(Notification, NotificationSet)> {
    // Split off the (first) tag token; keep the rest for field extraction.
    let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));

    match tag {
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_SESSION_CHANGED => {
            let mut p = rest.split(' ');
            Some((
                Notification::SessionChanged {
                    session_id: p.next().unwrap_or("").to_string(),
                    name: p.next().unwrap_or("").to_string(),
                },
                NotificationSet::SESSION_CHANGED,
            ))
        }
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_SESSION_RENAMED => Some((
            Notification::SessionRenamed(rest.to_string()),
            NotificationSet::SESSION_RENAMED,
        )),
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_SESSIONS_CHANGED => {
            Some((Notification::SessionsChanged, NotificationSet::SESSIONS_CHANGED))
        }
        #[cfg(feature = "tmux_2_5")]
        NOTIFICATION_SESSION_WINDOW_CHANGED => {
            let mut p = rest.split(' ');
            Some((
                Notification::SessionWindowChanged {
                    session_id: p.next().unwrap_or("").to_string(),
                    window_id: p.next().unwrap_or("").to_string(),
                },
                NotificationSet::SESSION_WINDOW_CHANGED,
            ))
        }
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_WINDOW_ADD => Some((
            Notification::WindowAdd(rest.to_string()),
            NotificationSet::WINDOW_ADD,
        )),
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_WINDOW_CLOSE => Some((
            Notification::WindowClose(rest.to_string()),
            NotificationSet::WINDOW_CLOSE,
        )),
        #[cfg(feature = "tmux_2_5")]
        NOTIFICATION_WINDOW_PANE_CHANGED => {
            let mut p = rest.split(' ');
            Some((
                Notification::WindowPaneChanged {
                    window_id: p.next().unwrap_or("").to_string(),
                    pane_id: p.next().unwrap_or("").to_string(),
                },
                NotificationSet::WINDOW_PANE_CHANGED,
            ))
        }
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_WINDOW_RENAMED => {
            let (window_id, name) = rest.split_once(' ').unwrap_or((rest, ""));
            Some((
                Notification::WindowRenamed {
                    window_id: window_id.to_string(),
                    name: name.to_string(),
                },
                NotificationSet::WINDOW_RENAMED,
            ))
        }
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_UNLINKED_WINDOW_ADD => Some((
            Notification::UnlinkedWindowAdd(rest.to_string()),
            NotificationSet::UNLINKED_WINDOW_ADD,
        )),
        #[cfg(feature = "tmux_3_3")]
        NOTIFICATION_UNLINKED_WINDOW_CLOSE => Some((
            Notification::UnlinkedWindowClose(rest.to_string()),
            NotificationSet::UNLINKED_WINDOW_CLOSE,
        )),
        #[cfg(feature = "tmux_3_3")]
        NOTIFICATION_UNLINKED_WINDOW_RENAMED => Some((
            Notification::UnlinkedWindowRenamed(rest.to_string()),
            NotificationSet::UNLINKED_WINDOW_RENAMED,
        )),
        #[cfg(feature = "tmux_1_8")]
        NOTIFICATION_LAYOUT_CHANGE => {
            let mut p = rest.split(' ');
            let window_id = p.next().unwrap_or("").to_string();
            let window_layout = p.next().unwrap_or("").to_string();
            #[cfg(feature = "tmux_2_2")]
            {
                let window_visible_layout = p.next().unwrap_or("").to_string();
                let window_flags = p.next().unwrap_or("").to_string();
                Some((
                    Notification::LayoutChange {
                        window_id,
                        window_layout,
                        window_visible_layout,
                        window_flags,
                    },
                    NotificationSet::LAYOUT_CHANGE,
                ))
            }
            #[cfg(not(feature = "tmux_2_2"))]
            Some((
                Notification::LayoutChange {
                    window_id,
                    window_layout,
                },
                NotificationSet::LAYOUT_CHANGE,
            ))
        }
        #[cfg(feature = "tmux_2_4")]
        NOTIFICATION_CLIENT_SESSION_CHANGED => {
            let mut p = rest.split(' ');
            Some((
                Notification::ClientSessionChanged {
                    client: p.next().unwrap_or("").to_string(),
                    session_id: p.next().unwrap_or("").to_string(),
                    name: p.next().unwrap_or("").to_string(),
                },
                NotificationSet::CLIENT_SESSION_CHANGED,
            ))
        }
        #[cfg(feature = "tmux_3_2")]
        NOTIFICATION_CLIENT_DETACHED => Some((
            Notification::ClientDetached(rest.to_string()),
            NotificationSet::CLIENT_DETACHED,
        )),
        #[cfg(feature = "tmux_2_5")]
        NOTIFICATION_PANE_MODE_CHANGED => Some((
            Notification::PaneModeChanged(rest.to_string()),
            NotificationSet::PANE_MODE_CHANGED,
        )),
        #[cfg(feature = "tmux_3_2")]
        NOTIFICATION_PAUSE => Some((
            Notification::Pause(rest.to_string()),
            NotificationSet::PAUSE,
        )),
        #[cfg(feature = "tmux_3_2")]
        NOTIFICATION_CONTINUE => Some((
            Notification::Continue(rest.to_string()),
            NotificationSet::CONTINUE,
        )),
        #[cfg(feature = "tmux_3_2")]
        NOTIFICATION_SUBSCRIPTION_CHANGED => {
            let mut p = rest.split(' ');
            Some((
                Notification::SubscriptionChanged {
                    name: p.next().unwrap_or("").to_string(),
                    session_id: p.next().unwrap_or("").to_string(),
                    window_id: p.next().unwrap_or("").to_string(),
                    window_index: p.next().unwrap_or("").to_string(),
                },
                NotificationSet::SUBSCRIPTION_CHANGED,
            ))
        }
        #[cfg(feature = "tmux_3_4")]
        NOTIFICATION_PASTE_BUFFER_CHANGED => Some((
            Notification::PasteBufferChanged(rest.to_string()),
            NotificationSet::PASTE_BUFFER_CHANGED,
        )),
        #[cfg(feature = "tmux_3_4")]
        NOTIFICATION_PASTE_BUFFER_DELETED => Some((
            Notification::PasteBufferDeleted(rest.to_string()),
            NotificationSet::PASTE_BUFFER_DELETED,
        )),
        #[cfg(feature = "tmux_3_4")]
        NOTIFICATION_CONFIG_ERROR => Some((
            Notification::ConfigError(rest.to_string()),
            NotificationSet::CONFIG_ERROR,
        )),
        _ => None,
    }
}
