//! The tray on Linux: the app is a StatusNotifierItem on the session bus.
//!
//! This is the protocol KDE Plasma's tray speaks, and GNOME's with the
//! AppIndicator extension. Speaking it directly, and not through
//! libayatana-appindicator, is what gives the icon a tooltip and a left
//! click. `ksni` serves it from a thread of its own, over zbus, and has
//! nothing to do with the window's event loop.

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Category, Icon, MenuItem, ToolTip};
use tauri::image::Image;
use tauri::{AppHandle, Manager};

use super::{Entry, Shown, TRAY_ID, dispatch, picture};
use crate::gate::TrayState;
use crate::menu_text::menu_text;

struct Item {
    app: AppHandle,
    shown: Shown,
}

/// The state's picture as the protocol wants it: ARGB, most significant byte
/// first. Empty if the PNG could not be read, which a test rules out.
fn pixmap(state: TrayState) -> Vec<Icon> {
    let Ok(image) = Image::from_bytes(picture(state)) else {
        return Vec::new();
    };
    let mut data = image.rgba().to_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    let side = |pixels: u32| i32::try_from(pixels).unwrap_or(0);
    vec![Icon {
        width: side(image.width()),
        height: side(image.height()),
        data,
    }]
}

/// A tooltip's text may carry markup, so what is not markup is escaped.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        TRAY_ID.to_string()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn title(&self) -> String {
        "desk-gate".to_string()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        pixmap(self.shown.state)
    }

    /// The sentence `desk-gate status` prints, and under it whether the gate
    /// is deciding by itself.
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.shown.tooltip.clone(),
            description: plain(&self.shown.text.mode),
            ..Default::default()
        }
    }

    /// A left click on the icon.
    fn activate(&mut self, _x: i32, _y: i32) {
        crate::window::show(&self.app);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.shown
            .menu()
            .into_iter()
            .map(|entry| match entry {
                Entry::Line(label) => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                Entry::Separator => MenuItem::Separator,
                Entry::Choice { id, label, enabled } => StandardItem {
                    label: label.to_string(),
                    enabled,
                    activate: Box::new(move |item: &mut Item| dispatch(&item.app, id)),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }
}

pub fn build(app: &AppHandle) -> Result<(), ksni::Error> {
    let item = Item {
        app: app.clone(),
        shown: Shown {
            state: TrayState::Unreachable,
            tooltip: "desk-gate".to_string(),
            text: menu_text(None, 0, &desk_gate::clock::SystemZone::new()),
        },
    };
    // At login the app may start before the desktop's tray does. Without
    // this, starting first would be an error; with it, the icon appears when
    // the tray does.
    let handle = item.assume_sni_available(true).spawn()?;
    app.manage(handle);
    Ok(())
}

pub fn show(app: &AppHandle, shown: &Shown) {
    if let Some(handle) = app.try_state::<Handle<Item>>() {
        // Updating the item tells the desktop to read it again.
        handle.update(|item| item.shown = shown.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_picture_the_protocol_can_carry() {
        for state in [
            TrayState::Allowed,
            TrayState::Blocked,
            TrayState::Safety,
            TrayState::OverrideAllow,
            TrayState::OverrideBlock,
            TrayState::Unreachable,
        ] {
            let icons = pixmap(state);
            let [icon] = icons.as_slice() else {
                panic!("{state:?} has no picture");
            };
            assert_eq!((icon.width, icon.height), (64, 64));
            assert_eq!(icon.data.len(), 64 * 64 * 4);
            // The corner outside the gatehouse is clear, and alpha comes first.
            assert_eq!(icon.data[4 * 63], 0, "{state:?}");
            assert!(
                icon.data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[0] == 0xff)
            );
        }
    }

    #[test]
    fn the_blocked_grille_is_red_once_the_bytes_are_turned() {
        let icon = &pixmap(TrayState::Blocked)[0];
        // The gap between the first two bars, half way down: column 5, row 10
        // of the 16 by 16 art, four pixels to each.
        let at = 4 * ((10 * 4 + 1) * 64 + 5 * 4 + 1);
        assert_eq!(icon.data[at..at + 4], [0xff, 0xe5, 0x53, 0x4b]);
    }

    #[test]
    fn markup_in_a_tooltip_is_escaped() {
        assert_eq!(plain("a <b> & c"), "a &lt;b> &amp; c");
    }
}
