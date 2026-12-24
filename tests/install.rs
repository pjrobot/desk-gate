//! The install route, staged into a temporary DESTDIR: `scripts/dist.sh`
//! assembling the release tree and tarball, that tree's `install.sh` and
//! `uninstall.sh`, and `mise-tasks/install` going through the same script.
//! Which files, with which modes, and that nothing is started.
//!
//! `systemctl`, `systemd-sysusers`, `cargo` and `sudo` are replaced on PATH
//! by stubs that record being called, so the tests can say the scripts never
//! call them.

#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// Says that a test could not run here, where the test harness does not hide
/// it: a skipped test otherwise looks the same as a passed one.
fn skipped(test: &str, why: &str) {
    use std::io::Write as _;
    let line = format!("SKIPPED {test}: {why}\n");
    match std::fs::OpenOptions::new().write(true).open("/dev/stderr") {
        Ok(mut stderr) => {
            let _ = stderr.write_all(line.as_bytes());
        }
        Err(_) => eprint!("{line}"),
    }
}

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
        self.run(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("mise-tasks")
                .join(name),
            &[],
            env,
        )
    }

    /// Runs `script` with the stubs first on PATH and DESTDIR set to the
    /// stage's root.
    fn run(&self, script: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!(
            "{}:{}",
            self.dir.join("stubs").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new("sh");
        command
            .arg(script)
            .args(args)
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
        ("etc/systemd/system/desk-gate.service", 0o644),
        ("etc/systemd/user/desk-gate-agent.service", 0o644),
        ("etc/sysusers.d/desk-gate.conf", 0o644),
        ("usr/local/bin/desk-gate", 0o755),
        (
            "usr/local/share/bash-completion/completions/desk-gate",
            0o644,
        ),
        (
            "usr/local/share/doc/desk-gate/desk-gate.toml.example",
            0o644,
        ),
        (
            "usr/local/share/doc/desk-gate/ollama.service.d/desk-gate.conf",
            0o644,
        ),
        (
            "usr/local/share/fish/vendor_completions.d/desk-gate.fish",
            0o644,
        ),
        ("usr/local/share/licenses/desk-gate/LICENSE", 0o644),
        ("usr/local/share/zsh/site-functions/_desk-gate", 0o644),
    ]
    .map(|(path, mode)| (path.to_string(), mode))
    .to_vec()
}

fn version() -> String {
    format!("desk-gate {}", env!("CARGO_PKG_VERSION"))
}

#[test]
fn it_installs_exactly_these_files_and_starts_nothing() {
    let stage = Stage::new();
    let output = stage.task("install", &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert_eq!(stage.files(), installed());
    assert_eq!(
        stage.called(),
        "",
        "the task ran a command it must leave to the person"
    );
    // The binary is the one it was given, and runs.
    let ran = Command::new(stage.root().join("usr/local/bin/desk-gate"))
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim_end(), version());
    // With no old config, the new one is the commented example: the defaults.
    assert_eq!(
        stage.read("etc/desk-gate/desk-gate.toml"),
        include_str!("../desk-gate.toml.example")
    );
    // Enabling is the person's decision; nothing is linked into a target.
    assert!(
        !stage
            .root()
            .join("etc/systemd/system/multi-user.target.wants")
            .exists()
    );
}

/// What a release publishes for one architecture, built from this checkout
/// with the test's own binary standing in for the static one.
fn release(stage: &Stage) -> PathBuf {
    let dist = stage.dir.join("dist");
    let output = stage.run(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/dist.sh"),
        &[
            "--archive",
            env!("CARGO_BIN_EXE_desk-gate"),
            "x86_64",
            dist.to_str().unwrap(),
        ],
        &[],
    );
    assert!(output.status.success(), "{}", out(&output));
    dist
}

