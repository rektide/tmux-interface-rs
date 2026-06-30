//! Fixture-based tests for the sans-IO control-mode core. No tmux required.

use std::any::Any;

use super::command::{BodySink, Command, Handler, Interest, NoopHandler, RawCommand};
use super::notification::{Notification, NotificationSet};
use super::output::decode_octal;
use super::parser::{Parser, PumpStatus};

use crate::Error;

// --- helpers ------------------------------------------------------------

#[derive(Default)]
struct CaptureHandler {
    notifications: Vec<Notification>,
    outputs: Vec<String>, // pane_id + decoded-as-utf8-lossy, for easy assertion
}

impl Handler for CaptureHandler {
    fn on_notification(&mut self, n: Notification) {
        self.notifications.push(n);
    }
    fn on_output(&mut self, o: super::output::PaneOutput) {
        self.outputs.push(format!(
            "{}:{}",
            o.pane_id,
            String::from_utf8_lossy(&o.data)
        ));
    }
}

struct CaptureSink {
    lines: Vec<String>,
    reply: Option<Result<Box<dyn Any + Send>, Error>>,
}

impl CaptureSink {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            reply: None,
        }
    }
}

impl BodySink for CaptureSink {
    fn push_line(&mut self, line: &str) {
        self.lines.push(line.to_string());
    }
    fn finish_ok(&mut self) {
        let lines = std::mem::take(&mut self.lines);
        self.reply = Some(Ok(Box::new(lines)));
    }
    fn finish_err(&mut self, error: Error) {
        self.reply = Some(Err(error));
    }
    fn take_reply(&mut self) -> Option<Result<Box<dyn Any + Send>, Error>> {
        self.reply.take()
    }
}

fn pump(parser: &mut Parser, interest: &Interest, handler: &mut dyn Handler, line: &str) {
    parser.pump_line(line, interest, handler);
}

// --- octal decode -------------------------------------------------------

#[test]
fn decode_octal_passthrough_without_escapes() {
    assert_eq!(decode_octal(b"hello world"), b"hello world".to_vec());
}

#[test]
fn decode_octal_control_chars() {
    // CR LF = \015 \012
    assert_eq!(decode_octal(b"a\\015\\012b"), b"a\r\nb".to_vec());
}

#[test]
fn decode_octal_backslash_is_134() {
    // A literal backslash in pane output is sent as \134 (= 0x5c).
    assert_eq!(decode_octal(b"x\\134y"), b"x\\y".to_vec());
}

#[test]
fn decode_octal_utf8_passes_through() {
    // 'é' = 0xC3 0xA9 — neither byte is '\' (< 0x80), so verbatim.
    assert_eq!(decode_octal("é".as_bytes()), b"\xC3\xA9".to_vec());
}

#[test]
fn decode_octal_truncated_escape_preserved() {
    // A backslash not followed by three octal digits is kept literally.
    assert_eq!(decode_octal(b"a\\5b"), b"a\\5b".to_vec());
    assert_eq!(decode_octal(b"end\\"), b"end\\".to_vec());
}

// --- interest short-circuit + routing -----------------------------------

#[test]
#[cfg(feature = "tmux_1_8")]
fn notification_routed_when_interested() {
    let mut parser = Parser::new();
    let interest = Interest {
        output: false,
        notifications: NotificationSet::WINDOW_RENAMED,
    };
    let mut h = CaptureHandler::default();
    pump(
        &mut parser,
        &interest,
        &mut h,
        "%window-renamed @0 my name",
    );
    assert_eq!(h.notifications.len(), 1);
    assert!(matches!(
        &h.notifications[0],
        Notification::WindowRenamed { window_id, name }
        if window_id == "@0" && name == "my name"
    ));
    assert!(h.outputs.is_empty());
}

#[test]
#[cfg(feature = "tmux_1_8")]
fn notification_skipped_when_not_interested() {
    let mut parser = Parser::new();
    // Interest selects a different flag.
    let interest = Interest {
        output: false,
        notifications: NotificationSet::WINDOW_CLOSE,
    };
    let mut h = CaptureHandler::default();
    pump(&mut parser, &interest, &mut h, "%window-renamed @0 x");
    assert!(h.notifications.is_empty(), "unwanted notification must not be routed");
}

