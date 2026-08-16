use crate::control_mode::protocol::{DiscardReason, TerminalRecord};
use crate::control_mode::request::{PushError, RequestProducer};
use crate::control_mode::transport::input::TrackedLine;

use super::{RequestRoute, RouteFeedback};

/// Internal raw-line route used by drivers that need ownership-preserving
/// delivery without exposing a public streaming API.
pub(crate) struct RawRoute {
    producer: RequestProducer<TrackedLine>,
}

impl RawRoute {
    pub(crate) fn new(producer: RequestProducer<TrackedLine>) -> Self {
        Self { producer }
    }
}

impl RequestRoute for RawRoute {
    fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
        let bytes = line.as_str().len();
        match self.producer.push(line, bytes) {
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

    #[test]
    fn retained_line_keeps_decoder_chunk_budget_charged_until_drop() {
        let (producer, claim, _) = RequestProducer::new(MailboxLimits {
            max_items: 1,
            max_bytes: 16,
        });
        let receiver = claim.into_sync().unwrap();
        let mut route = RawRoute::new(producer);
        let (line, budget) = LineDecoder::test_line("retained");
        let charged = budget.used();
        assert!(charged > 0);

        assert_eq!(route.on_body(line), RouteFeedback::Accepted);
        assert_eq!(budget.used(), charged);
        let retained = receiver.try_recv().unwrap().unwrap();
        assert_eq!(retained.as_str(), "retained");
        assert_eq!(budget.used(), charged);
        drop(retained);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn item_and_byte_pressure_retire_delivery() {
        let (producer, _claim, _) = RequestProducer::new(MailboxLimits {
            max_items: 1,
            max_bytes: 3,
        });
        let mut route = RawRoute::new(producer);
        assert_eq!(
            route.on_body(LineDecoder::test_line("four").0),
            RouteFeedback::Retire(DiscardReason::ConsumerTooSlow)
        );
    }
}
