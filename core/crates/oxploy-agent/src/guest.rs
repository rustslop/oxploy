use std::path::{Path, PathBuf};

use oxploy_domain::agent::HostSample;

const HOST_ROOT: &str = "/host";

pub struct Guest {
    root: PathBuf,
    cpu_before: Option<CpuTimes>,
}

#[derive(Debug, Clone, Copy)]
struct CpuTimes {
    busy: u64,
    total: u64,
}

impl Guest {
    pub fn mounted() -> Self {
        Self::at(PathBuf::from(HOST_ROOT))
    }

    fn at(root: PathBuf) -> Self {
        let mut guest = Self { root, cpu_before: None };
        guest.cpu_before = guest.cpu_times();
        guest
    }

    pub fn correct(&mut self, sample: &mut HostSample) {
        if let Some((total, available)) = self.read("proc/meminfo").and_then(|text| meminfo(&text))
        {
            sample.memory_total_bytes = total;
            sample.memory_used_bytes = total.saturating_sub(available);
        }
        if let Some((limit, used)) = self.cgroup_memory()
            && limit < sample.memory_total_bytes
        {
            sample.memory_total_bytes = limit;
            sample.memory_used_bytes = used.min(limit);
        }
        if let Some(uptime) = self.read("proc/uptime").and_then(|text| uptime(&text)) {
            sample.uptime_secs = uptime;
        }
        if let Some(cpus) = self.read("proc/cpuinfo").map(|text| cpu_count(&text))
            && cpus > 0
        {
            sample.cpu_count = cpus;
        }
        if let Some(now) = self.cpu_times()
            && let Some(before) = self.cpu_before.replace(now)
            && now.total > before.total
        {
            sample.cpu_percent =
                percent(now.busy.saturating_sub(before.busy), now.total - before.total);
        }
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(Path::new(path))).ok()
    }

    fn cpu_times(&self) -> Option<CpuTimes> {
        self.read("proc/stat").and_then(|text| cpu_times(&text))
    }

    fn cgroup_memory(&self) -> Option<(u64, u64)> {
        let number = |path: &str| self.read(path)?.trim().parse::<u64>().ok();
        let (limit, usage, stat, inactive) = if let Some(limit) = number("sys/fs/cgroup/memory.max")
        {
            (limit, "sys/fs/cgroup/memory.current", "sys/fs/cgroup/memory.stat", "inactive_file")
        } else {
            (
                number("sys/fs/cgroup/memory/memory.limit_in_bytes")?,
                "sys/fs/cgroup/memory/memory.usage_in_bytes",
                "sys/fs/cgroup/memory/memory.stat",
                "total_inactive_file",
            )
        };
        let cache = self.read(stat).and_then(|text| field(&text, inactive)).unwrap_or(0);
        Some((limit, number(usage)?.saturating_sub(cache)))
    }
}

fn field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()?.trim_end_matches(':') == name).then(|| words.next()?.parse().ok())?
    })
}

fn meminfo(text: &str) -> Option<(u64, u64)> {
    let bytes = |name| field(text, name).map(|kib| kib.saturating_mul(1024));
    Some((bytes("MemTotal")?, bytes("MemAvailable")?))
}

fn uptime(text: &str) -> Option<u64> {
    text.split_whitespace().next()?.split('.').next()?.parse().ok()
}

