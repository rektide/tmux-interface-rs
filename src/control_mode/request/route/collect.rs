use std::sync::{Arc, Mutex};

use crate::control_mode::command::Command;
use crate::control_mode::protocol::{CompletionKind, TerminalRecord};
use crate::Error;

use super::{RequestRoute, RouteFeedback};

pub(crate) struct CollectReply<T> {
    state: Arc<Mutex<Option<Result<T, Error>>>>,
}

impl<T> Clone for CollectReply<T> {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl<T> CollectReply<T> {
    pub(crate) fn take(&self) -> Option<Result<T, Error>> {
        self.state
            .lock()
            .expect("collect reply lock poisoned")
            .take()
    }
}

pub(crate) struct CollectRoute<C: Command> {
    command: Option<C>,
    reply: CollectReply<C::Reply>,
}

impl<C: Command> CollectRoute<C> {
    pub(crate) fn new(command: C) -> (Self, CollectReply<C::Reply>) {
        let reply = CollectReply {
            state: Arc::new(Mutex::new(None)),
        };
        (
            Self {
                command: Some(command),
                reply: reply.clone(),
            },
            reply,
        )
    }
}

impl<C> RequestRoute for CollectRoute<C>
where
    C: Command + Send,
    C::Reply: Send,
{
    fn on_body(&mut self, line: &str) -> RouteFeedback {
        if let Some(command) = self.command.as_mut() {
            command.push_body_line(line);
        }
        RouteFeedback::Accepted
    }

    fn on_terminal(&mut self, terminal: TerminalRecord) {
        let Some(command) = self.command.take() else {
            return;
        };
        let result = match terminal.kind {
            CompletionKind::End => command.finish(),
            CompletionKind::Error => Err(Error::Tmux(match terminal.command_number {
                Some(number) => format!("%error for command {number}"),
                None => "%error".to_string(),
            })),
            CompletionKind::Cancelled => Err(Error::Tmux("request cancelled".to_string())),
            CompletionKind::ResponseTooLarge => Err(Error::Tmux(
                "response exceeded configured limit".to_string(),
            )),
            CompletionKind::ConsumerTooSlow => {
                Err(Error::Tmux("response consumer was too slow".to_string()))
            }
            CompletionKind::MalformedBody => {
                Err(Error::Tmux("response body was malformed".to_string()))
            }
            CompletionKind::Closed(cause) => Err(Error::Tmux(format!("session closed: {cause:?}"))),
        };
        *self
            .reply
            .state
            .lock()
            .expect("collect reply lock poisoned") = Some(result);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::control_mode::protocol::CloseCause;

    struct CountingCommand {
        lines: Vec<String>,
        finishes: Arc<AtomicUsize>,
    }

    impl Command for CountingCommand {
        type Reply = Vec<String>;

        fn render(&self) -> String {
            "count".to_string()
        }

        fn push_body_line(&mut self, line: &str) {
            self.lines.push(line.to_string());
        }

        fn finish(self) -> Result<Self::Reply, Error> {
            self.finishes.fetch_add(1, Ordering::SeqCst);
            Ok(self.lines)
        }
    }

    fn command(finishes: &Arc<AtomicUsize>) -> CountingCommand {
        CountingCommand {
            lines: Vec::new(),
            finishes: Arc::clone(finishes),
        }
    }

    #[test]
    fn end_finishes_once_and_returns_typed_reply() {
        let finishes = Arc::new(AtomicUsize::new(0));
        let (mut route, reply) = CollectRoute::new(command(&finishes));
        route.on_body("one");
        route.on_body("two");
        let terminal = TerminalRecord {
            command_number: Some(3),
            kind: CompletionKind::End,
        };

        route.on_terminal(terminal);
        route.on_terminal(terminal);
        assert_eq!(reply.take().unwrap().unwrap(), vec!["one", "two"]);
        assert_eq!(finishes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn error_and_non_success_terminals_drop_without_finish() {
        for kind in [
            CompletionKind::Error,
            CompletionKind::Cancelled,
            CompletionKind::ResponseTooLarge,
            CompletionKind::ConsumerTooSlow,
            CompletionKind::MalformedBody,
            CompletionKind::Closed(CloseCause::Eof),
        ] {
            let finishes = Arc::new(AtomicUsize::new(0));
            let (mut route, reply) = CollectRoute::new(command(&finishes));
            route.on_body("ignored");
            route.on_terminal(TerminalRecord {
                command_number: Some(4),
                kind,
            });

            assert!(matches!(reply.take(), Some(Err(Error::Tmux(_)))));
            assert_eq!(finishes.load(Ordering::SeqCst), 0);
        }
    }
}