#[test]
fn the_release_tarball_holds_exactly_these_files_and_its_checksum_verifies() {
    let stage = Stage::new();
    let dist = release(&stage);
    let check = Command::new("sha256sum")
        .args(["-c", "desk-gate-linux-x86_64.tar.gz.sha256"])
        .current_dir(&dist)
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", out(&check));

    let listing = Command::new("tar")
        .args(["-tvzf", "desk-gate-linux-x86_64.tar.gz"])
        .current_dir(&dist)
        .output()
        .unwrap();
    let top = format!("desk-gate-{}-linux-x86_64", env!("CARGO_PKG_VERSION"));
    let mut entries: Vec<(String, String)> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter(|line| !line.starts_with('d'))
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            // Owned by root, whoever built it.
            assert_eq!(fields[1], "0/0", "{line}");
            let path = fields.last().unwrap().strip_prefix(&top).expect(line);
            (
                path.trim_start_matches('/').to_string(),
                fields[0].to_string(),
            )
        })
        .collect();
    entries.sort();
    let expected = [
        ("CHANGELOG.md", "-rw-r--r--"),
        ("LICENSE", "-rw-r--r--"),
        ("README.md", "-rw-r--r--"),
        ("completions/_desk-gate", "-rw-r--r--"),
        ("completions/desk-gate.bash", "-rw-r--r--"),
        ("completions/desk-gate.fish", "-rw-r--r--"),
        ("desk-gate", "-rwxr-xr-x"),
        ("desk-gate.toml.example", "-rw-r--r--"),
        ("install.sh", "-rwxr-xr-x"),
        ("systemd/desk-gate-agent.service", "-rw-r--r--"),
        ("systemd/desk-gate.service", "-rw-r--r--"),
        ("systemd/ollama.service.d/desk-gate.conf", "-rw-r--r--"),
        ("sysusers.d/desk-gate.conf", "-rw-r--r--"),
        ("uninstall.sh", "-rwxr-xr-x"),
    ]
    .map(|(path, mode)| (path.to_string(), mode.to_string()));
    assert_eq!(entries, expected);
}

