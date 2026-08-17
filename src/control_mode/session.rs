//! Sync transport for control mode. Spawns a `tmux -C` client and runs a
//! background pump that drives the [`Parser`]; notifications/output are
//! delivered to a [`Handler`] there, while [`ControlSession::execute`]
//! returns typed replies on the calling thread.
//!
//! Threading model: one mpsc channel feeds the pump. A reader thread turns
//! tmux stdout into `Msg::Line`s; `execute` posts `Msg::Job`s. The pump is the
//! single consumer, so command/reply correlation is trivial (FIFO + tmux's
//! own block serialization).
//!
//! # Tracing
//!
//! The transport emits `tracing` spans/events for its lifecycle: a per-call
//! `control_session::execute` span (carrying the rendered command), thread
//! spans `tmux_control_pump` / `tmux_control_reader`, and events at every
//! state transition (startup-block drain, command dispatch, `%exit`, EOF,
//! `%error` replies). With no subscriber installed these are effectively
//! no-ops; install a `tracing_subscriber` in the host binary to observe them.

use std::any::Any;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use crate::Error;

use super::command::{BodySink, Command, Handler, Interest};
use super::parser::{Parser, PumpStatus};

/// Internal message into the pump.
enum Msg {
    /// A line read from tmux stdout.
    Line(String),
    /// tmux stdout ended.
    Eof,
    /// A command to execute, with the channel back to the caller.
    Job {
        rendered: String,
        sink: Box<dyn BodySink + Send>,
        reply_tx: Sender<Result<Box<dyn Any + Send>, Error>>,
    },
}

/// Wraps a [`Command`] to satisfy [`BodySink`], stashing the typed reply as
/// `Box<dyn Any + Send>` so the non-generic parser can drive it and the session
/// can hand the typed value back to `execute`.
pub(crate) struct ErasedCommand<C: Command> {
    cmd: Option<C>,
    reply: Option<Result<Box<dyn Any + Send>, Error>>,
}

impl<C: Command> ErasedCommand<C> {
    pub(crate) fn new(cmd: C) -> Self {
        Self {
            cmd: Some(cmd),
            reply: None,
        }
    }
}

impl<C: Command> BodySink for ErasedCommand<C>
where
    C: Send,
    C::Reply: 'static + Send,
{
    fn push_line(&mut self, line: &str) {
        if let Some(cmd) = self.cmd.as_mut() {
            cmd.push_body_line(line);
        }
    }
    fn finish_ok(&mut self) {
        if let Some(cmd) = self.cmd.take() {
            self.reply = Some(cmd.finish().map(|r| Box::new(r) as Box<dyn Any + Send>));
        }
    }
    fn finish_err(&mut self, error: Error) {
        self.reply = Some(Err(error));
    }
    fn take_reply(&mut self) -> Option<Result<Box<dyn Any + Send>, Error>> {
        self.reply.take()
    }
}

/// [`BodySink`] that swallows its command's reply. Used for the session's own
/// `refresh-client -f no-output` setup command, which must still go through the
/// FIFO job queue ahead of user commands so its block is consumed before the
/// first `execute`'s block arrives.
struct DiscardSink {
    reply: Option<Result<Box<dyn Any + Send>, Error>>,
}

impl DiscardSink {
    fn new() -> Self {
        Self { reply: None }
    }
}

impl BodySink for DiscardSink {
    fn push_line(&mut self, _: &str) {}
    fn finish_ok(&mut self) {
        self.reply = Some(Ok(Box::new(())));
    }
    fn finish_err(&mut self, error: Error) {
        self.reply = Some(Err(error));
    }
    fn take_reply(&mut self) -> Option<Result<Box<dyn Any + Send>, Error>> {
        self.reply.take()
    }
}

/// A live control-mode session. The tmux client runs on background threads;
/// unsolicited events go to the [`Handler`] there, while [`execute`] returns
/// typed replies on the caller's thread.
///
/// [`execute`]: ControlSession::execute
pub struct ControlSession {
    job_tx: Sender<Msg>,
    child: Option<Child>,
    reader: Option<JoinHandle<()>>,
    pump: Option<JoinHandle<()>>,
}

