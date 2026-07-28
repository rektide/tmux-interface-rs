//! Parsed control-mode notifications (everything except `%output`, which is
//! handled via [`crate::control_mode::PaneOutput`], and `%exit`, which is a
//! session lifecycle signal) and the [`NotificationSet`] interest mask.

use bitflags::bitflags;

/// A fully-parsed control-mode notification. Field values are owned strings.
/// Payloads that are opaque tmux tokens (e.g. layout strings) are preserved
/// verbatim rather than interpreted — tmux accepts them back unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::module_name_repetitions)]
pub enum Notification {
    /// `%session-changed $session session-name`
    #[cfg(feature = "tmux_1_8")]
    SessionChanged { session_id: String, name: String },
    /// `%session-renamed new-name`
    #[cfg(feature = "tmux_1_8")]
    SessionRenamed(String),
    /// `%sessions-changed`
    #[cfg(feature = "tmux_1_8")]
    SessionsChanged,
    /// `%session-window-changed $session @window`
    #[cfg(feature = "tmux_2_5")]
    SessionWindowChanged {
        session_id: String,
        window_id: String,
    },
    /// `%window-add @window`
    #[cfg(feature = "tmux_1_8")]
    WindowAdd(String),
    /// `%window-close @window`
    #[cfg(feature = "tmux_1_8")]
    WindowClose(String),
    /// `%window-pane-changed @window %pane`
    #[cfg(feature = "tmux_2_5")]
    WindowPaneChanged {
        window_id: String,
        pane_id: String,
    },
    /// `%window-renamed @window new-name`
    #[cfg(feature = "tmux_1_8")]
    WindowRenamed { window_id: String, name: String },
    /// `%unlinked-window-add @window`
    #[cfg(feature = "tmux_1_8")]
    UnlinkedWindowAdd(String),
    /// `%unlinked-window-close @window`
    #[cfg(feature = "tmux_3_3")]
    UnlinkedWindowClose(String),
    /// `%unlinked-window-renamed @window`
    #[cfg(feature = "tmux_3_3")]
    UnlinkedWindowRenamed(String),
    /// `%layout-change @window window-layout [window-visible-layout [window-flags]]`
    #[cfg(feature = "tmux_1_8")]
    LayoutChange {
        window_id: String,
        window_layout: String,
        #[cfg(feature = "tmux_2_2")]
        window_visible_layout: String,
        #[cfg(feature = "tmux_2_2")]
        window_flags: String,
    },
    /// `%client-session-changed client $session session-name`
    #[cfg(feature = "tmux_2_4")]
    ClientSessionChanged {
        client: String,
        session_id: String,
        name: String,
    },
    /// `%client-detached client`
    #[cfg(feature = "tmux_3_2")]
    ClientDetached(String),
    /// `%pane-mode-changed %pane`
    #[cfg(feature = "tmux_2_5")]
    PaneModeChanged(String),
    /// `%pause %pane`
    #[cfg(feature = "tmux_3_2")]
    Pause(String),
    /// `%continue %pane`
    #[cfg(feature = "tmux_3_2")]
    Continue(String),
    /// `%subscription-changed name $session @window window-index ... : value`
    #[cfg(feature = "tmux_3_2")]
    SubscriptionChanged {
        name: String,
        session_id: String,
        window_id: String,
        window_index: String,
    },
    /// `%paste-buffer-changed name`
    #[cfg(feature = "tmux_3_4")]
    PasteBufferChanged(String),
    /// `%paste-buffer-deleted name`
    #[cfg(feature = "tmux_3_4")]
    PasteBufferDeleted(String),
    /// `%config-error error`
    #[cfg(feature = "tmux_3_4")]
    ConfigError(String),
}

bitflags! {
    /// Which notifications a consumer wants — one flag per [`Notification`]
    /// variant, version-gated to match. `%output` is governed separately by
    /// [`Interest::output`].
    ///
    /// [`Interest::output`]: crate::control_mode::command::Interest::output
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct NotificationSet: u32 {
        #[cfg(feature = "tmux_1_8")]
        const SESSION_CHANGED        = 1 << 0;
        #[cfg(feature = "tmux_1_8")]
        const SESSION_RENAMED        = 1 << 1;
        #[cfg(feature = "tmux_1_8")]
        const SESSIONS_CHANGED       = 1 << 2;
        #[cfg(feature = "tmux_2_5")]
        const SESSION_WINDOW_CHANGED = 1 << 3;
        #[cfg(feature = "tmux_1_8")]
        const WINDOW_ADD             = 1 << 4;
        #[cfg(feature = "tmux_1_8")]
        const WINDOW_CLOSE           = 1 << 5;
        #[cfg(feature = "tmux_2_5")]
        const WINDOW_PANE_CHANGED    = 1 << 6;
        #[cfg(feature = "tmux_1_8")]
        const WINDOW_RENAMED         = 1 << 7;
        #[cfg(feature = "tmux_1_8")]
        const UNLINKED_WINDOW_ADD    = 1 << 8;
        #[cfg(feature = "tmux_3_3")]
        const UNLINKED_WINDOW_CLOSE  = 1 << 9;
        #[cfg(feature = "tmux_3_3")]
        const UNLINKED_WINDOW_RENAMED = 1 << 10;
        #[cfg(feature = "tmux_1_8")]
        const LAYOUT_CHANGE          = 1 << 11;
        #[cfg(feature = "tmux_2_4")]
        const CLIENT_SESSION_CHANGED = 1 << 12;
        #[cfg(feature = "tmux_3_2")]
        const CLIENT_DETACHED        = 1 << 13;
        #[cfg(feature = "tmux_2_5")]
        const PANE_MODE_CHANGED      = 1 << 14;
        #[cfg(feature = "tmux_3_2")]
        const PAUSE                  = 1 << 15;
        #[cfg(feature = "tmux_3_2")]
        const CONTINUE               = 1 << 16;
        #[cfg(feature = "tmux_3_2")]
        const SUBSCRIPTION_CHANGED   = 1 << 17;
        #[cfg(feature = "tmux_3_4")]
        const PASTE_BUFFER_CHANGED   = 1 << 18;
        #[cfg(feature = "tmux_3_4")]
        const PASTE_BUFFER_DELETED   = 1 << 19;
        #[cfg(feature = "tmux_3_4")]
        const CONFIG_ERROR           = 1 << 20;
    }
}
