//! Idle from GNOME's Mutter, through `org.gnome.Mutter.IdleMonitor` on the
//! session bus. `GetIdletime` is polled; see [`super::next_poll`].

use std::time::Duration;

use zbus::Connection;

use super::Polled;
use crate::platform::{BackendError, IdleSource, Result};

pub fn open(threshold: Duration) -> Result<impl IdleSource> {
    let connection = zbus::block_on(
        zbus::connection::Builder::session()
            .method_timeout(Duration::from_secs(5))
            .build(),
    )
    .map_err(|e| BackendError(format!("session bus: {e}")))?;
    Polled::new("Mutter IdleMonitor", threshold, move || {
        idle_time(&connection)
    })
}

fn idle_time(connection: &Connection) -> Result<Duration> {
    let milliseconds: u64 = zbus::block_on(async {
        connection
            .call_method(
                Some("org.gnome.Mutter.IdleMonitor"),
                "/org/gnome/Mutter/IdleMonitor/Core",
                Some("org.gnome.Mutter.IdleMonitor"),
                "GetIdletime",
                &(),
            )
            .await?
            .body()
            .deserialize()
    })
    .map_err(|e| BackendError(e.to_string()))?;
    Ok(Duration::from_millis(milliseconds))
}
