use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Debug, Clone, Default, Serialize)]
pub struct TelemetrySummary {
    pub samples: usize,
    pub baseline_sys_ram_mb: f64,
    pub peak_sys_ram_mb: f64,
    pub peak_process_rss_mb: f64,
    pub peak_ram_delta_mb: f64,
    pub avg_process_cpu_pct: f32,
    // Populated in Phase 3 via victus-thermal-rs ADLX/RyzenAdj DLLs:
    pub peak_gpu_core_c: Option<f64>,
    pub peak_gpu_hotspot_c: Option<f64>,
    pub peak_cpu_tctl_c: Option<f64>,
    pub avg_socket_power_w: Option<f64>,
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
}

impl TelemetryMonitor {
    pub fn baseline_sys_ram_mb() -> f64 {
        let mut sys = System::new();
        sys.refresh_memory();
        round1(sys.used_memory() as f64 / (1024.0 * 1024.0))
    }

    pub fn start(target_pid: u32, baseline_sys_ram_mb: f64, interval: Duration) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(MonitorAccum {
            samples: 0,
            baseline_sys_ram_mb,
            peak_sys_ram_mb: baseline_sys_ram_mb,
            peak_process_rss_mb: 0.0,
            cpu_pct_sum: 0.0,
        }));

        let stop_bg = Arc::clone(&stop);
        let state_bg = Arc::clone(&state);

        let handle = thread::spawn(move || {
            let mut sys = System::new();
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

                if let Ok(mut acc) = state_bg.lock() {
                    acc.samples += 1;
                    if used_mb > acc.peak_sys_ram_mb {
                        acc.peak_sys_ram_mb = used_mb;
                    }
                    if rss_mb > acc.peak_process_rss_mb {
                        acc.peak_process_rss_mb = rss_mb;
                    }
                    acc.cpu_pct_sum += cpu_pct;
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
            TelemetrySummary {
                samples,
                baseline_sys_ram_mb: round1(g.baseline_sys_ram_mb),
                peak_sys_ram_mb: round1(g.peak_sys_ram_mb),
                peak_process_rss_mb: round1(g.peak_process_rss_mb),
                peak_ram_delta_mb: round1((g.peak_sys_ram_mb - g.baseline_sys_ram_mb).max(0.0)),
                avg_process_cpu_pct: (avg_cpu * 10.0).round() / 10.0,
                peak_gpu_core_c: None,
                peak_gpu_hotspot_c: None,
                peak_cpu_tctl_c: None,
                avg_socket_power_w: None,
            }
        });
        acc.unwrap_or_default()
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
