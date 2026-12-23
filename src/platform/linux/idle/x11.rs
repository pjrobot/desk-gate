//! Idle from an X server, through the XScreenSaver extension's
//! `QueryInfo`, polled; see [`super::next_poll`].

use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::screensaver::ConnectionExt as _;

use super::Polled;
use crate::platform::{BackendError, IdleSource, Result};

pub fn open(threshold: Duration) -> Result<impl IdleSource> {
    let (connection, screen) =
        x11rb::connect(None).map_err(|e| BackendError(format!("no X display: {e}")))?;
    let root = connection.setup().roots[screen].root;
    Polled::new("XScreenSaver", threshold, move || {
        let info = connection
            .screensaver_query_info(root)
            .map_err(|e| BackendError(e.to_string()))?
            .reply()
            .map_err(|e| BackendError(e.to_string()))?;
        Ok(Duration::from_millis(info.ms_since_user_input.into()))
    })
}