#[test]
#[cfg(feature = "tmux_1_8")]
fn output_skipped_when_not_interested() {
    let mut parser = Parser::new();
    let interest = Interest::default(); // output: false
    let mut h = CaptureHandler::default();
    pump(&mut parser, &interest, &mut h, "%output %1 hello\\015\\012");
    assert!(h.outputs.is_empty());
}

#[test]
#[cfg(feature = "tmux_1_8")]
fn output_routed_and_decoded_when_interested() {
    let mut parser = Parser::new();
    let interest = Interest {
        output: true,
        notifications: NotificationSet::empty(),
    };
    let mut h = CaptureHandler::default();
    pump(&mut parser, &interest, &mut h, "%output %1 hello\\015\\012");
    assert_eq!(h.outputs, vec!["%1:hello\r\n".to_string()]);
}

// --- block / reply routing ----------------------------------------------

#[test]
#[cfg(feature = "tmux_1_8")]
fn block_body_streams_into_inflight_command() {
    let mut parser = Parser::new();
    parser.set_inflight(Box::new(CaptureSink::new()));
    let interest = Interest::default();
    let mut h = NoopHandler;

    assert_eq!(
        parser.pump_line("%begin 1700000000 1 1", &interest, &mut h),
        PumpStatus::Continue
    );
    assert_eq!(
        parser.pump_line("0|tmux|%0|tmux", &interest, &mut h),
        PumpStatus::Continue
    );
    assert_eq!(
        parser.pump_line("1|vim|%1|vim", &interest, &mut h),
        PumpStatus::Continue
    );
    assert_eq!(
        parser.pump_line("%end 1700000000 1 1", &interest, &mut h),
        PumpStatus::BlockFinished
    );

    let reply = parser
        .take_reply()
        .expect("reply should be ready")
        .expect("block should be ok");
    let lines = *reply
        .downcast::<Vec<String>>()
        .expect("reply should be Vec<String>");
    assert_eq!(
        lines,
        vec!["0|tmux|%0|tmux".to_string(), "1|vim|%1|vim".to_string()]
    );
}

#[test]
#[cfg(feature = "tmux_1_8")]
fn block_error_finishes_sink_with_error() {
    let mut parser = Parser::new();
    parser.set_inflight(Box::new(CaptureSink::new()));
    let interest = Interest::default();
    let mut h = NoopHandler;
    parser.pump_line("%begin 1700000000 1 1", &interest, &mut h);
    parser.pump_line("parse error: nope", &interest, &mut h);
    assert_eq!(
        parser.pump_line("%error 1700000000 1 1", &interest, &mut h),
        PumpStatus::BlockFinished
    );
    let result = parser.take_reply().expect("reply present");
    assert!(result.is_err(), "%error must produce an error reply");
}

#[test]
#[cfg(feature = "tmux_1_8")]
fn exit_line_yields_exit_status() {
    let mut parser = Parser::new();
    let interest = Interest::default();
    let mut h = NoopHandler;
    assert_eq!(
        parser.pump_line("%exit bye", &interest, &mut h),
        PumpStatus::Exit(Some("bye".to_string()))
    );
    assert_eq!(
        parser.pump_line("%exit", &interest, &mut h),
        PumpStatus::Exit(None)
    );
}

// --- a couple of multi-field notifications ------------------------------

#[test]
#[cfg(feature = "tmux_1_8")]
fn session_changed_parsed() {
    let mut parser = Parser::new();
    let interest = Interest {
        output: false,
        notifications: NotificationSet::SESSION_CHANGED,
    };
    let mut h = CaptureHandler::default();
    pump(&mut parser, &interest, &mut h, "%session-changed $0 main");
    assert!(matches!(
        &h.notifications[0],
        Notification::SessionChanged { session_id, name }
        if session_id == "$0" && name == "main"
    ));
}

// --- RawCommand ---------------------------------------------------------

#[test]
fn raw_command_collects_body_lines() {
    let mut cmd = RawCommand::new("list-sessions");
    assert_eq!(cmd.render(), "list-sessions");
    cmd.push_body_line("0: main (1 wins)");
    cmd.push_body_line("1: other (2 wins)");
    let reply = cmd.finish().unwrap();
    assert_eq!(
        reply,
        vec!["0: main (1 wins)".to_string(), "1: other (2 wins)".to_string()]
    );
}
