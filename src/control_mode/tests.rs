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
    pump(&mut parser, &interest, &mut h, "%window-renamed @0 my name");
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
    assert!(
        h.notifications.is_empty(),
        "unwanted notification must not be routed"
    );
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
        vec![
            "0: main (1 wins)".to_string(),
            "1: other (2 wins)".to_string()
        ]
    );
}

// --- live session (requires tmux; run with --ignored) -------------------

#[cfg(feature = "control_mode")]
fn tmux_available() -> bool {
    std::process::Command::new("tmux")
        .arg("-V")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn control_session_executes_command() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-cm-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating detached session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let reply: Vec<String> = cs
        .execute(RawCommand::new("display-message -p '#{session_id}'"))
        .unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(
        !reply.is_empty(),
        "display-message should produce a body line"
    );
    assert!(
        reply[0].starts_with('$'),
        "session id should start with '$': {reply:?}"
    );
}

// --- typed commands: shlex round-trip -----------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_panes_parses_quoted_fields() {
    use super::typed::ListPanes;

    // A spaced window name and a spaced path: tmux's #{q:...} single-quotes
    // them, and shlex must recover the original values.
    let line = "%0 1 'my win' vim '/home/my dir' 4242";
    let mut cmd = ListPanes::new();
    cmd.push_body_line(line);
    let panes = cmd.finish().unwrap();
    assert_eq!(panes.len(), 1);
    let p = &panes[0];
    assert_eq!(p.pane_id, "%0");
    assert_eq!(p.window_index, "1");
    assert_eq!(p.window_name, "my win");
    assert_eq!(p.current_command, "vim");
    assert_eq!(p.current_path, "/home/my dir");
    assert_eq!(p.pane_pid, Some(4242));
}

#[test]
#[cfg(feature = "control_mode")]
fn list_panes_parses_bare_fields() {
    use super::typed::ListPanes;

    let mut cmd = ListPanes::new();
    cmd.push_body_line("%0 0 main zsh /home/x 100");
    cmd.push_body_line("%1 0 main vim /home/x 101");
    let panes = cmd.finish().unwrap();
    assert_eq!(panes.len(), 2);
    assert_eq!(panes[0].current_command, "zsh");
    assert_eq!(panes[1].current_command, "vim");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_panes_render_is_stable() {
    use super::typed::ListPanes;

    let cmd = ListPanes::new();
    let rendered = cmd.render();
    assert!(rendered.starts_with("list-panes -s -F "), "{rendered}");
    // the format must carry the q: modifier so values get shell-quoted
    assert!(rendered.contains("#{q:pane_id}"), "{rendered}");

    let with_target = ListPanes::new().target("$3").render();
    // shlex quotes the `$` (defensively), so check the value is carried,
    // not an exact literal.
    assert!(with_target.contains("-t "), "{with_target}");
    assert!(with_target.contains("$3"), "{with_target}");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_sessions_parses() {
    use super::typed::ListSessions;

    let mut cmd = ListSessions::new();
    cmd.push_body_line("$0 main");
    cmd.push_body_line("$1 'other name'");
    let sessions = cmd.finish().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].session_id, "$0");
    assert_eq!(sessions[1].session_name, "other name");
}

#[test]
#[cfg(feature = "control_mode")]
fn display_message_collects_body() {
    use super::typed::DisplayMessage;

    let mut cmd = DisplayMessage::new("#{session_id}");
    cmd.push_body_line("$0");
    assert_eq!(cmd.finish().unwrap(), "$0");
    // render quotes the argument.
    let cmd2 = DisplayMessage::new("hello world");
    assert_eq!(cmd2.render(), "display-message -p 'hello world'");
}

