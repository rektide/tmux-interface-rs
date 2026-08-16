mod cell;
mod collect;

pub(crate) use cell::CellRoute;
pub(crate) use collect::{CollectReply, CollectRoute};

use crate::control_mode::protocol::{DiscardReason, TerminalRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteFeedback {
    Accepted,
    Retire(DiscardReason),
}

pub(crate) trait RequestRoute: Send {
    fn on_body(&mut self, line: &str) -> RouteFeedback;
    fn on_terminal(&mut self, terminal: TerminalRecord);
}
