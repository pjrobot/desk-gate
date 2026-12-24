//! `mise-tasks/install-rust` and `uninstall-rust`, staged into a temporary
//! DESTDIR: which files, with which modes, and that nothing is started.
//!
//! `systemctl`, `systemd-sysusers`, `cargo` and `sudo` are replaced on PATH
//! by stubs that record being called, so the tests can say the tasks never
//! call them.

#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Stage {
    dir: PathBuf,
}

impl Stage {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "desk-gate-install-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();
        for name in ["systemctl", "systemd-sysusers", "cargo", "sudo"] {
            let stub = stubs.join(name);
            std::fs::write(
                &stub,
                format!(
                    "#!/bin/sh\necho \"{name} $*\" >>\"{}\"\n",
                    dir.join("called").display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::create_dir_all(dir.join("root")).unwrap();
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    fn task(&self, name: &str, env: &[(&str, &str)]) -> Output {
        let path = format!(
            "{}:{}",
            self.dir.join("stubs").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new("sh");
        command
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("mise-tasks")
                    .join(name),
            )
            .env("PATH", path)
            .env("DESTDIR", self.root())
            .env("DESK_GATE_BIN", env!("CARGO_BIN_EXE_desk-gate"))
            .env_remove("PREFIX");
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    /// Every file under the stage's root, relative to it, with its mode.
    fn files(&self) -> Vec<(String, u32)> {
        fn walk(dir: &Path, root: &Path, found: &mut Vec<(String, u32)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, found);
                } else {
                    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
                    found.push((path.strip_prefix(root).unwrap().display().to_string(), mode));
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.root(), &self.root(), &mut found);
        found.sort();
        found
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }

    fn called(&self) -> String {
        std::fs::read_to_string(self.dir.join("called")).unwrap_or_default()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn out(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn installed() -> Vec<(String, u32)> {
    [
        ("etc/desk-gate/desk-gate.toml", 0o644),
        ("etc/desk-gate/desk-gate.toml.example", 0o644),
        ("etc/systemd/system/desk-gate-rs.service", 0o644),
        (
            "etc/systemd/system/desk-gate-rs.service.d/coexist.conf",
            0o644,
        ),
        ("etc/systemd/user/desk-gate-rs-agent.service", 0o644),
        ("etc/sysusers.d/desk-gate.conf", 0o644),
        ("usr/local/bin/desk-gate-rs", 0o755),
    ]
    .map(|(path, mode)| (path.to_string(), mode))
    .to_vec()
}

#[test]
fn it_installs_exactly_these_files_and_starts_nothing() {
    let stage = Stage::new();
    let output = stage.task("install-rust", &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert_eq!(stage.files(), installed());
    assert_eq!(
        stage.called(),
        "",
        "the task ran a command it must leave to the person"
    );
    // The binary is the one it was given, and runs.
    let version = Command::new(stage.root().join("usr/local/bin/desk-gate-rs"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("desk-gate "));
    // With no old config, the new one is the commented example: the defaults.
    assert_eq!(
        stage.read("etc/desk-gate/desk-gate.toml"),
        include_str!("../desk-gate.toml.example")
    );
}

#[test]
fn the_trial_never_shares_a_name_with_the_bash_install() {
    let stage = Stage::new();
    assert!(stage.task("install-rust", &[]).status.success());
    for (path, _) in stage.files() {
        let name = path.rsplit('/').next().unwrap();
        assert!(
            !matches!(name, "desk-gate" | "desk-gate.service" | "desk-gate.conf")
                || path == "etc/sysusers.d/desk-gate.conf",
            "{path} would replace part of the bash install"
        );
    }
}

#[test]
fn the_units_run_the_trial_binary_and_cannot_run_beside_the_bash_unit() {
    let stage = Stage::new();
    assert!(stage.task("install-rust", &[]).status.success());
    let daemon = stage.read("etc/systemd/system/desk-gate-rs.service");
    assert!(
        daemon.contains("\nExecStart=/usr/local/bin/desk-gate-rs daemon\n"),
        "{daemon}"
    );
    assert!(daemon.contains("\nExecStopPost=/usr/local/bin/desk-gate-rs close\n"));
    assert!(
        daemon.contains("\nUser=desk-gate\n") && daemon.contains("\nRuntimeDirectory=desk-gate\n")
    );
    assert!(
        !daemon.contains("bin/desk-gate "),
        "a command still names the bash script"
    );
    let agent = stage.read("etc/systemd/user/desk-gate-rs-agent.service");
    assert!(
        agent.contains("\nExecStart=/usr/local/bin/desk-gate-rs agent\n"),
        "{agent}"
    );
    let coexist = stage.read("etc/systemd/system/desk-gate-rs.service.d/coexist.conf");
    assert!(
        coexist.contains("\n[Unit]\nConflicts=desk-gate.service\nAfter=desk-gate.service\n"),
        "{coexist}"
    );
    // Enabling is the person's decision; nothing is linked into a target.
    assert!(
        !stage
            .root()
            .join("etc/systemd/system/multi-user.target.wants")
            .exists()
    );
}

#[test]
fn prefix_moves_the_binary_and_the_units_follow() {
    let stage = Stage::new();
    assert!(
        stage
            .task("install-rust", &[("PREFIX", "/opt/gate")])
            .status
            .success()
    );
    assert!(stage.root().join("opt/gate/bin/desk-gate-rs").exists());
    assert!(!stage.root().join("usr").exists());
    assert!(
        stage
            .read("etc/systemd/system/desk-gate-rs.service")
            .contains("ExecStart=/opt/gate/bin/desk-gate-rs daemon")
    );
    assert!(
        stage
            .read("etc/systemd/user/desk-gate-rs-agent.service")
            .contains("ExecStart=/opt/gate/bin/desk-gate-rs agent")
    );
}

#[test]
fn an_old_config_is_migrated_with_its_mode_and_left_in_place() {
    let stage = Stage::new();
    let conf = stage.root().join("etc/desk-gate/desk-gate.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    let text = "DESK_GATE_SOURCES=\"192.0.2.10\"\nDESK_GATE_USERS=\"ci-runner\"\n";
    std::fs::write(&conf, text).unwrap();
    std::fs::set_permissions(&conf, std::fs::Permissions::from_mode(0o640)).unwrap();
    let output = stage.task("install-rust", &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert!(out(&output).contains("migrated from"));
    let toml = stage.read("etc/desk-gate/desk-gate.toml");
    assert!(
        toml.contains("sources = [\"192.0.2.10\"]\nusers = [\"ci-runner\"]\n"),
        "{toml}"
    );
    let files = stage.files();
    assert!(files.contains(&("etc/desk-gate/desk-gate.toml".to_string(), 0o640)));
    assert!(files.contains(&("etc/desk-gate/desk-gate.conf".to_string(), 0o640)));
    assert_eq!(stage.read("etc/desk-gate/desk-gate.conf"), text);
}

#[test]
fn an_old_config_that_cannot_be_migrated_stops_the_install_and_writes_no_config() {
    let stage = Stage::new();
    let conf = stage.root().join("etc/desk-gate/desk-gate.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    std::fs::write(&conf, "DESK_GATE_SOURCES=\"$(hostname -i)\"\n").unwrap();
    let output = stage.task("install-rust", &[]);
    assert!(!output.status.success());
    assert!(out(&output).contains("line 1: "), "{}", out(&output));
    assert!(!stage.root().join("etc/desk-gate/desk-gate.toml").exists());
}

#[test]
fn an_existing_config_is_kept_on_reinstall() {
    let stage = Stage::new();
    assert!(stage.task("install-rust", &[]).status.success());
    let config = stage.root().join("etc/desk-gate/desk-gate.toml");
    std::fs::write(&config, "open_ttl = 90\n").unwrap();
    // Even with an old config beside it now.
    std::fs::write(
        stage.root().join("etc/desk-gate/desk-gate.conf"),
        "DESK_GATE_OPEN_TTL=45\n",
    )
    .unwrap();
    let output = stage.task("install-rust", &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "open_ttl = 90\n");
    assert!(out(&output).contains("kept as it was"));
}

#[test]
fn it_prints_each_privileged_step_and_the_way_back() {
    let stage = Stage::new();
    let output = stage.task("install-rust", &[]);
    let said = out(&output);
    for line in [
        "Nothing was started, stopped, enabled or reloaded.",
        "sudo systemd-sysusers",
        "sudo systemctl daemon-reload",
        "sudo systemctl start desk-gate-rs ",
        "systemctl --user start desk-gate-rs-agent",
        "sudo systemctl stop desk-gate-rs\n",
        "sudo systemctl start desk-gate ",
        "sudo mise-tasks/uninstall-rust",
    ] {
        assert!(said.contains(line), "missing {line:?} in:\n{said}");
    }
}

#[test]
fn uninstall_removes_what_install_put_there_and_keeps_the_configs() {
    let stage = Stage::new();
    std::fs::create_dir_all(stage.root().join("etc/desk-gate")).unwrap();
    std::fs::write(
        stage.root().join("etc/desk-gate/desk-gate.conf"),
        "DESK_GATE_OPEN_TTL=45\n",
    )
    .unwrap();
    // The bash install's files, which must survive both tasks.
    std::fs::create_dir_all(stage.root().join("usr/local/bin")).unwrap();
    std::fs::create_dir_all(stage.root().join("etc/systemd/system")).unwrap();
    std::fs::write(
        stage.root().join("usr/local/bin/desk-gate"),
        "#!/usr/bin/env bash\n",
    )
    .unwrap();
    std::fs::write(
        stage.root().join("etc/systemd/system/desk-gate.service"),
        "[Unit]\n",
    )
    .unwrap();
    assert!(stage.task("install-rust", &[]).status.success());
    assert_eq!(
        stage.read("usr/local/bin/desk-gate"),
        "#!/usr/bin/env bash\n"
    );
    assert_eq!(
        stage.read("etc/systemd/system/desk-gate.service"),
        "[Unit]\n"
    );

    let output = stage.task("uninstall-rust", &[]);
    assert!(output.status.success(), "{}", out(&output));
    let left: Vec<String> = stage.files().into_iter().map(|(path, _)| path).collect();
    assert_eq!(
        left,
        [
            "etc/desk-gate/desk-gate.conf",
            "etc/desk-gate/desk-gate.toml",
            "etc/systemd/system/desk-gate.service",
            "usr/local/bin/desk-gate"
        ]
    );
    assert!(
        !stage
            .root()
            .join("etc/systemd/system/desk-gate-rs.service.d")
            .exists()
    );
    assert_eq!(stage.called(), "");
    // Twice is fine.
    assert!(stage.task("uninstall-rust", &[]).status.success());
}

#[test]
fn it_refuses_a_binary_that_is_not_there_and_never_builds_as_root() {
    let stage = Stage::new();
    let output = stage.task(
        "install-rust",
        &[("DESK_GATE_BIN", "/nonexistent/desk-gate")],
    );
    assert!(!output.status.success());
    assert!(stage.files().is_empty(), "{:?}", stage.files());

    // Only root can check the rest: with no binary named, root is told to
    // build first, and cargo (the stub) is never run.
    if desk_gate::platform::linux::own_uid() == 0 {
        let output = Command::new("sh")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("mise-tasks/install-rust"))
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    stage.dir.join("stubs").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("DESTDIR", stage.root())
            .env_remove("DESK_GATE_BIN")
            .output()
            .unwrap();
        assert!(!stage.called().contains("cargo"), "{}", out(&output));
    }
}
