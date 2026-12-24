//! Available memory, from the text of `/proc/meminfo`.

/// `MemAvailable` in whole MiB, or `None` when the text has no such line.
pub fn available_mib(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemAvailable:")?;
        let kib: u64 = rest.split_whitespace().next()?.parse().ok()?;
        Some(kib / 1024)
    })
}

#[cfg(test)]
mod tests {
    use super::available_mib;

    #[test]
    fn reads_mem_available_in_mib() {
        let text = "MemTotal: 50000000 kB\nMemFree: 1 kB\nMemAvailable:   8192000 kB\n";
        assert_eq!(available_mib(text), Some(8000));
    }

    #[test]
    fn a_file_without_the_line_reads_as_nothing() {
        assert_eq!(available_mib("MemTotal: 50000000 kB\n"), None);
        assert_eq!(available_mib(""), None);
        assert_eq!(available_mib("MemAvailable: lots kB\n"), None);
    }
}
