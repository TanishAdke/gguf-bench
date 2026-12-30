use crate::gguf::GgufInfo;
use crate::telemetry::TelemetrySummary;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSample {
    pub task_id: String,
    pub category: String,
    pub repeat: u32,
    pub ttft_ms: f64,
    pub total_ms: f64,
    pub prompt_tokens: u64,
    pub predicted_tokens: u64,
    pub prompt_per_sec: f64,
    pub predicted_per_sec: f64,
    #[serde(default)]
    pub server_prompt_ms: Option<f64>,
    #[serde(default)]
    pub server_predicted_ms: Option<f64>,
    pub passed: bool,
    pub grade_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelBenchResult {
    pub gguf: GgufInfo,
    pub device: String,
    pub n_gpu_layers: i32,
    pub ctx_size: u32,
    pub repeats: u32,
    pub load_time_ms: f64,
    pub median_ttft_ms: f64,
    pub p95_ttft_ms: f64,
    pub median_decode_tps: f64,
    pub p95_decode_tps: f64,
    pub median_prefill_tps: f64,
    pub passed_tasks: usize,
    pub total_tasks: usize,
    pub accuracy_pct: f64,
    pub telemetry: TelemetrySummary,
    pub samples: Vec<TaskSample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub generated_unix_sec: u64,
    pub llama_server_path: String,
    pub eval_path: String,
    pub results: Vec<ModelBenchResult>,
}

impl BenchmarkReport {
    pub fn new(llama_server_path: String, eval_path: String, results: Vec<ModelBenchResult>) -> Self {
        let generated_unix_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            generated_unix_sec,
            llama_server_path,
            eval_path,
            results,
        }
    }

    pub fn write_all(&self, out_dir: &Path) -> io::Result<()> {
        fs::create_dir_all(out_dir)?;

        // 1. Full JSON report
        let json_path = out_dir.join("results.json");
        let json_str = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::other(format!("JSON serialize failed: {e}")))?;
        fs::write(&json_path, json_str)?;

        // 2. Flat CSV summary
        let csv_path = out_dir.join("summary.csv");
        let mut wtr = csv::Writer::from_path(&csv_path)
            .map_err(|e| io::Error::other(format!("CSV open failed: {e}")))?;
        wtr.write_record([
            "model",
            "quant",
            "size_mb",
            "device",
            "power_source",
            "ctx_size",
            "ngl",
            "load_ms",
            "median_ttft_ms",
            "p95_ttft_ms",
            "median_decode_tps",
            "median_prefill_tps",
            "accuracy_pct",
            "passed",
            "total",
            "peak_rss_mb",
            "peak_sys_ram_delta_mb",
            "est_kv_fp16_4k_mb",
            "peak_gpu_core_c",
            "peak_gpu_hotspot_c",
            "peak_cpu_tctl_c",
            "avg_socket_w",
            "throttle_warn",
        ])
        .map_err(|e| io::Error::other(e.to_string()))?;

        for r in &self.results {
            wtr.write_record([
                r.gguf.file_name.clone(),
                r.gguf.quant_label.clone(),
                format!("{:.1}", r.gguf.file_size_mb),
                r.device.clone(),
                r.telemetry.power_source.clone(),
                r.ctx_size.to_string(),
                r.n_gpu_layers.to_string(),
                format!("{:.0}", r.load_time_ms),
                format!("{:.1}", r.median_ttft_ms),
                format!("{:.1}", r.p95_ttft_ms),
                format!("{:.2}", r.median_decode_tps),
                format!("{:.2}", r.median_prefill_tps),
                format!("{:.1}", r.accuracy_pct),
                r.passed_tasks.to_string(),
                r.total_tasks.to_string(),
                format!("{:.1}", r.telemetry.peak_process_rss_mb),
                format!("{:.1}", r.telemetry.peak_ram_delta_mb),
                r.gguf
                    .estimated_kv_fp16_mb_per_4k
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_default(),
                opt_fmt(r.telemetry.peak_gpu_core_c),
                opt_fmt(r.telemetry.peak_gpu_hotspot_c),
                opt_fmt(r.telemetry.peak_cpu_tctl_c),
                opt_fmt(r.telemetry.avg_socket_power_w),
                r.telemetry.thermal_throttle_warning.to_string(),
            ])
            .map_err(|e| io::Error::other(e.to_string()))?;
        }
        wtr.flush()?;

        // 3. Markdown report table
        let md_path = out_dir.join("summary.md");
        let mut md = File::create(&md_path)?;
        write!(md, "{}", self.to_markdown_table())?;
        Ok(())
    }

    pub fn to_markdown_table(&self) -> String {
        let mut s = String::new();
        s.push_str("# gguf-bench Summary\n\n");
        s.push_str("| Model | Quant | Size (MB) | Device | Power | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |\n");
        s.push_str("| :--- | :--- | ---: | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for r in &self.results {
            let gpu_t = match (r.telemetry.peak_gpu_core_c, r.telemetry.peak_gpu_hotspot_c) {
                (Some(c), Some(h)) => format!("{c:.0}/{h:.0}"),
                (Some(c), None) => format!("{c:.0}/-"),
                (None, Some(h)) => format!("-/{h:.0}"),
                (None, None) => "-".to_string(),
            };
            let cpu_t = r
                .telemetry
                .peak_cpu_tctl_c
                .map(|v| format!("{v:.0}"))
                .unwrap_or_else(|| "-".to_string());
            let avg_w = r
                .telemetry
                .avg_socket_power_w
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "-".to_string());
            let warn = if r.telemetry.thermal_throttle_warning {
                " !"
            } else {
                ""
            };
            s.push_str(&format!(
                "| `{}` | `{}` | {:.1} | `{}` | {} | {} | {:.0} | {:.1} | {:.2} | {:.1} | {:.1}% ({}/{}) | {:.1} | {}{} | {} | {} |\n",
                r.gguf.file_name,
                r.gguf.quant_label,
                r.gguf.file_size_mb,
                r.device,
                r.telemetry.power_source,
                r.ctx_size,
                r.load_time_ms,
                r.median_ttft_ms,
                r.median_decode_tps,
                r.median_prefill_tps,
                r.accuracy_pct,
                r.passed_tasks,
                r.total_tasks,
                r.telemetry.peak_process_rss_mb,
                gpu_t,
                warn,
                cpu_t,
                avg_w,
            ));
        }
        s
    }
}

fn opt_fmt(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.1}")).unwrap_or_default()
}

pub fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((values.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    values[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_median_and_p95() {
        let mut vals = vec![50.0, 10.0, 30.0, 20.0, 40.0];
        assert_eq!(percentile(&mut vals, 0.5), 30.0);
        assert_eq!(percentile(&mut vals, 0.95), 50.0);
    }
}