fn cpu_count(text: &str) -> u32 {
    let count = text.lines().filter(|line| line.starts_with("processor")).count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn cpu_times(text: &str) -> Option<CpuTimes> {
    let line = text.lines().find(|line| line.starts_with("cpu "))?;
    let ticks: Vec<u64> =
        line.split_whitespace().skip(1).take(8).map_while(|word| word.parse().ok()).collect();
    let idle = ticks.get(3)?.saturating_add(ticks.get(4).copied().unwrap_or(0));
    let total = ticks.iter().sum::<u64>();
    Some(CpuTimes { busy: total.saturating_sub(idle), total })
}

fn percent(part: u64, whole: u64) -> f64 {
    let hundredths = part.saturating_mul(10_000).checked_div(whole).unwrap_or(0);
    f64::from(u32::try_from(hundredths).unwrap_or(u32::MAX)) / 100.0
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let root =
                std::env::temp_dir().join(format!("oxploy-guest-{}-{name}", std::process::id()));
            let tree = Self(root);
            tree.write(files);
            tree
        }

        fn write(&self, files: &[(&str, &str)]) {
            for (path, content) in files {
                let path = self.0.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn physical_host() -> HostSample {
        HostSample {
            timestamp: 0,
            cpu_percent: 90.0,
            cpu_count: 64,
            memory_total_bytes: 256 * GIB,
            memory_used_bytes: 200 * GIB,
            disk_total_bytes: 1,
            disk_used_bytes: 1,
            uptime_secs: 9_000_000,
            load_1: 1.0,
            load_5: 1.0,
            load_15: 1.0,
        }
    }

    const MEMINFO: &str =
        "MemTotal:        4194304 kB\nMemFree:          524288 kB\nMemAvailable:    3145728 kB\n";

    #[test]
    fn takes_the_guests_figures_from_its_proc() {
        let tree = Tree::new(
            "proc",
            &[
                ("proc/meminfo", MEMINFO),
                ("proc/uptime", "3600.55 7000.00\n"),
                ("proc/cpuinfo", "processor\t: 0\nmodel name\t: x\n\nprocessor\t: 1\n"),
                ("proc/stat", "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 1 1 1 1\n"),
            ],
        );
        let mut guest = Guest::at(tree.0.clone());
        tree.write(&[("proc/stat", "cpu  200 0 200 1600 0 0 0 0 0 0\n")]);
        let mut sample = physical_host();
        guest.correct(&mut sample);

        assert_eq!(sample.memory_total_bytes, 4 * GIB);
        assert_eq!(sample.memory_used_bytes, GIB);
        assert_eq!(sample.uptime_secs, 3600);
        assert_eq!(sample.cpu_count, 2);
        assert!((sample.cpu_percent - 20.0).abs() < 0.001, "{}", sample.cpu_percent);
    }

    #[test]
    fn a_cgroup_limit_below_the_host_memory_wins() {
        let tree = Tree::new(
            "v2",
            &[
                ("sys/fs/cgroup/memory.max", "2147483648\n"),
                ("sys/fs/cgroup/memory.current", "1610612736\n"),
                ("sys/fs/cgroup/memory.stat", "anon 1\ninactive_file 536870912\n"),
            ],
        );
        let mut sample = physical_host();
        Guest::at(tree.0.clone()).correct(&mut sample);

        assert_eq!(sample.memory_total_bytes, 2 * GIB);
        assert_eq!(sample.memory_used_bytes, GIB);
    }

    #[test]
    fn reads_the_limit_of_cgroup_v1() {
        let tree = Tree::new(
            "v1",
            &[
                ("sys/fs/cgroup/memory/memory.limit_in_bytes", "2147483648\n"),
                ("sys/fs/cgroup/memory/memory.usage_in_bytes", "1073741824\n"),
                ("sys/fs/cgroup/memory/memory.stat", "total_inactive_file 0\n"),
            ],
        );
        let mut sample = physical_host();
        Guest::at(tree.0.clone()).correct(&mut sample);

        assert_eq!(sample.memory_total_bytes, 2 * GIB);
        assert_eq!(sample.memory_used_bytes, GIB);
    }

    #[test]
    fn no_limit_and_no_mounts_leave_the_sample_alone() {
        let tree = Tree::new("none", &[("sys/fs/cgroup/memory.max", "max\n")]);
        let mut sample = physical_host();
        Guest::at(tree.0.clone()).correct(&mut sample);
        assert_eq!(sample, physical_host());
    }
}
