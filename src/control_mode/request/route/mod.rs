mod collect;

pub(crate) use collect::{CollectReply, CollectRoute};

use crate::control_mode::protocol::TerminalRecord;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteFeedback {
    Accepted,
    Completed,
}

pub(crate) trait RequestRoute: Send {
    fn on_body(&mut self, line: &str) -> RouteFeedback;
    fn on_terminal(&mut self, terminal: TerminalRecord) -> RouteFeedback;
}
