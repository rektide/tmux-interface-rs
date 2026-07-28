//pub type Result<T> = std::result::Result<T, Error>;

// XXX: mb separate errors by modules for eventual lib splitting
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("hook error")]
    Hook,
    // options parse errors
    #[error("invalid status-keys")]
    ParseStatusKeys,
    #[error("invalid version")]
    ParseVersion,
    #[error("invalid window flags")]
    ParseWindowFlags,
    #[error("invalid switch")]
    ParseSwitch,
    #[error("invalid set-clipboard")]
    ParseSetClipboard,
    #[error("invalid activity")]
    ParseActivity,
    #[error("invalid action")]
    ParseAction,
    #[error("invalid status")]
    ParseStatus,
    #[error("invalid window size")]
    ParseWindowSize,
    #[error("invalid status justify")]
    ParseStatusJustify,
    #[error("invalid status position")]
    ParseStatusPosition,
    #[error("invalid clock-mode-style")]
    ParseClockModeStyle,
    #[error("invalid pane-border-status")]
    ParsePaneBorderStatus,
    #[error("invalid remain-on-exit")]
    ParseRemainOnExit,
    #[error("invalid extended-keys")]
    ParseExtendedKeys,
    #[error("invalid terminal-features")]
    ParseTerminalFeatures,
    #[error("invalid mode-mouse")]
    ParseModeMouse,
    #[error("invalid detach-on-destroy")]
    ParseDetachOnDestroy,

    /// Tmux error message.
    #[error("{0}")]
    Tmux(String),

    /// IO error.
    #[error(transparent)]
    IO(#[from] std::io::Error),

    #[error(transparent)]
    ParseInt(#[from] std::num::ParseIntError),

    #[error(transparent)]
    Parse(#[from] std::string::ParseError),

    #[error("control-mode numeric parse error")]
    CMParseNum,
    #[error("control-mode string parse error")]
    CMParseStr,
}