impl ControlSession {
    /// Take ownership of a spawned `tmux -C ...` child (stdin/stdout must be
    /// piped) and start the pump. If `interest.output` is false, queues a
    /// `refresh-client -f no-output` as the first command so the client never
    /// emits `%output` (the parser also skips them, so this degrades gracefully
    /// on tmux < 3.2 where `-f no-output` is unavailable).
    #[tracing::instrument(skip(child, handler), fields(?interest), err)]
    #[allow(clippy::needless_pass_by_value)]
    pub fn new(
        mut child: Child,
        interest: Interest,
        handler: Box<dyn Handler + Send>,
    ) -> Result<Self, Error> {
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Tmux("tmux stdin not piped".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Tmux("tmux stdout not piped".into()))?;

        let (tx, rx): (Sender<Msg>, Receiver<Msg>) = mpsc::channel();

        // Queue the no-output setup FIRST so it is pumped before any user job.
        if !interest.output {
            let (discard_tx, discard_rx) = mpsc::channel();
            drop(discard_rx); // reply send will fail silently, which is fine
            let _ = tx.send(Msg::Job {
                rendered: "refresh-client -f no-output".to_string(),
                sink: Box::new(DiscardSink::new()),
                reply_tx: discard_tx,
            });
        }

        // reader: tmux stdout -> lines
        let reader_tx = tx.clone();
        let reader = std::thread::Builder::new()
            .name("tmux-control-reader".into())
            .spawn(move || {
                let span = tracing::debug_span!("tmux_control_reader");
                let _enter = span.enter();

                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    match line {
                        Ok(l) => {
                            if reader_tx.send(Msg::Line(l)).is_err() {
                                tracing::debug!("pump channel closed; reader exiting");
                                return;
                            }
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "tmux stdout read error");
                            break;
                        }
                    }
                }
                tracing::debug!("tmux stdout reached EOF");
                let _ = reader_tx.send(Msg::Eof);
            })
            .map_err(|e| Error::Tmux(format!("spawn reader: {e}")))?;

        // pump: single consumer of Lines and Jobs
        let pump = std::thread::Builder::new()
            .name("tmux-control-pump".into())
            .spawn(move || {
                let pump_span = tracing::info_span!("tmux_control_pump");
                let _pump_enter = pump_span.enter();

                let mut parser = Parser::new();
                let mut stdin = stdin;
                let mut handler = handler;
                let mut current_tx: Option<Sender<Result<Box<dyn Any + Send>, Error>>> = None;
                // Jobs that arrived while a block was in flight; tmux processes
                // commands serially, so we hold these and start the next when
                // the current block completes.
                let mut pending: std::collections::VecDeque<Msg> =
                    std::collections::VecDeque::new();

                // Inline helper: set inflight and write a command line to tmux.
                macro_rules! start_job {
                    ($rendered:expr, $sink:expr, $reply_tx:expr) => {{
                        tracing::debug!(cmd = %$rendered, "starting command");
                        parser.set_inflight($sink);
                        current_tx = Some($reply_tx);
                        if stdin.write_all(format!("{}\n", $rendered).as_bytes()).is_err() {
                            tracing::warn!("write to tmux stdin failed");
                            if let Some(t) = current_tx.take() {
                                let _ = t.send(Err(Error::Tmux("write to tmux failed".into())));
                            }
                            parser.clear_inflight();
                        }
                        let _ = stdin.flush();
                    }};
                }

                // Drain the leading block. tmux emits a %begin/%end for the
                // client's own startup command (attach-session/new-session)
                // before any user command; consume it with no inflight set so
                // it doesn't steal the first command's reply slot. Jobs that
                // arrive during the drain are buffered.
                tracing::debug!("draining leading startup block");
                loop {
                    match rx.recv() {
                        Ok(Msg::Line(line)) => {
                            let handler_ref: &mut dyn Handler = &mut *handler;
                            match parser.pump_line(&line, &interest, handler_ref) {
                                PumpStatus::Exit(reason) => {
                                    tracing::info!(?reason, "tmux sent %exit during startup drain");
                                    return;
                                }
                                PumpStatus::BlockFinished => {
                                    tracing::debug!("leading startup block drained");
                                    break;
                                }
                                PumpStatus::Continue => {}
                            }
                        }
                        Ok(msg @ Msg::Job { .. }) => pending.push_back(msg),
                        Ok(Msg::Eof) | Err(_) => {
                            tracing::info!("tmux exited before startup block completed");
                            // Fail anything queued before we got going.
                            while let Some(Msg::Job { reply_tx, .. }) = pending.pop_front() {
                                let _ = reply_tx.send(Err(Error::Tmux("tmux exited".into())));
                            }
                            return;
                        }
                    }
                }

                // After draining the leading block, start the first pending
                // job (the no-output setup command, if queued).
                if let Some(Msg::Job {
                    rendered,
                    sink,
                    reply_tx,
                }) = pending.pop_front()
                {
                    start_job!(rendered, sink, reply_tx);
                }

                loop {
                    let msg = match rx.recv() {
                        Ok(m) => m,
                        Err(_) => break,
                    };
                    match msg {
                        Msg::Line(line) => {
                            let handler_ref: &mut dyn Handler = &mut *handler;
                            match parser.pump_line(&line, &interest, handler_ref) {
                                PumpStatus::Continue => {}
                                PumpStatus::BlockFinished => {
                                    tracing::trace!("block finished; dispatching reply");
                                    if let Some(reply) = parser.take_reply() {
                                        if let Some(t) = current_tx.take() {
                                            let _ = t.send(reply);
                                        }
                                    }
                                    if let Some(Msg::Job {
                                        rendered,
                                        sink,
                                        reply_tx,
                                    }) = pending.pop_front()
                                    {
                                        start_job!(rendered, sink, reply_tx);
                                    }
                                }
                                PumpStatus::Exit(reason) => {
                                    tracing::info!(?reason, "tmux sent %exit; pump winding down");
                                    break;
                                }
                            }
                        }
                        msg @ Msg::Job { .. } => {
                            if parser.inflight_free() {
                                if let Msg::Job {
                                    rendered,
                                    sink,
                                    reply_tx,
                                } = msg
                                {
                                    start_job!(rendered, sink, reply_tx);
                                }
                            } else {
                                pending.push_back(msg);
                            }
                        }
                        Msg::Eof => {
                            tracing::info!("tmux stdout EOF; pump exiting");
                            if let Some(t) = current_tx.take() {
                                let _ = t.send(Err(Error::Tmux("tmux exited".into())));
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|e| Error::Tmux(format!("spawn pump: {e}")))?;

        Ok(Self {
            job_tx: tx,
            child: Some(child),
            reader: Some(reader),
            pump: Some(pump),
        })
    }

    /// Convenience: spawn `tmux -C attach-session -t <target>` (piped) on the
    /// default socket and start. For a non-default socket, spawn the child
    /// yourself and use [`new`](ControlSession::new).
    #[tracing::instrument(skip_all, err)]
    #[allow(clippy::needless_pass_by_value)]
    pub fn attach(
        target: &str,
        interest: Interest,
        handler: Box<dyn Handler + Send>,
    ) -> Result<Self, Error> {
        let child = ProcessCommand::new("tmux")
            .args(["-C", "attach-session", "-t", target])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Tmux(format!("spawn tmux -C: {e}")))?;
        Self::new(child, interest, handler)
    }

    /// Send a command and block until its `%begin..%end` reply resolves. The
    /// pump serializes commands (one block in flight at a time), so concurrent
    /// `execute` calls are answered in FIFO order.
    pub fn execute<C: Command + Send + 'static>(&self, cmd: C) -> Result<C::Reply, Error>
    where
        C::Reply: 'static + Send,
    {
        let rendered = cmd.render();
        let span = tracing::debug_span!("control_session::execute", cmd = %rendered);
        let _enter = span.enter();

        let (tx, rx) = mpsc::channel();
        let sink: Box<dyn BodySink + Send> = Box::new(ErasedCommand::new(cmd));
        self.job_tx
            .send(Msg::Job {
                rendered,
                sink,
                reply_tx: tx,
            })
            .map_err(|_| Error::Tmux("session closed".into()))?;
        let boxed = rx
            .recv()
            .map_err(|_| Error::Tmux("session closed".into()))?;
        match boxed {
            Err(e) => {
                tracing::warn!(error = %e, "command returned %error block");
                Err(e)
            }
            Ok(b) => b
                .downcast::<C::Reply>()
                .map(|b| *b)
                .map_err(|_| Error::Tmux("reply type mismatch".into())),
        }
    }
}

impl Drop for ControlSession {
    fn drop(&mut self) {
        tracing::debug!("dropping ControlSession; killing tmux child");
        // Kill first so the reader sees EOF, sends Msg::Eof, and the pump exits.
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
        }
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.pump.take() {
            let _ = handle.join();
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.wait();
        }
    }
}
