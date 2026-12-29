//! Whether the app starts when the person logs in.
//!
//! An installed app does, for everyone, until someone turns it off for
//! themselves: the Linux package brings a login entry for the whole machine,
//! and so does the Windows installer. A program that was only built has no
//! such entry, and then the setting makes one for this person.

#[cfg(target_os = "linux")]
pub use linux::{is_on, set};
#[cfg(not(target_os = "linux"))]
pub use other::{is_on, set};

/// The desktop's own login entries (the XDG autostart specification). An
/// entry in the person's directory replaces the machine's of the same name,
/// and `Hidden=true` in it means there is none.
#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::{fs, io};

    use tauri::AppHandle;

    use crate::HIDDEN_ARG;

    const ENTRY: &str = "autostart/desk-gate-tray.desktop";

    pub fn is_on(_app: &AppHandle) -> Result<bool, String> {
        Entries::here()?.is_on().map_err(|e| e.to_string())
    }

    pub fn set(_app: &AppHandle, on: bool) -> Result<(), String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        Entries::here()?
            .set(on, &program)
            .map_err(|e| e.to_string())
    }

    struct Entries {
        own: PathBuf,
        machine: Vec<PathBuf>,
    }

    impl Entries {
        fn here() -> Result<Self, String> {
            let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
            let own = set("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| set("HOME").map(|home| Path::new(&home).join(".config")))
                .ok_or("HOME is not set")?;
            let machine = set("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
            Ok(Self {
                own: own.join(ENTRY),
                machine: std::env::split_paths(&machine)
                    .map(|dir| dir.join(ENTRY))
                    .collect(),
            })
        }

        fn machine_has_one(&self) -> bool {
            self.machine.iter().any(|entry| entry.exists())
        }

        fn is_on(&self) -> io::Result<bool> {
            match fs::read_to_string(&self.own) {
                Ok(entry) => Ok(!is_hidden(&entry)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(self.machine_has_one()),
                Err(e) => Err(e),
            }
        }

        fn set(&self, on: bool, program: &Path) -> io::Result<()> {
            // With the machine's entry in place, on is having none of one's own.
            if on == self.machine_has_one() {
                return match fs::remove_file(&self.own) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                };
            }
            let how = if on {
                format!("Exec={} {HIDDEN_ARG}", quoted(program))
            } else {
                "Hidden=true".to_string()
            };
            if let Some(dir) = self.own.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(
                &self.own,
                format!("[Desktop Entry]\nType=Application\nName=desk-gate\n{how}\n"),
            )
        }
    }

    /// Whether an entry says not to start. GNOME's tools have a key of their
    /// own for it.
    fn is_hidden(entry: &str) -> bool {
        entry
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
            .any(|pair| {
                matches!(
                    pair,
                    ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false")
                )
            })
    }

    /// A path as an `Exec=` line wants it: quoted, and with the backslashes
    /// of the quoting escaped once more, as in every value of the file.
    fn quoted(program: &Path) -> String {
        let mut text = String::from("\"");
        for letter in program.to_string_lossy().chars() {
            match letter {
                '"' | '`' | '$' => text.extend(['\\', '\\', letter]),
                '\\' => text.push_str("\\\\\\\\"),
                '%' => text.push_str("%%"),
                _ => text.push(letter),
            }
        }
        text.push('"');
        text
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn entries(name: &str, installed: bool) -> Entries {
            let root =
                std::env::temp_dir().join(format!("desk-gate-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let machine = root.join("etc").join(ENTRY);
            fs::create_dir_all(machine.parent().unwrap()).unwrap();
            if installed {
                fs::write(
                    &machine,
                    "[Desktop Entry]\nExec=/usr/bin/desk-gate-tray --hidden\n",
                )
                .unwrap();
            }
            Entries {
                own: root.join("home").join(ENTRY),
                machine: vec![machine],
            }
        }

        #[test]
        fn installed_it_is_on_until_turned_off_and_on_again_is_the_machines_entry() {
            let entries = entries("installed", true);
            let program = Path::new("/somewhere/else");
            assert!(entries.is_on().unwrap());
            entries.set(false, program).unwrap();
            assert!(!entries.is_on().unwrap());
            entries.set(true, program).unwrap();
            assert!(entries.is_on().unwrap());
            assert!(!entries.own.exists());
        }

        #[test]
        fn an_entry_an_older_version_wrote_is_on_and_can_be_turned_off() {
            let entries = entries("older", true);
            fs::create_dir_all(entries.own.parent().unwrap()).unwrap();
            fs::write(&entries.own, "[Desktop Entry]\nExec=/old/copy --hidden\n").unwrap();
            assert!(entries.is_on().unwrap());
            entries.set(false, Path::new("/x")).unwrap();
            assert!(!entries.is_on().unwrap());
        }

        #[test]
        fn a_program_that_was_only_built_is_off_until_turned_on() {
            let entries = entries("built", false);
            assert!(!entries.is_on().unwrap());
            entries.set(true, Path::new("/my builds/50%/tray")).unwrap();
            assert!(entries.is_on().unwrap());
            let entry = fs::read_to_string(&entries.own).unwrap();
            assert!(
                entry.contains("Exec=\"/my builds/50%%/tray\" --hidden\n"),
                "{entry}"
            );
            entries.set(false, Path::new("/x")).unwrap();
            assert!(!entries.own.exists());
        }

        #[test]
        fn what_a_desktops_own_settings_turned_off_is_off() {
            assert!(is_hidden("[Desktop Entry]\nHidden=true\n"));
            assert!(is_hidden("X-GNOME-Autostart-enabled = false"));
            assert!(!is_hidden("[Desktop Entry]\nHidden=false\nExec=x\n"));
        }
    }
}

/// Windows and macOS. A person may not change the entry the installer made
/// for the machine, so turning it off leaves a note for this person, and the
/// app ends at once when a login entry starts it all the same.
#[cfg(not(target_os = "linux"))]
mod other {
    use std::path::PathBuf;
    use std::{fs, io};

    use tauri::{AppHandle, Manager};
    use tauri_plugin_autostart::ManagerExt;

    fn note(app: &AppHandle) -> Result<PathBuf, String> {
        let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
        Ok(dir.join("not-at-login"))
    }

    pub fn is_on(app: &AppHandle) -> Result<bool, String> {
        if note(app)?.exists() {
            return Ok(false);
        }
        app.autolaunch().is_enabled().map_err(|e| e.to_string())
    }

    pub fn set(app: &AppHandle, on: bool) -> Result<(), String> {
        let note = note(app)?;
        if !on {
            if let Some(dir) = note.parent() {
                fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            return fs::write(&note, "").map_err(|e| e.to_string());
        }
        match fs::remove_file(&note) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        if is_on(app)? {
            return Ok(());
        }
        app.autolaunch().enable().map_err(|e| e.to_string())
    }
}
