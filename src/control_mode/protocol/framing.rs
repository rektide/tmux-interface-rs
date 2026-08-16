#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameHeader {
    pub(super) timestamp: u64,
    pub(super) command_number: u64,
    pub(super) flags: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TerminalKind {
    End,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FramingEvent<'line> {
    Begin(FrameHeader),
    Body(&'line str),
    Terminal {
        kind: TerminalKind,
        header: FrameHeader,
    },
    Exit {
        reason: Option<&'line str>,
    },
    Outside(&'line str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NumberDiscontinuity {
    pub(super) previous: u64,
    pub(super) current: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FramingError {
    MalformedFrame { token: &'static str },
    NestedBegin,
    UnexpectedTerminal { kind: TerminalKind },
    MismatchedTerminal { expected: u64, actual: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FramingState {
    Outside,
    InBlock { command_number: u64 },
}

#[derive(Debug)]
pub(super) struct InspectedLine<'line> {
    pub(super) event: FramingEvent<'line>,
    next_state: FramingState,
    next_number: Option<u64>,
    pub(super) diagnostic: Option<NumberDiscontinuity>,
}

#[derive(Debug)]
pub(super) struct FramingCore {
    state: FramingState,
    last_number: Option<u64>,
}

impl FramingCore {
    pub(super) fn new() -> Self {
        Self {
            state: FramingState::Outside,
            last_number: None,
        }
    }

    /// Inspecting is side-effect free so the protocol coordinator can validate
    /// ledger ownership before committing the framing transition.
    pub(super) fn inspect<'line>(
        &self,
        line: &'line str,
    ) -> Result<InspectedLine<'line>, FramingError> {
        let token = line.split_once(' ').map_or(line, |(token, _)| token);

        match (self.state, token) {
            (FramingState::Outside, "%begin") => {
                let header = parse_header(line, "%begin")?;
                let diagnostic = self.last_number.and_then(|previous| {
                    (previous.checked_add(1) != Some(header.command_number)).then_some(
                        NumberDiscontinuity {
                            previous,
                            current: header.command_number,
                        },
                    )
                });
                Ok(InspectedLine {
                    event: FramingEvent::Begin(header),
                    next_state: FramingState::InBlock {
                        command_number: header.command_number,
                    },
                    next_number: Some(header.command_number),
                    diagnostic,
                })
            }
            (FramingState::Outside, "%end") => {
                parse_header(line, "%end")?;
                Err(FramingError::UnexpectedTerminal {
                    kind: TerminalKind::End,
                })
            }
            (FramingState::Outside, "%error") => {
                parse_header(line, "%error")?;
                Err(FramingError::UnexpectedTerminal {
                    kind: TerminalKind::Error,
                })
            }
            (FramingState::Outside, "%exit") => Ok(InspectedLine {
                event: FramingEvent::Exit {
                    reason: line.split_once(' ').map(|(_, reason)| reason),
                },
                next_state: self.state,
                next_number: self.last_number,
                diagnostic: None,
            }),
            (FramingState::Outside, _) => Ok(InspectedLine {
                event: FramingEvent::Outside(line),
                next_state: self.state,
                next_number: self.last_number,
                diagnostic: None,
            }),
            (FramingState::InBlock { .. }, "%begin") => {
                parse_header(line, "%begin")?;
                Err(FramingError::NestedBegin)
            }
            (FramingState::InBlock { command_number }, "%end" | "%error") => {
                let (kind, frame_token) = if token == "%end" {
                    (TerminalKind::End, "%end")
                } else {
                    (TerminalKind::Error, "%error")
                };
                let header = parse_header(line, frame_token)?;
                if header.command_number != command_number {
                    return Err(FramingError::MismatchedTerminal {
                        expected: command_number,
                        actual: header.command_number,
                    });
                }
                Ok(InspectedLine {
                    event: FramingEvent::Terminal { kind, header },
                    next_state: FramingState::Outside,
                    next_number: self.last_number,
                    diagnostic: None,
                })
            }
            (FramingState::InBlock { .. }, _) => Ok(InspectedLine {
                event: FramingEvent::Body(line),
                next_state: self.state,
                next_number: self.last_number,
                diagnostic: None,
            }),
        }
    }

    pub(super) fn commit(&mut self, inspected: InspectedLine<'_>) {
        self.state = inspected.next_state;
        self.last_number = inspected.next_number;
    }

    pub(super) fn reset(&mut self) {
        self.state = FramingState::Outside;
        self.last_number = None;
    }
}

fn parse_header(line: &str, token: &'static str) -> Result<FrameHeader, FramingError> {
    let mut fields = line.split(' ');
    if fields.next() != Some(token) {
        return Err(FramingError::MalformedFrame { token });
    }
    let timestamp = parse_field(fields.next(), token)?;
    let command_number = parse_field(fields.next(), token)?;
    let flags = parse_field(fields.next(), token)?;
    if fields.next().is_some() {
        return Err(FramingError::MalformedFrame { token });
    }
    Ok(FrameHeader {
        timestamp,
        command_number,
        flags,
    })
}

fn parse_field(field: Option<&str>, token: &'static str) -> Result<u64, FramingError> {
    field
        .filter(|field| !field.is_empty())
        .and_then(|field| field.parse().ok())
        .ok_or(FramingError::MalformedFrame { token })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect_and_commit<'line>(
        framing: &mut FramingCore,
        line: &'line str,
    ) -> Result<FramingEvent<'line>, FramingError> {
        let inspected = framing.inspect(line)?;
        let event = inspected.event;
        framing.commit(inspected);
        Ok(event)
    }

    #[test]
    fn parses_strict_block_and_pairs_command_number() {
        let mut framing = FramingCore::new();
        assert!(matches!(
            inspect_and_commit(&mut framing, "%begin 10 41 1"),
            Ok(FramingEvent::Begin(FrameHeader {
                command_number: 41,
                ..
            }))
        ));
        assert_eq!(
            inspect_and_commit(&mut framing, "row"),
            Ok(FramingEvent::Body("row"))
        );
        assert!(matches!(
            inspect_and_commit(&mut framing, "%end 11 41 0"),
            Ok(FramingEvent::Terminal {
                kind: TerminalKind::End,
                ..
            })
        ));
    }

    #[test]
    fn exact_tokens_do_not_claim_percent_prefixed_lines() {
        let mut framing = FramingCore::new();
        assert_eq!(
            inspect_and_commit(&mut framing, "%beginning 1 2 3"),
            Ok(FramingEvent::Outside("%beginning 1 2 3"))
        );
        assert_eq!(
            inspect_and_commit(&mut framing, "%exit-status 1"),
            Ok(FramingEvent::Outside("%exit-status 1"))
        );
        assert_eq!(
            inspect_and_commit(&mut framing, "%exit reason words"),
            Ok(FramingEvent::Exit {
                reason: Some("reason words")
            })
        );
        inspect_and_commit(&mut framing, "%begin 1 2 0").unwrap();
        assert_eq!(
            inspect_and_commit(&mut framing, "%ending is body"),
            Ok(FramingEvent::Body("%ending is body"))
        );
        assert_eq!(
            inspect_and_commit(&mut framing, "%window-renamed @1 name"),
            Ok(FramingEvent::Body("%window-renamed @1 name"))
        );
        assert_eq!(
            inspect_and_commit(&mut framing, "%exit"),
            Ok(FramingEvent::Body("%exit"))
        );
    }

    #[test]
    fn malformed_and_mismatched_frames_do_not_mutate_state() {
        let mut framing = FramingCore::new();
        assert_eq!(
            framing.inspect("%begin 1 nope 0").unwrap_err(),
            FramingError::MalformedFrame { token: "%begin" }
        );
        inspect_and_commit(&mut framing, "%begin 1 9 0").unwrap();
        assert_eq!(
            framing.inspect("%end 1 10 0").unwrap_err(),
            FramingError::MismatchedTerminal {
                expected: 9,
                actual: 10
            }
        );
        assert_eq!(
            inspect_and_commit(&mut framing, "still body"),
            Ok(FramingEvent::Body("still body"))
        );
        inspect_and_commit(&mut framing, "%end 1 9 0").unwrap();
        assert_eq!(
            framing.inspect("%error 1 9 0").unwrap_err(),
            FramingError::UnexpectedTerminal {
                kind: TerminalKind::Error
            }
        );
    }

    #[test]
    fn nested_begin_is_rejected_without_losing_active_block() {
        let mut framing = FramingCore::new();
        inspect_and_commit(&mut framing, "%begin 1 5 0").unwrap();
        assert_eq!(
            framing.inspect("%begin 2 6 0").unwrap_err(),
            FramingError::NestedBegin
        );
        inspect_and_commit(&mut framing, "%end 1 5 0").unwrap();
    }

    #[test]
    fn number_skips_are_diagnostic_and_not_routing_state() {
        let mut framing = FramingCore::new();
        let first = framing.inspect("%begin 1 20 0").unwrap();
        assert_eq!(first.diagnostic, None);
        framing.commit(first);
        let terminal = framing.inspect("%end 1 20 0").unwrap();
        framing.commit(terminal);

        let skipped = framing.inspect("%begin 2 25 0").unwrap();
        assert_eq!(
            skipped.diagnostic,
            Some(NumberDiscontinuity {
                previous: 20,
                current: 25
            })
        );
        framing.commit(skipped);
    }
}
