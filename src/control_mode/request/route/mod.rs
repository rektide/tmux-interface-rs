mod cell;
mod collect;
mod raw;

pub(crate) use cell::CellRoute;
pub(crate) use collect::{CollectReply, CollectRoute};
#[allow(unused_imports)]
pub(crate) use raw::RawRoute;

use crate::control_mode::protocol::{DiscardReason, TerminalRecord};
use crate::control_mode::transport::input::TrackedLine;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteFeedback {
    Accepted,
    Retire(DiscardReason),
}

pub(crate) trait RequestRoute: Send {
    fn on_body(&mut self, line: TrackedLine) -> RouteFeedback;
    fn on_terminal(&mut self, terminal: TerminalRecord);
}
