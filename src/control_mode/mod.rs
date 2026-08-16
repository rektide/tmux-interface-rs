//! Control mode (`tmux -C`): a line-oriented protocol where tmux emits
//! `%`-prefixed notifications and wraps command output in `%begin..%end`
//! blocks.
//!
//! # Model
//!
//! Combined framing + parse in one pass — there is no generic `Frame`
//! intermediate. Each line is dispatched by its leading token straight to its
//! one interested consumer:
//!
//! - **Notifications** (`%window-renamed`, `%session-changed`, …) and **pane
//!   output** (`%output`) are *unsolicited*: they go to a [`Handler`]
//!   (`on_notification` / `on_output`) when the [`Interest`] mask selects them.
//! - **Blocks** (`%begin..%end`) are *replies* to commands you executed: their
//!   body lines stream straight into the in-flight [`Command`]'s parser, and
//!   the typed reply is returned to the caller. Blocks are never surfaced as
//!   events — hence there is no `on_block`.
//!
//! [`Handler`]: crate::control_mode::command::Handler
//! [`Interest`]: crate::control_mode::command::Interest
//! [`Command`]: crate::control_mode::command::Command
//!
//! # See Also
//! * [Tmux Manual -> Control Mode](https://man7.org/linux/man-pages/man1/tmux.1.html#CONTROL_MODE)
//! * [tmux wiki -> Control Mode](https://github.com/tmux/tmux/wiki/Control-Mode)
//!
pub mod command;
pub mod constants;
pub mod fields;
pub mod notification;
pub mod output;
pub mod parser;
// This is the unintegrated sans-I/O protocol slice for the next transport.
// Its private API is exercised directly by focused tests until that transport lands.
#[allow(dead_code)]
pub(crate) mod driver;
#[allow(dead_code)]
pub(crate) mod protocol;
#[allow(dead_code)]
pub(crate) mod request;
pub mod session;
#[allow(dead_code)]
pub(crate) mod transport;
pub mod typed;

pub use command::*;
pub use notification::*;
pub use output::*;
pub use parser::*;
pub use session::*;
// NOTE: `typed` is intentionally NOT re-exported here. Its Pane/Session/
// ListPanes/ListSessions would collide at the crate root with the existing
// variables:: Pane/Session and commands:: ListPanes/ListSessions. Access typed
// commands as `tmux_interface::control_mode::typed::{ListPanes, Pane, ...}`.

#[cfg(test)]
mod tests;
