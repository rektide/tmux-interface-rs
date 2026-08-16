use crate::control_mode::command::Command;
use crate::control_mode::protocol::{CompletionKind, TerminalRecord};
use crate::control_mode::request::{
    CompletionReceipt, MailboxLimits, PushError, RequestProducer, SyncReceiver,
};
use crate::control_mode::transport::input::TrackedLine;
use crate::Error;

use super::{RequestRoute, RouteFeedback};

pub(crate) struct CollectReply<T> {
    receiver: SyncReceiver<Result<T, Error>>,
    completion: CompletionReceipt,
}

impl<T> CollectReply<T> {
    pub(crate) fn take(&self) -> Option<Result<T, Error>> {
        match self.receiver.try_recv() {
            Some(Ok(result)) => Some(result),
            Some(Err(_)) | None => None,
        }
    }

    pub(crate) fn recv(&self) -> Result<T, Error> {
        match self.receiver.recv() {
            Ok(result) => result,
            Err(terminal) => Err(error_for_terminal(terminal)),
        }
    }

    pub(crate) fn completion(&self) -> CompletionReceipt {
        self.completion.clone()
    }
}

pub(crate) struct CollectRoute<C: Command> {
    command: Option<C>,
    producer: RequestProducer<Result<C::Reply, Error>>,
}

impl<C> CollectRoute<C>
where
    C: Command,
    C::Reply: Send + 'static,
{
    pub(crate) fn new(command: C) -> (Self, CollectReply<C::Reply>) {
        let (producer, claim, completion) = RequestProducer::new(MailboxLimits {
            max_items: 1,
            max_bytes: 0,
        });
        let reply = CollectReply {
            receiver: claim
                .into_sync()
                .expect("new collect reply has one consumer claim"),
            completion,
        };
        (
            Self {
                command: Some(command),
                producer,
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
    fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
        if let Some(command) = self.command.as_mut() {
            command.push_body_line(line.as_str());
        }
        RouteFeedback::Accepted
    }

    fn on_terminal(&mut self, terminal: TerminalRecord) {
        let Some(command) = self.command.take() else {
            return;
        };
        let result = match terminal.kind {
            CompletionKind::End => command.finish(),
            _ => Err(error_for_terminal(terminal)),
        };
        match self.producer.push(result, 0) {
            Ok(()) => {}
            Err(PushError::ItemLimit(_) | PushError::ByteLimit(_) | PushError::Terminal(_)) => {
                panic!("fresh collect cell must accept its only result")
            }
        }
        self.producer
            .complete(terminal)
            .expect("collect route terminal is first-wins guarded");
    }
}

fn error_for_terminal(terminal: TerminalRecord) -> Error {
    let message = match terminal.kind {
        CompletionKind::End => "request completed without a collected reply".to_string(),
        CompletionKind::Error => match terminal.command_number {
            Some(number) => format!("%error for command {number}"),
            None => "%error".to_string(),
        },
        CompletionKind::Cancelled => "request cancelled".to_string(),
        CompletionKind::ResponseTooLarge => "response exceeded configured limit".to_string(),
        CompletionKind::ConsumerTooSlow => "response consumer was too slow".to_string(),
        CompletionKind::MalformedBody => "response body was malformed".to_string(),
        CompletionKind::Closed(cause) => format!("session closed: {cause:?}"),
    };
    Error::Tmux(message)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::control_mode::protocol::CloseCause;
    use crate::control_mode::transport::input::LineDecoder;

    fn tracked(text: &str) -> TrackedLine {
        LineDecoder::test_line(text).0
    }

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
        route.on_body(tracked("one"));
        route.on_body(tracked("two"));
        let terminal = TerminalRecord {
            command_number: Some(3),
            kind: CompletionKind::End,
        };

        route.on_terminal(terminal);
        route.on_terminal(terminal);
        assert_eq!(reply.completion().terminal(), Some(terminal));
        assert_eq!(reply.take().unwrap().unwrap(), vec!["one", "two"]);
        assert!(reply.take().is_none());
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
            route.on_body(tracked("ignored"));
            route.on_terminal(TerminalRecord {
                command_number: Some(4),
                kind,
            });

            assert!(matches!(reply.take(), Some(Err(Error::Tmux(_)))));
            assert_eq!(finishes.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn blocking_recv_delivers_result() {
        let finishes = Arc::new(AtomicUsize::new(0));
        let (mut route, reply) = CollectRoute::new(command(&finishes));
        route.on_terminal(TerminalRecord {
            command_number: Some(1),
            kind: CompletionKind::End,
        });
        assert_eq!(reply.recv().unwrap(), Vec::<String>::new());
    }
}
