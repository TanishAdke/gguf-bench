use crate::victus::VictusTelemetry;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const GPU_HOTSPOT_THROTTLE_WARN_C: f64 = 87.0;
const CPU_TCTL_THROTTLE_WARN_C: f64 = 90.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetrySummary {
    pub samples: usize,
    pub power_source: String,
    pub baseline_sys_ram_mb: f64,
    pub peak_sys_ram_mb: f64,
    pub peak_process_rss_mb: f64,
    pub peak_ram_delta_mb: f64,
    pub avg_process_cpu_pct: f32,
    pub thermal_backend: String,
    pub peak_gpu_core_c: Option<f64>,
    pub peak_gpu_hotspot_c: Option<f64>,
    pub peak_cpu_tctl_c: Option<f64>,
    pub avg_socket_power_w: Option<f64>,
    pub peak_socket_power_w: Option<f64>,
    pub avg_stapm_w: Option<f64>,
    pub thermal_throttle_warning: bool,
}

pub struct TelemetryMonitor {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<MonitorAccum>>,
    handle: Option<JoinHandle<()>>,
}

struct MonitorAccum {
    samples: usize,
    baseline_sys_ram_mb: f64,
    peak_sys_ram_mb: f64,
    peak_process_rss_mb: f64,
    cpu_pct_sum: f64,
    thermal_backend: String,
    peak_gpu_core_c: Option<f64>,
    peak_gpu_hotspot_c: Option<f64>,
    peak_cpu_tctl_c: Option<f64>,
    socket_power_sum: f64,
    socket_power_n: usize,
    peak_socket_power_w: Option<f64>,
    stapm_sum: f64,
    stapm_n: usize,
}

