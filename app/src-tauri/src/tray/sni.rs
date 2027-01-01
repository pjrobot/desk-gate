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

use super::{Entry, Shown, TRAY_ID, dispatch, pictures};
use crate::gate::TrayState;
use crate::menu_text::menu_text;

struct Item {
    app: AppHandle,
    shown: Shown,
}

/// The state's picture in every size, as the protocol wants it: ARGB, most
/// significant byte first. A PNG that cannot be read is left out, which a test
/// rules out.
fn pixmaps(state: TrayState) -> Vec<Icon> {
    let side = |pixels: u32| i32::try_from(pixels).unwrap_or(0);
    pictures(state)
        .into_iter()
        .filter_map(|png| Image::from_bytes(png).ok())
        .map(|image| {
            let mut data = image.rgba().to_vec();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            Icon {
                width: side(image.width()),
                height: side(image.height()),
                data,
            }
        })
        .collect()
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
        pixmaps(self.shown.state)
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
    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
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
                    activate: Box::new(move |item: &mut Item, _token| dispatch(&item.app, id)),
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
    use super::super::SIDES;
    use super::*;

    /// A state, its drawing, and the colour named in it.
    const DRAWN: [(TrayState, &str); 6] = [
        (
            TrayState::Allowed,
            include_str!("../../../src/icons/allowed.svg"),
        ),
        (
            TrayState::Blocked,
            include_str!("../../../src/icons/blocked.svg"),
        ),
        (
            TrayState::Safety,
            include_str!("../../../src/icons/safety.svg"),
        ),
        (
            TrayState::OverrideAllow,
            include_str!("../../../src/icons/override_allow.svg"),
        ),
        (
            TrayState::OverrideBlock,
            include_str!("../../../src/icons/override_block.svg"),
        ),
        (
            TrayState::Unreachable,
            include_str!("../../../src/icons/unreachable.svg"),
        ),
    ];

    #[test]
    fn every_state_has_a_picture_of_every_size_in_its_drawings_colour() {
        for (state, svg) in DRAWN {
            let hex = svg.split("color=\"#").nth(1).expect("a colour");
            let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex");
            // Alpha comes first.
            let solid = [0xff, channel(0), channel(2), channel(4)];

            let icons = pixmaps(state);
            let sides: Vec<i32> = icons.iter().map(|icon| icon.width).collect();
            assert_eq!(sides, SIDES.map(|side| side as i32), "{state:?}");
            for icon in icons {
                assert_eq!(icon.width, icon.height);
                assert_eq!(icon.data.len(), 4 * (icon.width * icon.height) as usize);
                let pixels = icon.data.as_chunks::<4>().0;
                assert_eq!(pixels[0][0], 0, "{state:?}: the corner is clear");
                assert!(pixels.contains(&solid), "{state:?} at {}", icon.width);
            }
        }
    }

    #[test]
    fn markup_in_a_tooltip_is_escaped() {
        assert_eq!(plain("a <b> & c"), "a &lt;b> &amp; c");
    }
}
