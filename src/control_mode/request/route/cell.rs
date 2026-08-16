use crate::control_mode::protocol::{DiscardReason, TerminalRecord};
use crate::control_mode::request::{PushError, RequestProducer};
use crate::control_mode::transport::input::TrackedLine;

use super::{RequestRoute, RouteFeedback};

/// Minimal typed mailbox route used to exercise bounded streaming delivery
/// without exposing a public streaming API.
pub(crate) struct CellRoute<T, F> {
    producer: RequestProducer<T>,
    decode: F,
}

impl<T, F> CellRoute<T, F> {
    pub(crate) fn new(producer: RequestProducer<T>, decode: F) -> Self {
        Self { producer, decode }
    }
}

impl<T, F> RequestRoute for CellRoute<T, F>
where
    T: Send,
    F: FnMut(&str) -> (T, usize) + Send,
{
    fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
        let (item, bytes) = (self.decode)(line.as_str());
        match self.producer.push(item, bytes) {
            Ok(()) | Err(PushError::Terminal(_)) => RouteFeedback::Accepted,
            Err(PushError::ItemLimit(_) | PushError::ByteLimit(_)) => {
                RouteFeedback::Retire(DiscardReason::ConsumerTooSlow)
            }
        }
    }

    fn on_terminal(&mut self, terminal: TerminalRecord) {
        let _ = self.producer.complete(terminal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_mode::request::{MailboxLimits, RequestProducer};
    use crate::control_mode::transport::input::LineDecoder;

    fn tracked(text: &str) -> TrackedLine {
        LineDecoder::test_line(text).0
    }

    #[test]
    fn item_and_byte_overflow_retire_a_slow_consumer() {
        let (producer, _claim, _) = RequestProducer::new(MailboxLimits {
            max_items: 1,
            max_bytes: 3,
        });
        let mut route = CellRoute::new(producer, |line: &str| (line.to_string(), line.len()));
        assert_eq!(route.on_body(tracked("one")), RouteFeedback::Accepted);
        assert_eq!(
            route.on_body(tracked("x")),
            RouteFeedback::Retire(DiscardReason::ConsumerTooSlow)
        );

        let (producer, _claim, _) = RequestProducer::new(MailboxLimits {
            max_items: 2,
            max_bytes: 3,
        });
        let mut route = CellRoute::new(producer, |line: &str| (line.to_string(), line.len()));
        assert_eq!(
            route.on_body(tracked("four")),
            RouteFeedback::Retire(DiscardReason::ConsumerTooSlow)
        );
    }
}