impl TelemetryMonitor {
    pub fn power_source() -> &'static str {
        #[cfg(windows)]
        {
            #[repr(C)]
            struct SystemPowerStatus {
                ac_line_status: u8,
                battery_flag: u8,
                battery_life_percent: u8,
                system_status_flag: u8,
                battery_life_time: u32,
                battery_full_life_time: u32,
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
            }
            let mut st = SystemPowerStatus {
                ac_line_status: 255,
                battery_flag: 255,
                battery_life_percent: 255,
                system_status_flag: 0,
                battery_life_time: 0,
                battery_full_life_time: 0,
            };
            if unsafe { GetSystemPowerStatus(&mut st) } != 0 {
                return match st.ac_line_status {
                    1 => "AC",
                    0 => "Battery",
                    _ => "Unknown",
                };
            }
            "Unknown"
        }
        #[cfg(not(windows))]
        {
            "Unknown"
        }
    }

    pub fn baseline_sys_ram_mb() -> f64 {
        let mut sys = System::new();
        sys.refresh_memory();
        round1(sys.used_memory() as f64 / (1024.0 * 1024.0))
    }

    pub fn start(
        target_pid: u32,
        baseline_sys_ram_mb: f64,
        interval: Duration,
        telemetry_dll_dir: Option<PathBuf>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(MonitorAccum {
            samples: 0,
            baseline_sys_ram_mb,
            peak_sys_ram_mb: baseline_sys_ram_mb,
            peak_process_rss_mb: 0.0,
            cpu_pct_sum: 0.0,
            thermal_backend: "disabled".to_string(),
            peak_gpu_core_c: None,
            peak_gpu_hotspot_c: None,
            peak_cpu_tctl_c: None,
            socket_power_sum: 0.0,
            socket_power_n: 0,
            peak_socket_power_w: None,
            stapm_sum: 0.0,
            stapm_n: 0,
        }));

        let stop_bg = Arc::clone(&stop);
        let state_bg = Arc::clone(&state);

        let handle = thread::spawn(move || {
            let mut sys = System::new();
            let mut victus = VictusTelemetry::load(telemetry_dll_dir.as_deref());
            if let Ok(mut acc) = state_bg.lock() {
                acc.thermal_backend = victus.status.clone();
            }

            let pid = Pid::from_u32(target_pid);
            let proc_kind = ProcessRefreshKind::nothing().with_memory().with_cpu();

            while !stop_bg.load(Ordering::Relaxed) {
                sys.refresh_memory();
                sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, proc_kind);

                let used_mb = sys.used_memory() as f64 / (1024.0 * 1024.0);
                let (rss_mb, cpu_pct) = sys
                    .process(pid)
                    .map(|p| (p.memory() as f64 / (1024.0 * 1024.0), p.cpu_usage() as f64))
                    .unwrap_or((0.0, 0.0));

                let thermal = if victus.has_any_sensor() {
                    Some(victus.read())
                } else {
                    None
                };

                if let Ok(mut acc) = state_bg.lock() {
                    acc.samples += 1;
                    if used_mb > acc.peak_sys_ram_mb {
                        acc.peak_sys_ram_mb = used_mb;
                    }
                    if rss_mb > acc.peak_process_rss_mb {
                        acc.peak_process_rss_mb = rss_mb;
                    }
                    acc.cpu_pct_sum += cpu_pct;

                    if let Some(t) = thermal {
                        update_max(&mut acc.peak_gpu_core_c, t.gpu_core_c);
                        update_max(&mut acc.peak_gpu_hotspot_c, t.gpu_hotspot_c);
                        update_max(&mut acc.peak_cpu_tctl_c, t.cpu_tctl_c);
                        if let Some(w) = t.socket_power_w {
                            acc.socket_power_sum += w;
                            acc.socket_power_n += 1;
                            update_max(&mut acc.peak_socket_power_w, Some(w));
                        }
                        if let Some(w) = t.stapm_value_w {
                            acc.stapm_sum += w;
                            acc.stapm_n += 1;
                        }
                    }
                }

                thread::sleep(interval);
            }
        });

        Self {
            stop,
            state,
            handle: Some(handle),
        }
    }

    pub fn finish(mut self) -> TelemetrySummary {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let acc = self.state.lock().map(|g| {
            let samples = g.samples;
            let avg_cpu = if samples > 0 {
                (g.cpu_pct_sum / samples as f64) as f32
            } else {
                0.0
            };
            let avg_socket_power_w = if g.socket_power_n > 0 {
                Some(round1(g.socket_power_sum / g.socket_power_n as f64))
            } else {
                None
            };
            let avg_stapm_w = if g.stapm_n > 0 {
                Some(round1(g.stapm_sum / g.stapm_n as f64))
            } else {
                None
            };
            let thermal_throttle_warning = g
                .peak_gpu_hotspot_c
                .map(|t| t >= GPU_HOTSPOT_THROTTLE_WARN_C)
                .unwrap_or(false)
                || g.peak_cpu_tctl_c
                    .map(|t| t >= CPU_TCTL_THROTTLE_WARN_C)
                    .unwrap_or(false);

            TelemetrySummary {
                samples,
                power_source: Self::power_source().to_string(),
                baseline_sys_ram_mb: round1(g.baseline_sys_ram_mb),
                peak_sys_ram_mb: round1(g.peak_sys_ram_mb),
                peak_process_rss_mb: round1(g.peak_process_rss_mb),
                peak_ram_delta_mb: round1((g.peak_sys_ram_mb - g.baseline_sys_ram_mb).max(0.0)),
                avg_process_cpu_pct: (avg_cpu * 10.0).round() / 10.0,
                thermal_backend: g.thermal_backend.clone(),
                peak_gpu_core_c: g.peak_gpu_core_c.map(round1),
                peak_gpu_hotspot_c: g.peak_gpu_hotspot_c.map(round1),
                peak_cpu_tctl_c: g.peak_cpu_tctl_c.map(round1),
                avg_socket_power_w,
                peak_socket_power_w: g.peak_socket_power_w.map(round1),
                avg_stapm_w,
                thermal_throttle_warning,
            }
        });
        acc.unwrap_or_default()
    }
}

fn update_max(slot: &mut Option<f64>, val: Option<f64>) {
    if let Some(v) = val {
        *slot = Some(slot.map_or(v, |cur| cur.max(v)));
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
