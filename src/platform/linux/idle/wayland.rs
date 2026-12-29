//! Idle from the Wayland compositor, through `ext-idle-notify-v1`.
//!
//! The notification is made with `get_idle_notification`, the request that
//! respects idle inhibitors: a film or a video call that inhibits idling
//! keeps the desk "in use", as it keeps the screen on. The compositor counts
//! only Wayland's own inhibitors here; [`super::inhibit`] sees to the others.

use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1, ext_idle_notifier_v1,
};

use crate::platform::{BackendError, IdleSource, Result};

struct State {
    idle: bool,
    changed: bool,
}

pub struct ExtIdleNotify {
    queue: EventQueue<State>,
    state: State,
    // Kept so the compositor keeps the notification alive.
    _notification: ext_idle_notification_v1::ExtIdleNotificationV1,
}

fn error(what: &str, e: impl std::fmt::Display) -> BackendError {
    BackendError(format!("{what}: {e}"))
}

impl ExtIdleNotify {
    pub fn open(threshold: Duration) -> Result<Self> {
        let connection =
            Connection::connect_to_env().map_err(|e| error("no Wayland display", e))?;
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|e| error("Wayland registry", e))?;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals
            .bind(&handle, 1..=1, ())
            .map_err(|e| error("no wl_seat", e))?;
        let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 = globals
            .bind(&handle, 1..=1, ())
            .map_err(|e| error("the compositor has no ext_idle_notifier_v1", e))?;
        let timeout = u32::try_from(threshold.as_millis()).unwrap_or(u32::MAX);
        let notification = notifier.get_idle_notification(timeout, &seat, &handle, ());
        let mut source = Self {
            queue,
            state: State {
                idle: false,
                changed: false,
            },
            _notification: notification,
        };
        // One round trip, so a compositor that refuses the request is found
        // out here and not on the first wait.
        source
            .queue
            .roundtrip(&mut source.state)
            .map_err(|e| error("Wayland round trip", e))?;
        Ok(source)
    }
}

impl IdleSource for ExtIdleNotify {
    fn wait(&mut self, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(|e| error("Wayland dispatch", e))?;
            if self.state.changed {
                self.state.changed = false;
                return Ok(self.state.idle);
            }
            self.queue.flush().map_err(|e| error("Wayland flush", e))?;
            // None means events arrived meanwhile: dispatch them first.
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(self.state.idle);
            }
            let wait = Timespec {
                tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
                tv_nsec: left.subsec_nanos().into(),
            };
            let fd = guard.connection_fd();
            let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
            match poll(&mut fds, Some(&wait)) {
                Ok(0) => return Ok(self.state.idle),
                Ok(_) => {
                    guard.read().map_err(|e| error("Wayland read", e))?;
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(error("poll", e)),
            }
        }
    }

    fn name(&self) -> &'static str {
        "ext-idle-notify-v1"
    }
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let idle = match event {
            ext_idle_notification_v1::Event::Idled => true,
            ext_idle_notification_v1::Event::Resumed => false,
            _ => return,
        };
        state.changed |= idle != state.idle;
        state.idle = idle;
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ext_idle_notifier_v1::ExtIdleNotifierV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ext_idle_notifier_v1::ExtIdleNotifierV1,
        _: ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
