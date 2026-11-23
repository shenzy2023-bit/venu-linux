//! Linux system resource monitor using `sysinfo` (CPU & physical RAM) and
//! `nvml-wrapper` (NVIDIA GPU utilization, falling back cleanly to `None`).

use nvml_wrapper::Nvml;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

use venu_core::platform::{StatsSnapshot, SystemStats};

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Read the busiest GPU's utilization from DRM sysfs.
///
/// AMD exposes `device/gpu_busy_percent`; Intel does not expose an equivalent
/// file, so those machines keep reporting `None` rather than a made-up value.
/// NVML is preferred when it is available because it covers NVIDIA too.
pub fn read_sysfs_gpu_percent(drm_root: &std::path::Path) -> Option<f32> {
    let entries = std::fs::read_dir(drm_root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path().join("device").join("gpu_busy_percent");
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        if let Ok(value) = text.trim().parse::<f32>() {
            return Some(value.clamp(0.0, 100.0));
        }
    }
    None
}

/// Samples global CPU utilization, physical RAM usage, and NVIDIA GPU usage.
pub struct LinuxSystemStats {
    system: System,
    nvml: Option<Nvml>,
}

impl Default for LinuxSystemStats {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxSystemStats {
    pub fn new() -> Self {
        let refresh = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        let mut system = System::new_with_specifics(refresh);
        // Prime the CPU baseline so the first caller-visible sample has a delta.
        system.refresh_cpu_usage();
        system.refresh_memory();
        let nvml = Nvml::init().ok();
        Self { system, nvml }
    }

    fn sample_gpu(&self) -> Option<f32> {
        if let Some(nvml) = self.nvml.as_ref() {
            if let Ok(device) = nvml.device_by_index(0) {
                if let Ok(rates) = device.utilization_rates() {
                    return Some(rates.gpu as f32);
                }
            }
        }
        read_sysfs_gpu_percent(std::path::Path::new("/sys/class/drm"))
    }

    #[cfg(test)]
    fn new_without_nvml() -> Self {
        let refresh = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        let mut system = System::new_with_specifics(refresh);
        system.refresh_cpu_usage();
        system.refresh_memory();
        Self { system, nvml: None }
    }
}

impl SystemStats for LinuxSystemStats {
    fn sample(&mut self) -> StatsSnapshot {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();

        let ram_used_gb = (self.system.used_memory() as f64 / BYTES_PER_GIB) as f32;
        let ram_total_gb = (self.system.total_memory() as f64 / BYTES_PER_GIB) as f32;

        StatsSnapshot {
            cpu_percent: self.system.global_cpu_usage().clamp(0.0, 100.0),
            ram_used_gb,
            ram_total_gb,
            gpu_percent: self.sample_gpu(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_reports_physical_ram_and_bounded_cpu() {
        let mut stats = LinuxSystemStats::new();
        let snap = stats.sample();
        assert!(snap.ram_total_gb > 0.0);
        assert!(snap.ram_used_gb >= 0.0);
        assert!(snap.ram_used_gb <= snap.ram_total_gb + 0.01);
        assert!((0.0..=100.0).contains(&snap.cpu_percent));
        if let Some(gpu) = snap.gpu_percent {
            assert!((0.0..=100.0).contains(&gpu));
        }
    }

    #[test]
    fn sysfs_gpu_percent_reads_amd_busy_file() {
        let root = std::env::temp_dir().join(format!("venu-gpu-{}", std::process::id()));
        let device = root.join("card0").join("device");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join("gpu_busy_percent"), "37\n").unwrap();
        assert_eq!(read_sysfs_gpu_percent(&root), Some(37.0));

        std::fs::write(device.join("gpu_busy_percent"), "250\n").unwrap();
        assert_eq!(read_sysfs_gpu_percent(&root), Some(100.0));

        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(read_sysfs_gpu_percent(&root), None);
    }

    #[test]
    fn sample_without_nvml_still_reports_cpu_and_ram() {
        let mut stats = LinuxSystemStats::new_without_nvml();
        let snap = stats.sample();
        assert!(snap.ram_total_gb > 0.0);
        assert!((0.0..=100.0).contains(&snap.cpu_percent));
        if let Some(gpu) = snap.gpu_percent {
            // AMD machines may still provide sysfs even without NVML.
            assert!((0.0..=100.0).contains(&gpu));
        }
    }
}