#[test]
fn the_unpacked_tarball_installs_what_the_task_installs_and_uninstalls_it() {
    let stage = Stage::new();
    let dist = release(&stage);
    let unpacked = stage.dir.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    let untar = Command::new("tar")
        .args([
            "-xzf",
            dist.join("desk-gate-linux-x86_64.tar.gz").to_str().unwrap(),
        ])
        .current_dir(&unpacked)
        .output()
        .unwrap();
    assert!(untar.status.success(), "{}", out(&untar));
    let tree = unpacked.join(format!(
        "desk-gate-{}-linux-x86_64",
        env!("CARGO_PKG_VERSION")
    ));

    let output = stage.run(&tree.join("install.sh"), &[], &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert_eq!(stage.files(), installed());

    let output = stage.run(&tree.join("uninstall.sh"), &[], &[]);
    assert!(output.status.success(), "{}", out(&output));
    let left: Vec<String> = stage.files().into_iter().map(|(path, _)| path).collect();
    assert_eq!(left, ["etc/desk-gate/desk-gate.toml"]);
    assert_eq!(stage.called(), "");
}

#[test]
fn a_tree_with_a_file_missing_installs_nothing() {
    let stage = Stage::new();
    let dist = release(&stage);
    let tree = dist.join(format!(
        "desk-gate-{}-linux-x86_64",
        env!("CARGO_PKG_VERSION")
    ));
    std::fs::remove_file(tree.join("sysusers.d/desk-gate.conf")).unwrap();
    let output = stage.run(&tree.join("install.sh"), &[], &[]);
    assert!(!output.status.success());
    assert!(out(&output).contains("sysusers.d/desk-gate.conf is missing"));
    assert!(stage.files().is_empty(), "{:?}", stage.files());
}

#[test]
fn the_units_run_the_installed_binary_as_the_daemons_own_user() {
    let stage = Stage::new();
    assert!(stage.task("install", &[]).status.success());
    let daemon = stage.read("etc/systemd/system/desk-gate.service");
    assert!(
        daemon.contains("\nExecStart=/usr/local/bin/desk-gate daemon\n"),
        "{daemon}"
    );
    assert!(daemon.contains("\nExecStopPost=/usr/local/bin/desk-gate close\n"));
    assert!(
        daemon.contains("\nUser=desk-gate\n") && daemon.contains("\nRuntimeDirectory=desk-gate\n")
    );
    let agent = stage.read("etc/systemd/user/desk-gate-agent.service");
    assert!(
        agent.contains("\nExecStart=/usr/local/bin/desk-gate agent\n"),
        "{agent}"
    );
    assert_eq!(
        stage.read("etc/sysusers.d/desk-gate.conf").lines().last(),
        Some("u desk-gate - \"desk-gate daemon\" - -")
    );
}

#[test]
fn prefix_moves_the_program_and_the_units_follow() {
    let stage = Stage::new();
    assert!(
        stage
            .task("install", &[("PREFIX", "/opt/gate")])
            .status
            .success()
    );
    assert!(stage.root().join("opt/gate/bin/desk-gate").exists());
    assert!(
        stage
            .root()
            .join("opt/gate/share/zsh/site-functions/_desk-gate")
            .exists()
    );
    assert!(!stage.root().join("usr").exists());
    assert!(
        stage
            .read("etc/systemd/system/desk-gate.service")
            .contains("ExecStart=/opt/gate/bin/desk-gate daemon")
    );
    assert!(
        stage
            .read("etc/systemd/user/desk-gate-agent.service")
            .contains("ExecStart=/opt/gate/bin/desk-gate agent")
    );
    // And uninstall finds them there.
    assert!(
        stage
            .task("uninstall", &[("PREFIX", "/opt/gate")])
            .status
            .success()
    );
    assert!(!stage.root().join("opt/gate/bin/desk-gate").exists());
}

#[test]
fn an_old_config_is_migrated_with_its_mode_and_left_in_place() {
    let stage = Stage::new();
    let conf = stage.root().join("etc/desk-gate/desk-gate.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    let text = "DESK_GATE_SOURCES=\"192.0.2.10\"\nDESK_GATE_USERS=\"ci-runner\"\n";
    std::fs::write(&conf, text).unwrap();
    std::fs::set_permissions(&conf, std::fs::Permissions::from_mode(0o640)).unwrap();
    let output = stage.task("install", &[]);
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
fn an_old_config_that_cannot_be_migrated_fails_the_install_and_writes_no_config() {
    let stage = Stage::new();
    let conf = stage.root().join("etc/desk-gate/desk-gate.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    std::fs::write(&conf, "DESK_GATE_SOURCES=\"$(hostname -i)\"\n").unwrap();
    let output = stage.task("install", &[]);
    assert!(!output.status.success());
    let said = out(&output);
    assert!(said.contains("line 1: "), "{said}");
    // It says what is and is not done, and how to finish.
    assert!(
        said.contains("everything but the config is installed"),
        "{said}"
    );
    assert!(said.contains("desk-gate migrate-config"), "{said}");
    assert!(!stage.root().join("etc/desk-gate/desk-gate.toml").exists());
    assert!(stage.root().join("usr/local/bin/desk-gate").exists());
}

#[test]
fn an_existing_config_is_kept_on_reinstall() {
    let stage = Stage::new();
    assert!(stage.task("install", &[]).status.success());
    let config = stage.root().join("etc/desk-gate/desk-gate.toml");
    std::fs::write(&config, "open_ttl = 90\n").unwrap();
    // Even with an old config beside it now.
    std::fs::write(
        stage.root().join("etc/desk-gate/desk-gate.conf"),
        "DESK_GATE_OPEN_TTL=45\n",
    )
    .unwrap();
    let output = stage.task("install", &[]);
    assert!(output.status.success(), "{}", out(&output));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "open_ttl = 90\n");
    assert!(out(&output).contains("kept as it was"));
    // Nothing half-written is left beside what was replaced.
    assert!(
        stage
            .files()
            .iter()
            .all(|(path, _)| !path.ends_with(".new"))
    );
}

#[test]
fn it_prints_each_step_it_left_to_the_person() {
    let stage = Stage::new();
    let output = stage.task("install", &[]);
    let said = out(&output);
    for line in [
        &format!("Installed {} as ", version())[..],
        "Nothing was started, stopped, enabled or reloaded.",
        "sudo systemd-sysusers",
        "sudo systemctl daemon-reload",
        "sudo systemctl enable --now desk-gate ",
        "systemctl --user enable --now desk-gate-agent",
        "desk-gate status",
    ] {
        assert!(said.contains(line), "missing {line:?} in:\n{said}");
    }
    // A new install is told nothing about upgrading.
    assert!(!said.contains("Upgrading from desk-gate 0.1"), "{said}");
    assert!(!said.contains("desk-gate-rs"), "{said}");
}

#[test]
fn over_a_0_1_install_it_replaces_the_script_and_unit_and_points_at_the_user_drop_in() {
    let stage = Stage::new();
    let root = stage.root();
    let dropin = root.join("etc/systemd/system/desk-gate.service.d/override.conf");
    let other = root.join("etc/systemd/system/desk-gate.service.d/limits.conf");
    for dir in [
        "usr/local/bin",
        "etc/systemd/system/desk-gate.service.d",
        "etc/desk-gate",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(
        root.join("usr/local/bin/desk-gate"),
        "#!/usr/bin/env bash\n",
    )
    .unwrap();
    std::fs::write(
        root.join("etc/systemd/system/desk-gate.service"),
        "[Service]\nExecStart=/usr/local/bin/desk-gate watch\n",
    )
    .unwrap();
    std::fs::write(&dropin, "[Service]\nUser=someone\n").unwrap();
    std::fs::write(&other, "[Service]\nMemoryMax=1G\n").unwrap();
    std::fs::write(
        root.join("etc/desk-gate/desk-gate.conf"),
        "DESK_GATE_SOURCES=\"192.0.2.10\"\n",
    )
    .unwrap();

    let output = stage.task("install", &[]);
    assert!(output.status.success(), "{}", out(&output));
    let said = out(&output);
    assert!(said.contains("Upgrading from desk-gate 0.1"), "{said}");
    assert!(
        said.contains(&format!("sudo rm {}", dropin.display())),
        "{said}"
    );
    assert!(!said.contains("limits.conf"), "{said}");
    assert!(said.contains("sudo systemctl restart desk-gate"), "{said}");

    // The program and the unit are the new ones; the config came across.
    let ran = Command::new(root.join("usr/local/bin/desk-gate"))
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim_end(), version());
    assert!(
        stage
            .read("etc/systemd/system/desk-gate.service")
            .contains("\nUser=desk-gate\n")
    );
    assert!(
        stage
            .read("etc/desk-gate/desk-gate.toml")
            .contains("sources = [\"192.0.2.10\"]")
    );
    // Removing a drop-in is left to the person: both are as they were.
    assert_eq!(
        std::fs::read_to_string(&dropin).unwrap(),
        "[Service]\nUser=someone\n"
    );
    assert!(other.exists());
    assert_eq!(stage.called(), "");
}

#[test]
fn over_a_trial_install_it_says_how_to_remove_the_trial_and_removes_nothing() {
    let stage = Stage::new();
    let root = stage.root();
    for dir in [
        "usr/local/bin",
        "etc/systemd/system/desk-gate-rs.service.d",
        "etc/systemd/user",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let trial = [
        "usr/local/bin/desk-gate-rs",
        "etc/systemd/system/desk-gate-rs.service",
        "etc/systemd/system/desk-gate-rs.service.d/coexist.conf",
        "etc/systemd/user/desk-gate-rs-agent.service",
    ];
    for file in trial {
        std::fs::write(root.join(file), "trial\n").unwrap();
    }
    let output = stage.task("install", &[]);
    assert!(output.status.success(), "{}", out(&output));
    let said = out(&output);
    assert!(
        said.contains("sudo systemctl stop desk-gate-rs\n"),
        "{said}"
    );
    let removal = said
        .lines()
        .find(|line| line.trim_start().starts_with("sudo rm -r "))
        .expect(&said);
    for path in [
        "usr/local/bin/desk-gate-rs",
        "etc/systemd/system/desk-gate-rs.service",
        "etc/systemd/system/desk-gate-rs.service.d",
        "etc/systemd/user/desk-gate-rs-agent.service",
    ] {
        let path = root.join(path).display().to_string();
        assert!(removal.split(' ').any(|word| word == path), "{removal}");
    }
    for file in trial {
        assert_eq!(stage.read(file), "trial\n");
    }
}

#[test]
fn uninstall_removes_what_install_put_there_and_keeps_the_config() {
    let stage = Stage::new();
    std::fs::create_dir_all(stage.root().join("etc/desk-gate")).unwrap();
    std::fs::write(
        stage.root().join("etc/desk-gate/desk-gate.conf"),
        "DESK_GATE_OPEN_TTL=45\n",
    )
    .unwrap();
    // Someone else's completion, in a directory desk-gate also uses.
    let theirs = "usr/local/share/zsh/site-functions/_other";
    std::fs::create_dir_all(stage.root().join(theirs).parent().unwrap()).unwrap();
    std::fs::write(stage.root().join(theirs), "#compdef other\n").unwrap();
    assert!(stage.task("install", &[]).status.success());

    let output = stage.task("uninstall", &[]);
    assert!(output.status.success(), "{}", out(&output));
    let left: Vec<String> = stage.files().into_iter().map(|(path, _)| path).collect();
    assert_eq!(
        left,
        [
            "etc/desk-gate/desk-gate.conf",
            "etc/desk-gate/desk-gate.toml",
            theirs
        ]
    );
    assert!(!stage.root().join("usr/local/share/doc/desk-gate").exists());
    assert!(
        !stage
            .root()
            .join("usr/local/share/licenses/desk-gate")
            .exists()
    );
    assert_eq!(stage.called(), "");
    // Twice is fine.
    assert!(stage.task("uninstall", &[]).status.success());
}

#[test]
fn it_refuses_a_binary_that_is_not_there_and_never_builds_as_root() {
    let stage = Stage::new();
    let output = stage.task("install", &[("DESK_GATE_BIN", "/nonexistent/desk-gate")]);
    assert!(!output.status.success());
    assert!(stage.files().is_empty(), "{:?}", stage.files());

    // Only root can check the rest: with no binary named, root is told to
    // build first, and cargo (the stub) is never run.
    if desk_gate::platform::linux::own_uid() == 0 {
        let output = Command::new("sh")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("mise-tasks/install"))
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

#[test]
fn without_destdir_and_without_root_nothing_is_attempted() {
    // As root this would be a real install: only an unprivileged run can ask.
    if desk_gate::platform::linux::own_uid() == 0 {
        skipped(
            "without_destdir_and_without_root_nothing_is_attempted",
            "the tests are running as root",
        );
        return;
    }
    let stage = Stage::new();
    for script in ["install.sh", "uninstall.sh"] {
        let output = Command::new("sh")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("packaging/linux")
                    .join(script),
            )
            .env_remove("DESTDIR")
            .env_remove("PREFIX")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{script}");
        assert!(
            out(&output).contains("needs root") || out(&output).contains("is missing"),
            "{}",
            out(&output)
        );
    }
    assert!(stage.files().is_empty());
}
