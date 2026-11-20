//! Linux system resource monitor using `sysinfo` (CPU & physical RAM) and
//! `nvml-wrapper` (NVIDIA GPU utilization, falling back cleanly to `None`).

use nvml_wrapper::Nvml;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

use venu_core::platform::{StatsSnapshot, SystemStats};

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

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
        let nvml = self.nvml.as_ref()?;
        let device = nvml.device_by_index(0).ok()?;
        let rates = device.utilization_rates().ok()?;
        Some(rates.gpu as f32)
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
    fn sample_without_nvml_returns_none_gpu_cleanly() {
        let mut stats = LinuxSystemStats::new_without_nvml();
        let snap = stats.sample();
        assert!(snap.gpu_percent.is_none());
        assert!(snap.ram_total_gb > 0.0);
        assert!((0.0..=100.0).contains(&snap.cpu_percent));
    }
}
