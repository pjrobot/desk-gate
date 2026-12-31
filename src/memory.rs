//! Memory: what `/proc/meminfo` says of it, and how much to keep free.

const GIB: u64 = 1024;

/// The memory floor in MiB where `desk-gate.toml` sets none: a quarter of
/// the installed memory to the nearest GiB, from 2 to 8 GiB. A starting point,
/// not a measured figure. 8 GiB where the
/// installed memory can't be read, which blocks sooner than any other.
pub fn automatic_floor_mib(installed_mib: Option<u64>) -> u64 {
    let Some(installed) = installed_mib else {
        return 8 * GIB;
    };
    let gib = installed.saturating_add(2 * GIB) / (4 * GIB);
    gib.clamp(2, 8) * GIB
}

/// `MemAvailable` in whole MiB, or `None` when the text has no such line.
pub fn available_mib(meminfo: &str) -> Option<u64> {
    mib_of(meminfo, "MemAvailable:")
}

/// `MemTotal` in whole MiB: the installed memory, less what the firmware and
/// the kernel keep for themselves.
pub fn installed_mib(meminfo: &str) -> Option<u64> {
    mib_of(meminfo, "MemTotal:")
}

fn mib_of(meminfo: &str, name: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix(name)?;
        let kib: u64 = rest.split_whitespace().next()?.parse().ok()?;
        Some(kib / 1024)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mem_available_in_mib() {
        let text = "MemTotal: 50000000 kB\nMemFree: 1 kB\nMemAvailable:   8192000 kB\n";
        assert_eq!(available_mib(text), Some(8000));
        assert_eq!(installed_mib(text), Some(48_828));
    }

    #[test]
    fn the_automatic_floor_is_a_quarter_from_2_to_8_gib() {
        // Installed, and what is left of it for the system to report.
        for (installed, floor) in [
            (0, 2),
            (4 * GIB, 2),
            (8 * GIB, 2),
            (12 * GIB, 3),
            (16 * GIB, 4),
            (15 * GIB + 400, 4),
            (24 * GIB, 6),
            (32 * GIB, 8),
            (31 * GIB, 8),
            (48 * GIB, 8),
            (46 * GIB + 900, 8),
            (128 * GIB, 8),
            (u64::MAX, 8),
        ] {
            assert_eq!(
                automatic_floor_mib(Some(installed)),
                floor * GIB,
                "{installed} MiB"
            );
        }
        assert_eq!(automatic_floor_mib(None), 8 * GIB);
    }

    #[test]
    fn a_file_without_the_line_reads_as_nothing() {
        assert_eq!(available_mib("MemTotal: 50000000 kB\n"), None);
        assert_eq!(available_mib(""), None);
        assert_eq!(available_mib("MemAvailable: lots kB\n"), None);
        assert_eq!(installed_mib("MemAvailable: 1024 kB\n"), None);
    }
}
