//! Minimal control-mode example: spawn a tmux session, attach in control mode,
//! run a couple of typed commands, and print the results.
//!
//! The library emits `tracing` spans/events for the whole transport lifecycle;
//! install a subscriber to observe them.
//!
//! ```sh
//! cargo run --example control_mode
//! RUST_LOG=tmux_interface=debug cargo run --example control_mode
//! ```
//!
//! Uses a private tmux socket (`-L`) so it never touches your normal sessions,
//! and tears the server down at the end.

use tmux_interface::control_mode::command::{Interest, NoopHandler};
use tmux_interface::control_mode::session::ControlSession;
use tmux_interface::control_mode::typed::{ListPanes, ListSessions};

use std::process::{Command as StdCommand, Stdio};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Best-effort tracing: the library instruments regardless; the subscriber
    // just observes. Defaults to warn so a plain run is quiet.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "tmux_interface=warn".into()),
        )
        .try_init();

    let sock = format!("example-cm-{}", std::process::id());
    let session = format!("s{}", std::process::id());

    // 1. Create a detached session on a private socket.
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
        .status()?;
    if !created.success() {
        return Err("failed to create detached tmux session".into());
    }

    // 2. Attach a control-mode client to it (piped stdin/stdout).
    let child = StdCommand::new("tmux")
        .args(["-L", &sock, "-C", "attach-session", "-t", &session])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    // 3. Hand the child to the transport. We don't care about unsolicited
    //    events here, so Interest::default() (no output, no notifications) and
    //    a NoopHandler.
    let cs = ControlSession::new(child, Interest::default(), Box::new(NoopHandler))?;

    // 4. Run typed commands. Each execute() blocks until its %begin..%end reply
    //    resolves; the pump serializes them.
    let sessions = cs.execute(ListSessions::new())?;
    println!("== sessions ==");
    for s in &sessions {
        println!("  {} {}", s.session_id, s.session_name);
    }

    let panes = cs.execute(ListPanes::new())?;
    println!("== panes (across the session) ==");
    for p in &panes {
        println!(
            "  {} win={} {:?} cmd={} path={}",
            p.pane_id, p.window_index, p.window_name, p.current_command, p.current_path
        );
    }

    // 5. Drop tears the tmux client down (kill + wait). Then clean the server.
    drop(cs);
    let _ = StdCommand::new("tmux")
        .args(["-L", &sock, "kill-server"])
        .status();

    println!(
        "\n(ok) saw {} session(s), {} pane(s)",
        sessions.len(),
        panes.len()
    );
    Ok(())
}
