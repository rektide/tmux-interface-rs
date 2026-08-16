use std::collections::VecDeque;
use std::io::Write;

use bytes::Bytes;

use crate::control_mode::driver::{
    DriverError, SessionDriverLimits, SessionDriverState, TurnOutcome,
};
use crate::control_mode::protocol::CloseCause;
use crate::control_mode::request::{RequestId, RequestRoute, SubmittedRequest};

use super::input::{DecodeStatus, InputError, LineDecoder, ReaderLimits, TrackedLine};
use super::outbound::{OutboundWriter, PumpResult};

const DEFAULT_LINES_PER_TURN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplayInputStatus {
    Progress,
    LinesPending,
    Backpressured,
    Eof,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReplayOutcome {
    pub(crate) input: ReplayInputStatus,
    pub(crate) turn: TurnOutcome,
}

#[derive(Debug)]
pub(crate) enum ReplayError {
    Input(InputError),
    Driver(DriverError),
}

pub(crate) struct ReplayTransport<W: Write> {
    decoder: LineDecoder,
    lines: VecDeque<TrackedLine>,
    lines_per_turn: usize,
    eof_seen: bool,
    driver: SessionDriverState,
    writer: OutboundWriter<W>,
}

impl<W: Write> ReplayTransport<W> {
    pub(crate) fn new(
        reader: ReaderLimits,
        driver: SessionDriverLimits,
        output: W,
    ) -> Result<Self, ReplayError> {
        let decoder = LineDecoder::new(reader).map_err(ReplayError::Input)?;
        let (driver, writer) = SessionDriverState::new(driver).map_err(ReplayError::Driver)?;
        Ok(Self {
            decoder,
            lines: VecDeque::new(),
            lines_per_turn: DEFAULT_LINES_PER_TURN,
            eof_seen: false,
            driver,
            writer: writer.writer(output),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_lines_per_turn(mut self, lines_per_turn: usize) -> Self {
        assert!(lines_per_turn > 0);
        self.lines_per_turn = lines_per_turn;
        self
    }

    pub(crate) fn bootstrap_startup(
        &mut self,
        route: Box<dyn RequestRoute>,
    ) -> Result<RequestId, ReplayError> {
        self.driver
            .bootstrap_startup(route)
            .map_err(ReplayError::Driver)
    }

    pub(crate) fn admit(
        &mut self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<SubmittedRequest, ReplayError> {
        self.driver.admit(wire, route).map_err(ReplayError::Driver)
    }

    pub(crate) fn push(&mut self, fragment: &[u8]) -> Result<ReplayOutcome, ReplayError> {
        if self.driver.is_closed() {
            self.lines.clear();
            let cause = self
                .driver
                .close_cause()
                .expect("closed driver retains its first cause");
            return Ok(ReplayOutcome {
                input: ReplayInputStatus::Closed,
                turn: TurnOutcome::Closed(cause),
            });
        }
        let decode = match self.decoder.push(fragment, &mut self.lines) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.lines.clear();
                self.driver.close(CloseCause::ProtocolError);
                return Err(ReplayError::Input(error));
            }
        };
        self.process_turn(Some(decode.status))
    }

    pub(crate) fn finish_input(&mut self) -> Result<ReplayOutcome, ReplayError> {
        if self.driver.is_closed() {
            self.lines.clear();
            let cause = self
                .driver
                .close_cause()
                .expect("closed driver retains its first cause");
            return Ok(ReplayOutcome {
                input: ReplayInputStatus::Closed,
                turn: TurnOutcome::Closed(cause),
            });
        }
        let outcome = match self.decoder.finish(&mut self.lines) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.lines.clear();
                self.driver.close(CloseCause::ProtocolError);
                return Err(ReplayError::Input(error));
            }
        };
        self.eof_seen = outcome.status == DecodeStatus::Eof;
        self.process_turn(Some(outcome.status))
    }

    pub(crate) fn pump_writer(&mut self) -> Result<PumpResult, ReplayError> {
        let result = self.writer.pump_once();
        if let Err(error) = self.driver.on_writer_result(result) {
            self.lines.clear();
            return Err(ReplayError::Driver(error));
        }
        Ok(result)
    }

    pub(crate) fn into_output(self) -> W {
        self.writer.into_inner()
    }

    #[cfg(test)]
    pub(crate) fn retained_input_bytes(&self) -> usize {
        self.decoder.budget().used()
    }

    fn process_turn(
        &mut self,
        decode_status: Option<DecodeStatus>,
    ) -> Result<ReplayOutcome, ReplayError> {
        let count = self.lines_per_turn.min(self.lines.len());
        for _ in 0..count {
            // The deque retains its allocation, while popping the owned line
            // promptly releases its tracked chunk when the route does not keep it.
            let line = self
                .lines
                .pop_front()
                .expect("turn count is bounded by pending lines");
            if let Err(error) = self.driver.on_line(line) {
                self.lines.clear();
                return Err(ReplayError::Driver(error));
            }
            if self.driver.is_closed() {
                self.lines.clear();
                let cause = self
                    .driver
                    .close_cause()
                    .expect("closed driver retains its first cause");
                return Ok(ReplayOutcome {
                    input: ReplayInputStatus::Closed,
                    turn: TurnOutcome::Closed(cause),
                });
            }
        }

        if self.lines.is_empty() && (self.eof_seen || decode_status == Some(DecodeStatus::Eof)) {
            self.driver.close(CloseCause::Eof);
            return Ok(ReplayOutcome {
                input: ReplayInputStatus::Eof,
                turn: TurnOutcome::Closed(CloseCause::Eof),
            });
        }

        let input = if !self.lines.is_empty() {
            ReplayInputStatus::LinesPending
        } else {
            match decode_status {
                Some(DecodeStatus::Backpressured) => ReplayInputStatus::Backpressured,
                Some(DecodeStatus::Eof) => ReplayInputStatus::Eof,
                Some(DecodeStatus::Progress) | None => ReplayInputStatus::Progress,
            }
        };
        let turn = match self.driver.finish_turn() {
            Ok(turn) => turn,
            Err(error) => {
                self.lines.clear();
                return Err(ReplayError::Driver(error));
            }
        };
        Ok(ReplayOutcome { input, turn })
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::control_mode::driver::SessionDriverLimits;
    use crate::control_mode::protocol::{CompletionKind, ProtocolLimits, TerminalRecord};
    use crate::control_mode::request::{RequestRuntimeLimits, RouteFeedback};
    use crate::control_mode::transport::outbound::OutboundLimits;

    struct RecordingRoute {
        lines: Arc<Mutex<Vec<String>>>,
        terminals: Arc<Mutex<Vec<TerminalRecord>>>,
    }

    impl RequestRoute for RecordingRoute {
        fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
            self.lines.lock().unwrap().push(line.as_str().to_owned());
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, terminal: TerminalRecord) {
            self.terminals.lock().unwrap().push(terminal);
        }
    }

    fn limits() -> (ReaderLimits, SessionDriverLimits) {
        (
            ReaderLimits {
                initial_capacity: 64,
                read_chunk_capacity: 16,
                max_line_bytes: 64,
                max_retained_bytes: 256,
                max_buffered_bytes: 256,
            },
            SessionDriverLimits {
                requests: RequestRuntimeLimits {
                    protocol: ProtocolLimits {
                        max_accepted: 2,
                        max_wire: 2,
                        max_body_bytes: 64,
                    },
                    max_command_bytes: 32,
                },
                outbound: OutboundLimits {
                    max_items: 2,
                    max_bytes: 32,
                },
            },
        )
    }

    #[test]
    fn fragmented_frames_and_writer_pumping_are_decoupled() {
        let (reader, driver) = limits();
        let mut replay = ReplayTransport::new(reader, driver, Vec::new()).unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new(Mutex::new(Vec::new()));
        let request = replay
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    lines: Arc::clone(&lines),
                    terminals: Arc::clone(&terminals),
                }),
            )
            .unwrap();

        assert_eq!(
            replay.push(b"").unwrap().turn,
            TurnOutcome::Dispatched(request.id())
        );
        assert_eq!(
            replay.pump_writer().unwrap(),
            PumpResult::Wrote(request.id())
        );
        replay.push(b"%beg").unwrap();
        replay.push(b"in 1 7 0\nbo").unwrap();
        replay.push(b"dy\n%end 1 7 0\n").unwrap();

        assert_eq!(&*lines.lock().unwrap(), &["body"]);
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::End);
        assert_eq!(replay.into_output(), b"cmd\n");
    }

    #[test]
    fn line_budget_is_bounded_per_turn_and_eof_is_explicit() {
        let (reader, driver) = limits();
        let mut replay = ReplayTransport::new(reader, driver, Vec::new())
            .unwrap()
            .with_lines_per_turn(1);

        let first = replay.push(b"outside-one\noutside-two\n").unwrap();
        assert_eq!(first.input, ReplayInputStatus::LinesPending);
        let second = replay.push(b"").unwrap();
        assert_eq!(second.input, ReplayInputStatus::Progress);
        let eof = replay.finish_input().unwrap();
        assert_eq!(eof.input, ReplayInputStatus::Eof);
        assert_eq!(eof.turn, TurnOutcome::Closed(CloseCause::Eof));
    }

    #[test]
    fn pending_line_leases_clear_on_protocol_and_input_failure() {
        let (reader, driver) = limits();
        let mut malformed = ReplayTransport::new(reader, driver, Vec::new())
            .unwrap()
            .with_lines_per_turn(1);
        assert_eq!(
            malformed
                .push(b"outside\n%begin 1 1 0\nretained\n")
                .unwrap()
                .input,
            ReplayInputStatus::LinesPending
        );
        assert!(malformed.retained_input_bytes() > 0);
        assert!(matches!(
            malformed.push(b""),
            Err(ReplayError::Driver(DriverError::Protocol(_)))
        ));
        assert_eq!(malformed.retained_input_bytes(), 0);

        let (reader, driver) = limits();
        let mut invalid = ReplayTransport::new(reader, driver, Vec::new())
            .unwrap()
            .with_lines_per_turn(1);
        invalid.push(b"outside\nretained\n").unwrap();
        assert!(invalid.retained_input_bytes() > 0);
        assert!(matches!(
            invalid.push(&[0xff, b'\n']),
            Err(ReplayError::Input(InputError::InvalidUtf8 { .. }))
        ));
        assert_eq!(invalid.retained_input_bytes(), 0);
    }

    struct FailWriter;

    impl Write for FailWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "replay failure"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn failing_writer_is_an_explicit_fatal_replay_outcome() {
        let (reader, driver) = limits();
        let mut replay = ReplayTransport::new(reader, driver, FailWriter).unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new(Mutex::new(Vec::new()));
        let _request = replay
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    lines,
                    terminals: Arc::clone(&terminals),
                }),
            )
            .unwrap();
        replay.push(b"").unwrap();

        assert!(matches!(
            replay.pump_writer(),
            Err(ReplayError::Driver(DriverError::WriterFailure))
        ));
        assert_eq!(
            terminals.lock().unwrap()[0].kind,
            CompletionKind::Closed(CloseCause::WriterFailure)
        );
    }

    #[test]
    fn writer_failure_clears_pending_line_leases() {
        let (reader, driver) = limits();
        let mut replay = ReplayTransport::new(reader, driver, FailWriter)
            .unwrap()
            .with_lines_per_turn(1);
        let _request = replay
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    lines: Arc::new(Mutex::new(Vec::new())),
                    terminals: Arc::new(Mutex::new(Vec::new())),
                }),
            )
            .unwrap();
        replay.push(b"outside\nretained\n").unwrap();
        assert!(replay.retained_input_bytes() > 0);

        assert!(matches!(
            replay.pump_writer(),
            Err(ReplayError::Driver(DriverError::WriterFailure))
        ));
        assert_eq!(replay.retained_input_bytes(), 0);
        assert_eq!(
            replay.push(b"").unwrap().turn,
            TurnOutcome::Closed(CloseCause::WriterFailure)
        );
        assert_eq!(replay.retained_input_bytes(), 0);
    }
}