// --- live typed command (requires tmux; run with --ignored) -------------

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_panes_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ListPanes;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-typed-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let spaced_window = format!("my win {}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    // a spaced window name round-trips through #{q:window_name} + shlex
    let renamed = StdCommand::new("tmux")
        .args(["-L", &sock, "rename-window", "-t", &session, &spaced_window])
        .status()
        .unwrap()
        .success();
    assert!(renamed, "renaming window");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let panes = cs.execute(ListPanes::new()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(!panes.is_empty(), "expected at least one pane: {panes:?}");
    // the spaced name must survive quoting intact
    assert!(
        panes.iter().all(|p| p.window_name == spaced_window),
        "spaced window name must survive quoting: {panes:?}"
    );
}

// --- typed commands: list-windows ---------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_windows_parses_quoted_fields() {
    use super::typed::ListWindows;

    // A spaced window name: tmux's #{q:window_name} single-quotes it.
    let line = "@0 1 'my win' 1 2 $3";
    let mut cmd = ListWindows::new();
    cmd.push_body_line(line);
    let windows = cmd.finish().unwrap();
    assert_eq!(windows.len(), 1);
    let w = &windows[0];
    assert_eq!(w.window_id, "@0");
    assert_eq!(w.window_index, "1");
    assert_eq!(w.window_name, "my win");
    assert!(w.window_active);
    assert_eq!(w.window_panes, Some(2));
    assert_eq!(w.session_id, "$3");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_windows_parses_inactive_row() {
    use super::typed::ListWindows;

    let mut cmd = ListWindows::new();
    cmd.push_body_line("@0 0 main 0 1 $0");
    cmd.push_body_line("@1 1 other 1 1 $0");
    let windows = cmd.finish().unwrap();
    assert_eq!(windows.len(), 2);
    assert!(!windows[0].window_active);
    assert!(windows[1].window_active);
    assert_eq!(windows[0].session_id, "$0");
    assert_eq!(windows[1].session_id, "$0");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_windows_render_is_stable() {
    use super::typed::ListWindows;

    let rendered = ListWindows::new().render();
    assert!(rendered.starts_with("list-windows -F "), "{rendered}");
    assert!(rendered.contains("#{q:window_id}"), "{rendered}");

    let with_target = ListWindows::new().target("$3").render();
    assert!(with_target.contains("-t "), "{with_target}");
    assert!(with_target.contains("$3"), "{with_target}");
    assert!(!with_target.contains(" -a"), "{with_target}");

    let all = ListWindows::new().all_sessions().render();
    assert!(all.contains(" -a"), "{all}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_windows_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ListWindows;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-lw-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let spaced_window = format!("my win {}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    let renamed = StdCommand::new("tmux")
        .args(["-L", &sock, "rename-window", "-t", &session, &spaced_window])
        .status()
        .unwrap()
        .success();
    assert!(renamed, "renaming window");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let windows = cs.execute(ListWindows::new().target(&session)).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(
        !windows.is_empty(),
        "expected at least one window: {windows:?}"
    );
    assert!(
        windows.iter().all(|w| w.window_name == spaced_window),
        "spaced window name must survive quoting: {windows:?}"
    );
    // session_id always resolves, even without -a
    assert!(
        windows.iter().all(|w| !w.session_id.is_empty()),
        "session_id must be populated: {windows:?}"
    );
}

// --- typed commands: list-clients ---------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_clients_parses_quoted_fields() {
    use super::typed::ListClients;

    // Tab-separated; spaced session name lives in one field.
    let line = "/dev/pts/0\t/dev/pts/0\tmy session\t1234\t1\t80\t24";
    let mut cmd = ListClients::new();
    cmd.push_body_line(line);
    let clients = cmd.finish().unwrap();
    assert_eq!(clients.len(), 1);
    let c = &clients[0];
    assert_eq!(c.client_name, "/dev/pts/0");
    assert_eq!(c.client_tty, "/dev/pts/0");
    assert_eq!(c.client_session, "my session");
    assert_eq!(c.client_pid, Some(1234));
    assert!(c.client_control_mode);
    assert_eq!(c.client_width, Some(80));
    assert_eq!(c.client_height, Some(24));
}

#[test]
#[cfg(feature = "control_mode")]
fn list_clients_parses_empty_tty_for_control_client() {
    use super::typed::ListClients;

    // Control-mode clients have no real TTY → empty client_tty. Tab separator
    // keeps alignment; space+shlex would collapse it.
    let line = "client-42\t\ts0\t4242\t1\t80\t";
    let mut cmd = ListClients::new();
    cmd.push_body_line(line);
    let clients = cmd.finish().unwrap();
    assert_eq!(clients.len(), 1);
    let c = &clients[0];
    assert_eq!(c.client_name, "client-42");
    assert_eq!(c.client_tty, "");
    assert_eq!(c.client_session, "s0");
    assert_eq!(c.client_pid, Some(4242));
    assert!(c.client_control_mode);
    assert_eq!(c.client_width, Some(80));
    assert_eq!(c.client_height, None);
}

#[test]
#[cfg(feature = "control_mode")]
fn list_clients_parses_minimal_row() {
    use super::typed::ListClients;

    // Older tmux may leave pid/control_mode/width/height empty.
    let line = "client0\t/dev/pts/1\ts0\t\t0\t\t";
    let mut cmd = ListClients::new();
    cmd.push_body_line(line);
    let clients = cmd.finish().unwrap();
    assert_eq!(clients.len(), 1);
    let c = &clients[0];
    assert_eq!(c.client_name, "client0");
    assert_eq!(c.client_session, "s0");
    assert!(!c.client_control_mode);
    assert_eq!(c.client_pid, None);
}

#[test]
#[cfg(feature = "control_mode")]
fn list_clients_render_is_stable() {
    use super::typed::ListClients;

    let rendered = ListClients::new().render();
    assert!(rendered.starts_with("list-clients -F "), "{rendered}");
    assert!(rendered.contains("#{client_name}"), "{rendered}");
    // tab separator, not space-delimited #{q:}
    assert!(
        rendered.contains('\t'),
        "expected tab separator: {rendered}"
    );

    let with_target = ListClients::new().target("s0").render();
    assert!(with_target.contains("-t "), "{with_target}");
    assert!(with_target.contains("s0"), "{with_target}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_clients_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ListClients;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-lc-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let clients = cs.execute(ListClients::new()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(
        !clients.is_empty(),
        "expected at least one client: {clients:?}"
    );
    // The control-mode attach itself is a client in control mode — prove the
    // field round-trips.
    assert!(
        clients.iter().any(|c| c.client_control_mode),
        "at least one client should be in control mode (us): {clients:?}"
    );
}

// --- typed commands: list-buffers ---------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_buffers_parses_quoted_fields() {
    use super::typed::ListBuffers;

    // Spaced buffer name + sample: #{q:buffer_name} single-quotes it.
    let line = "'my buffer' 42 1700000000";
    let mut cmd = ListBuffers::new();
    cmd.push_body_line(line);
    let buffers = cmd.finish().unwrap();
    assert_eq!(buffers.len(), 1);
    let b = &buffers[0];
    assert_eq!(b.buffer_name, "my buffer");
    assert_eq!(b.buffer_size, Some(42));
    assert_eq!(b.buffer_created, Some(1700000000));
}

#[test]
#[cfg(feature = "control_mode")]
fn list_buffers_parses_minimal_row() {
    use super::typed::ListBuffers;

    // Older tmux may leave size/created empty.
    let mut cmd = ListBuffers::new();
    cmd.push_body_line("buf0");
    let buffers = cmd.finish().unwrap();
    assert_eq!(buffers.len(), 1);
    assert_eq!(buffers[0].buffer_name, "buf0");
    assert_eq!(buffers[0].buffer_size, None);
    assert_eq!(buffers[0].buffer_created, None);
}

#[test]
#[cfg(feature = "control_mode")]
fn list_buffers_render_is_stable() {
    use super::typed::ListBuffers;

    let rendered = ListBuffers::new().render();
    assert!(rendered.starts_with("list-buffers -F "), "{rendered}");
    assert!(rendered.contains("#{q:buffer_name}"), "{rendered}");

    let with_target = ListBuffers::new().target("s0").render();
    assert!(with_target.contains("-t "), "{with_target}");
    assert!(with_target.contains("s0"), "{with_target}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_buffers_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler, RawCommand};
    use super::session::ControlSession;
    use super::typed::ListBuffers;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-lb-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let payload = format!("tic-data-{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    // Seed a buffer through the control session so its lifecycle is serialized
    // ahead of the list-buffers block. Payload has no spaces, so no quoting.
    let _: Vec<String> = cs
        .execute(RawCommand::new(format!("set-buffer {payload}")))
        .unwrap();
    let buffers = cs.execute(ListBuffers::new()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    let ours = buffers
        .iter()
        .find(|b| b.buffer_size == Some(payload.len() as u64));
    assert!(
        ours.is_some(),
        "expected a buffer of size {}: {buffers:?}",
        payload.len()
    );
}

// --- typed commands: capture-pane ---------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn capture_pane_collects_body() {
    use super::typed::CapturePane;

    let mut cmd = CapturePane::new();
    cmd.push_body_line("hello");
    cmd.push_body_line("world");
    assert_eq!(cmd.finish().unwrap(), "hello\nworld");
}

#[test]
#[cfg(feature = "control_mode")]
fn capture_pane_render_is_stable() {
    use super::typed::CapturePane;

    // -p is always present (control mode reads capture from the body).
    let rendered = CapturePane::new().render();
    assert_eq!(rendered, "capture-pane -p");

    let rich = CapturePane::new()
        .target("%5")
        .start("-10")
        .end("-")
        .escapes()
        .join_wrap()
        .render();
    assert!(rich.starts_with("capture-pane -p "), "{rich}");
    for flag in [" -e", " -J", " -S ", " -E ", " -t "] {
        assert!(rich.contains(flag), "missing {flag:?} in: {rich}");
    }
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn capture_pane_live() {
    use std::process::{Command as StdCommand, Stdio};
    use std::time::Duration;

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::CapturePane;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-cp-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let mark = format!("TICMARK-{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sh",
            "-c",
            &format!("printf '{}\\n'; sleep 60", mark),
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    // let the pane command render before we attach + capture
    std::thread::sleep(Duration::from_millis(300));

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let captured = cs.execute(CapturePane::new().target(&session)).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(
        captured.contains(&mark),
        "capture should contain mark {:?}: {captured:?}",
        mark
    );
}

// --- typed commands: show-options ---------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn show_options_parses_simple_and_quoted_values() {
    use super::typed::ShowOptions;

    let mut cmd = ShowOptions::new();
    cmd.push_body_line("escape-time 50");
    cmd.push_body_line("default-command \"echo hi there\"");
    cmd.push_body_line("command-alias[0] split-pane=split-window");
    let opts = cmd.finish().unwrap();
    assert_eq!(opts.len(), 3);
    assert_eq!(opts[0].name, "escape-time");
    assert_eq!(opts[0].value, "50");
    // multi-word value is unquoted by shlex
    assert_eq!(opts[1].name, "default-command");
    assert_eq!(opts[1].value, "echo hi there");
    // array option name carries its index
    assert_eq!(opts[2].name, "command-alias[0]");
    assert_eq!(opts[2].value, "split-pane=split-window");
}

#[test]
#[cfg(feature = "control_mode")]
fn show_options_stamps_scope_at_finish() {
    use super::typed::ShowOptions;

    let mut cmd = ShowOptions::new().server();
    cmd.push_body_line("escape-time 50");
    let opts = cmd.finish().unwrap();
    assert_eq!(opts[0].scope, "server");

    let mut cmd = ShowOptions::new().window();
    cmd.push_body_line("mode-keys emacs");
    assert_eq!(cmd.finish().unwrap()[0].scope, "window");

    // default (no scope flag) is session
    let mut cmd = ShowOptions::new();
    cmd.push_body_line("default-command x");
    assert_eq!(cmd.finish().unwrap()[0].scope, "session");
}

#[test]
#[cfg(feature = "control_mode")]
fn show_options_render_is_stable() {
    use super::typed::ShowOptions;

    // Crucially: show-options does NOT support -F. The render must never emit one.
    let rendered = ShowOptions::new().server().render();
    assert_eq!(rendered, "show-options -s");
    assert!(
        !rendered.contains(" -F"),
        "show-options has no -F: {rendered}"
    );

    let rich = ShowOptions::new().window().global().hidden().render();
    for flag in [" -g", " -w", " -H"] {
        assert!(rich.contains(flag), "missing {flag:?}: {rich}");
    }
    assert!(!rich.contains(" -F"), "no -F: {rich}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn show_options_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ShowOptions;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-so-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let opts = cs.execute(ShowOptions::new().server()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(!opts.is_empty(), "expected server options: {opts:?}");
    assert!(
        opts.iter().all(|o| o.scope == "server"),
        "scope must be stamped: {opts:?}"
    );
    assert!(
        opts.iter().any(|o| o.name == "escape-time"),
        "escape-time should be a server option: {opts:?}"
    );
}

// --- typed commands: list-keys ------------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_keys_parses_columnar_with_spaced_command() {
    use super::typed::ListKeys;

    // Real shape: multi-space alignment gap, command contains spaces + \;
    let line = "bind-key    -T prefix Space   next-layout";
    let mut cmd = ListKeys::new();
    cmd.push_body_line(line);
    let bindings = cmd.finish().unwrap();
    assert_eq!(bindings.len(), 1);
    let b = &bindings[0];
    assert_eq!(b.key_table, "prefix");
    assert_eq!(b.key, "Space");
    assert_eq!(b.command, "next-layout");

    // Command with internal spaces and an escaped separator.
    let mut cmd = ListKeys::new();
    cmd.push_body_line(
        "bind-key -T root MouseDown1Pane            select-pane -t = \\; send-keys -M",
    );
    let b = &cmd.finish().unwrap()[0];
    assert_eq!(b.key_table, "root");
    assert_eq!(b.key, "MouseDown1Pane");
    assert_eq!(b.command, "select-pane -t = \\; send-keys -M");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_keys_skips_non_binding_lines() {
    use super::typed::ListKeys;

    let mut cmd = ListKeys::new();
    cmd.push_body_line("not a binding line");
    cmd.push_body_line("bind-key -T prefix !       break-pane");
    assert_eq!(cmd.finish().unwrap().len(), 1);
}

#[test]
#[cfg(feature = "control_mode")]
fn list_keys_render_is_stable() {
    use super::typed::ListKeys;

    // list-keys has no -F.
    let rendered = ListKeys::new().table("prefix").render();
    assert_eq!(rendered, "list-keys -T prefix");
    assert!(!rendered.contains(" -F"), "list-keys has no -F: {rendered}");

    let all = ListKeys::new().all().render();
    assert!(all.contains(" -a"), "{all}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_keys_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ListKeys;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-lk-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let bindings = cs.execute(ListKeys::new().table("prefix")).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(
        !bindings.is_empty(),
        "expected prefix bindings: {bindings:?}"
    );
    assert!(
        bindings.iter().all(|b| b.key_table == "prefix"),
        "all bindings should be from the prefix table: {bindings:?}"
    );
    assert!(
        bindings
            .iter()
            .all(|b| !b.key.is_empty() && !b.command.is_empty()),
        "key and command must be populated: {bindings:?}"
    );
}

// --- typed commands: show-environment -----------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn show_environment_parses_set_unset_and_empty() {
    use super::typed::ShowEnvironment;

    let mut cmd = ShowEnvironment::new();
    cmd.push_body_line("FOO=bar baz"); // spaced value
    cmd.push_body_line("EMPTY="); // empty string value
    cmd.push_body_line("EQ=a=b=c"); // value contains '='
    cmd.push_body_line("-DISPLAY"); // unset
    let env = cmd.finish().unwrap();
    assert_eq!(env.len(), 4);
    assert_eq!(env[0].name, "FOO");
    assert_eq!(env[0].value.as_deref(), Some("bar baz"));
    assert_eq!(env[1].name, "EMPTY");
    assert_eq!(env[1].value.as_deref(), Some("")); // set-but-empty, not unset
    assert_eq!(env[2].name, "EQ");
    assert_eq!(env[2].value.as_deref(), Some("a=b=c"));
    assert_eq!(env[3].name, "DISPLAY");
    assert_eq!(env[3].value, None); // unset
}

#[test]
#[cfg(feature = "control_mode")]
fn show_environment_render_is_stable() {
    use super::typed::ShowEnvironment;

    // show-environment has no -F.
    let rendered = ShowEnvironment::new().global().render();
    assert_eq!(rendered, "show-environment -g");
    assert!(
        !rendered.contains(" -F"),
        "show-environment has no -F: {rendered}"
    );

    let rich = ShowEnvironment::new()
        .target("my-session")
        .hidden()
        .variable("FOO")
        .render();
    assert!(rich.starts_with("show-environment "), "{rich}");
    for flag in [" -h", " -t "] {
        assert!(rich.contains(flag), "missing {flag:?}: {rich}");
    }
    assert!(!rich.contains(" -F"), "no -F: {rich}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn show_environment_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ShowEnvironment;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-se-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    // Seed three session env vars: spaced value, empty value, and a value with
    // an embedded '=' (which must round-trip through the first-'=' split).
    let spaced = format!("v{}", std::process::id());
    for (k, v) in [
        ("TIC_SPACED", spaced.as_str()),
        ("TIC_EMPTY", ""),
        ("TIC_EQ", "x=y"),
    ] {
        let set = StdCommand::new("tmux")
            .args(["-L", &sock, "set-environment", "-t", &session, k, v])
            .status()
            .unwrap()
            .success();
        assert!(set, "setting {k}");
    }

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let env = cs
        .execute(
            ShowEnvironment::new()
                .target(&session)
                .variable("TIC_SPACED"),
        )
        .unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert_eq!(env.len(), 1, "single-variable query: {env:?}");
    assert_eq!(env[0].name, "TIC_SPACED");
    assert_eq!(env[0].value.as_deref(), Some(spaced.as_str()));
}

// --- typed commands: show-hooks -----------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn show_hooks_parses_command_and_bare() {
    use super::typed::ShowHooks;

    let mut cmd = ShowHooks::new().global();
    // Hook with a command: name carries the array index, value is shell-quoted.
    cmd.push_body_line("alert-activity[0] display-message \"got activity\"");
    // Hook with no command attached: bare name, empty command.
    cmd.push_body_line("after-bind-key");
    let hooks = cmd.finish().unwrap();
    assert_eq!(hooks.len(), 2);
    assert_eq!(hooks[0].name, "alert-activity[0]");
    assert_eq!(hooks[0].command, "display-message got activity");
    assert_eq!(hooks[0].scope, "global");
    assert_eq!(hooks[1].name, "after-bind-key");
    assert_eq!(hooks[1].command, "");
    assert_eq!(hooks[1].scope, "global");
}

#[test]
#[cfg(feature = "control_mode")]
fn show_hooks_stamps_scope_at_finish() {
    use super::typed::ShowHooks;

    let mut cmd = ShowHooks::new().window();
    cmd.push_body_line("pane-focus-in");
    assert_eq!(cmd.finish().unwrap()[0].scope, "window");

    let mut cmd = ShowHooks::new().pane();
    cmd.push_body_line("pane-focus-in");
    assert_eq!(cmd.finish().unwrap()[0].scope, "pane");

    // default (no scope flag) is session
    let mut cmd = ShowHooks::new();
    cmd.push_body_line("pane-focus-in");
    assert_eq!(cmd.finish().unwrap()[0].scope, "session");
}

#[test]
#[cfg(feature = "control_mode")]
fn show_hooks_render_is_stable() {
    use super::typed::ShowHooks;

    // show-hooks has no -F.
    let rendered = ShowHooks::new().global().render();
    assert_eq!(rendered, "show-hooks -g");
    assert!(
        !rendered.contains(" -F"),
        "show-hooks has no -F: {rendered}"
    );

    let rich = ShowHooks::new()
        .window()
        .target("s0:0.0")
        .hook("alert-activity")
        .render();
    assert!(rich.starts_with("show-hooks "), "{rich}");
    for flag in [" -w", " -t "] {
        assert!(rich.contains(flag), "missing {flag:?}: {rich}");
    }
    assert!(!rich.contains(" -F"), "no -F: {rich}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn show_hooks_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ShowHooks;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-sh-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let mark = format!("TICMARK{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    // Set a global hook with a recognizable command so it appears in show-hooks.
    // set-hook takes exactly two positionals (hook + command), so the command
    // must be a single arg, not split across argv.
    let hook_cmd = format!("display-message {}", mark);
    let set = StdCommand::new("tmux")
        .args(["-L", &sock, "set-hook", "-g", "alert-activity", &hook_cmd])
        .status()
        .unwrap()
        .success();
    assert!(set, "setting global hook");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let hooks = cs.execute(ShowHooks::new().global()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(!hooks.is_empty(), "expected global hooks: {hooks:?}");
    assert!(
        hooks.iter().all(|h| h.scope == "global"),
        "scope must be stamped: {hooks:?}"
    );
    // The hook we set comes back as alert-activity[0] with our mark in the command.
    let ours = hooks.iter().find(|h| h.name.starts_with("alert-activity"));
    assert!(
        ours.is_some(),
        "alert-activity hook should be present: {hooks:?}"
    );
    let ours = ours.unwrap();
    assert!(
        ours.command.contains(&mark),
        "hook command should carry our mark {:?}: {hooks:?}",
        mark
    );
}

// --- typed commands: list-commands --------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn list_commands_parses_name_alias_usage() {
    use super::typed::ListCommands;

    // Tab-separated; typical row with alias and usage.
    let line = "attach-session\tattach\t[-dErx] [-c working-directory] [-t target-session]";
    let mut cmd = ListCommands::new();
    cmd.push_body_line(line);
    let cmds = cmd.finish().unwrap();
    assert_eq!(cmds.len(), 1);
    let c = &cmds[0];
    assert_eq!(c.name, "attach-session");
    assert_eq!(c.alias, "attach");
    assert_eq!(
        c.usage,
        "[-dErx] [-c working-directory] [-t target-session]"
    );
}

#[test]
#[cfg(feature = "control_mode")]
fn list_commands_parses_empty_alias_and_usage() {
    use super::typed::ListCommands;

    // kill-server has neither alias nor usage arguments → two empty fields.
    // Tab separator keeps alignment; space+shlex would collapse them.
    let mut cmd = ListCommands::new();
    cmd.push_body_line("kill-server\t\t");
    cmd.push_body_line("list-commands\tlscm\t[-F format] [command]");
    let cmds = cmd.finish().unwrap();
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[0].name, "kill-server");
    assert_eq!(cmds[0].alias, "");
    assert_eq!(cmds[0].usage, "");
    assert_eq!(cmds[1].name, "list-commands");
    assert_eq!(cmds[1].alias, "lscm");
    assert_eq!(cmds[1].usage, "[-F format] [command]");
}

#[test]
#[cfg(feature = "control_mode")]
fn list_commands_render_is_stable() {
    use super::typed::ListCommands;

    let rendered = ListCommands::new().render();
    assert!(rendered.starts_with("list-commands -F "), "{rendered}");
    // The format MUST be quoted (unquoted -F #{…} is rejected by tmux's
    // control-mode argument parser) and tab-separated.
    assert!(
        rendered.contains("\"#{command_list_name}"),
        "format must be quoted: {rendered}"
    );
    assert!(
        rendered.contains('\t'),
        "expected tab separator: {rendered}"
    );

    let one = ListCommands::new().command("attach-session").render();
    assert!(one.contains("attach-session"), "{one}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn list_commands_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::ListCommands;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-lcm-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    let cmds = cs.execute(ListCommands::new()).unwrap();
    // And a filtered single-command query, to exercise the positional.
    let one = cs
        .execute(ListCommands::new().command("list-commands"))
        .unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert!(!cmds.is_empty(), "expected tmux commands: {cmds:?}");
    // list-commands itself should be in the full listing.
    assert!(
        cmds.iter().any(|c| c.name == "list-commands"),
        "list-commands should be listed: {cmds:?}"
    );
    // A command with no alias (kill-server) round-trips with an empty alias.
    let kill = cmds.iter().find(|c| c.name == "kill-server");
    assert!(kill.is_some(), "kill-server should be listed: {cmds:?}");
    assert_eq!(kill.unwrap().alias, "");

    assert_eq!(one.len(), 1, "filtered query: {one:?}");
    assert_eq!(one[0].name, "list-commands");
    assert_eq!(one[0].alias, "lscm");
}

// --- typed commands: find-window ----------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn find_window_render_is_stable() {
    use super::typed::FindWindow;

    // find-window has no -F (it is an interactive/mode command, not a list
    // command) and the match-string is a required positional that must be
    // shell-quoted.
    let bare = FindWindow::new("findme").render();
    assert!(bare.starts_with("find-window "), "{bare}");
    assert!(bare.ends_with(" findme"), "{bare}");
    assert!(!bare.contains(" -F"), "find-window has no -F: {bare}");

    // A spaced match-string is shell-quoted.
    let spaced = FindWindow::new("two words").render();
    assert!(spaced.contains("'two words'"), "{spaced}");

    // Every flag is rendered, in declared order, ahead of -t and the match.
    let rich = FindWindow::new("pat")
        .content()
        .name()
        .title()
        .regex()
        .ignore_case()
        .zoom()
        .target("s0:0.0")
        .render();
    assert!(rich.starts_with("find-window -C -N -T -r -i -Z "), "{rich}");
    assert!(rich.contains("-t "), "{rich}");
    assert!(rich.contains("s0:0.0"), "{rich}");
    assert!(rich.ends_with(" pat"), "{rich}");
}

#[test]
#[cfg(feature = "control_mode")]
fn find_window_finishes_unit_ignoring_body() {
    use super::typed::FindWindow;

    // find-window emits no body in practice; anything pushed is ignored and
    // the reply is ().
    let mut cmd = FindWindow::new("findme").target("s0");
    cmd.push_body_line("s0:0: findme (1 panes) ...");
    cmd.push_body_line("ignored");
    let reply = cmd.finish().unwrap();
    assert_eq!(reply, ());
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn find_window_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::FindWindow;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-fw-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let window_name = format!("findme{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");
    // A window whose name matches our glob, scoped to this session.
    let added = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-window",
            "-t",
            &session,
            "-n",
            &window_name,
        ])
        .status()
        .unwrap()
        .success();
    assert!(added, "adding named window");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    // find-window produces no stdout (it enters window mode); a valid search
    // simply returns Ok(()). Match the window name with a name-only glob.
    let reply = cs
        .execute(
            FindWindow::new(format!("{}*", std::process::id()))
                .name()
                .target(&session),
        )
        .unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert_eq!(reply, (), "find-window reply is unit (no stdout)");
}

// --- typed commands: show-buffer ----------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn show_buffer_collects_body() {
    use super::typed::ShowBuffer;

    // Single-buffer reply: body lines joined with '\n' (like CapturePane).
    let mut cmd = ShowBuffer::new();
    cmd.push_body_line("hello");
    cmd.push_body_line("world");
    assert_eq!(cmd.finish().unwrap(), "hello\nworld");

    // A single-line buffer has no embedded newline.
    let mut cmd = ShowBuffer::new();
    cmd.push_body_line("only line");
    assert_eq!(cmd.finish().unwrap(), "only line");
}

#[test]
#[cfg(feature = "control_mode")]
fn show_buffer_render_is_stable() {
    use super::typed::ShowBuffer;

    // Bare show-buffer: most recent buffer.
    assert_eq!(ShowBuffer::new().render(), "show-buffer");
    assert!(
        !ShowBuffer::new().render().contains(" -F"),
        "show-buffer has no -F"
    );

    // Named buffer; a spaced name is shell-quoted.
    let named = ShowBuffer::new().buffer("my buf").render();
    assert!(named.starts_with("show-buffer -b "), "{named}");
    assert!(named.contains("'my buf'"), "{named}");
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn show_buffer_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler, RawCommand};
    use super::session::ControlSession;
    use super::typed::ShowBuffer;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-sb-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let payload = format!("TICMARK-{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();
    // Seed a buffer through the control session so its lifecycle is serialized
    // ahead of the show-buffer block. Payload has no spaces, so no quoting.
    let _: Vec<String> = cs
        .execute(RawCommand::new(format!("set-buffer {payload}")))
        .unwrap();
    let contents = cs.execute(ShowBuffer::new()).unwrap();
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    assert_eq!(
        contents, payload,
        "show-buffer should return the most recent buffer's contents: {contents:?}"
    );
}

// --- typed commands: has-session ----------------------------------------

#[test]
#[cfg(feature = "control_mode")]
fn has_session_render_is_stable() {
    use super::typed::HasSession;

    // Bare has-session: checks the current session.
    assert_eq!(HasSession::new().render(), "has-session");

    // Named target; a spaced name is shell-quoted.
    let named = HasSession::new().target("my session").render();
    assert!(named.starts_with("has-session -t "), "{named}");
    assert!(named.contains("'my session'"), "{named}");
}

#[test]
#[cfg(feature = "control_mode")]
fn has_session_finishes_unit_ignoring_body() {
    use super::typed::HasSession;

    // has-session emits no body in practice; anything pushed is ignored and
    // the reply is ().
    let mut cmd = HasSession::new().target("s0");
    cmd.push_body_line("ignored");
    let reply = cmd.finish().unwrap();
    assert_eq!(reply, ());
}

#[test]
#[ignore = "requires a live tmux server"]
#[cfg(feature = "control_mode")]
fn has_session_live() {
    use std::process::{Command as StdCommand, Stdio};

    use super::command::{Interest, NoopHandler};
    use super::session::ControlSession;
    use super::typed::HasSession;

    if !tmux_available() {
        eprintln!("skipping: tmux not installed");
        return;
    }

    let sock = format!("tic-hs-{}", std::process::id());
    let session = format!("s{}", std::process::id());
    let created = StdCommand::new("tmux")
        .args([
            "-L",
            &sock,
            "new-session",
            "-d",
            "-s",
            &session,
            "sleep",
            "60",
        ])
        .status()
        .unwrap()
        .success();
    assert!(created, "creating session");

    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler)).unwrap();

    // Existing session: ok, reply is ().
    let reply = cs.execute(HasSession::new().target(&session)).unwrap();
    assert_eq!(
        reply,
        (),
        "has-session reply is unit for an existing session"
    );

    // Missing session: the %error block surfaces as Err — the whole signal.
    let missing = cs.execute(HasSession::new().target("tic-does-not-exist"));
    assert!(
        missing.is_err(),
        "has-session on a missing session must Err, got {missing:?}"
    );

    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();
}

// --- serde: every reply/event type impls Serialize ----------------------

#[cfg(all(test, feature = "serde"))]
mod serialize_bound {
    use super::super::notification::Notification;
    use super::super::output::PaneOutput;
    use super::super::typed::{
        Buffer, Client, CommandInfo, EnvironmentVar, HookEntry, KeyBinding, OptionEntry, Pane,
        Session, Window,
    };

    // Compile-time proof: if any reply/event type loses its Serialize derive
    // (or a new one is added without it), this stops compiling.
    fn _assert_serialize<T: serde::Serialize>() {}

    #[test]
    fn reply_types_are_serializable() {
        _assert_serialize::<Pane>();
        _assert_serialize::<Session>();
        _assert_serialize::<Window>();
        _assert_serialize::<Client>();
        _assert_serialize::<Buffer>();
        _assert_serialize::<OptionEntry>();
        _assert_serialize::<KeyBinding>();
        _assert_serialize::<EnvironmentVar>();
        _assert_serialize::<HookEntry>();
        _assert_serialize::<CommandInfo>();
        _assert_serialize::<PaneOutput>();
        _assert_serialize::<Notification>();
    }
}
