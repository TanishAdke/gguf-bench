mod client;
mod eval;
mod gguf;
mod metrics;
mod report;
mod runner;
mod telemetry;
mod victus;

use clap::{Parser, Subcommand};
use client::stream_completion;
use eval::{grade_response, load_eval_tasks};
use gguf::inspect_gguf;
use metrics::{percentile, BenchmarkReport, ModelBenchResult, TaskSample};
use runner::{ServerConfig, ServerGuard};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use telemetry::TelemetryMonitor;
use victus::VictusTelemetry;

#[derive(Parser)]
#[command(
    name = "gguf-bench",
    version,
    about = "Local GGUF quantization benchmarker (TTFT, tok/s, RAM, eval accuracy, thermals)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Parse GGUF binary headers without loading weights into memory.
    Inspect {
        /// One or more .gguf files or directories containing .gguf files.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Probe read-only HP Victus ADLX / RyzenAdj thermal sensors.
    Sensors {
        /// Directory containing ThermalInterop.dll / libryzenadj.dll (from victus-thermal-rs/vendor).
        #[arg(long)]
        telemetry_dll_dir: PathBuf,
    },
    /// Generate a self-contained interactive HTML/SVG Pareto dashboard from results.json files.
    Report {
        /// One or more results.json files (pass --input multiple times to compare runs).
        #[arg(long = "input", required = true)]
        inputs: Vec<PathBuf>,
        /// Output HTML file path.
        #[arg(long, default_value = "docs/dashboard.html")]
        out: PathBuf,
        /// Dashboard heading / page title.
        #[arg(long, default_value = "gguf-bench — HP Victus Quantization Dashboard")]
        title: String,
    },
    /// Run the eval suite across one or more quantized GGUF models.
    Run {
        /// Model files or directories containing .gguf files.
        #[arg(long, required = true)]
        models: Vec<PathBuf>,
        /// Path to JSONL evaluation suite.
        #[arg(long, default_value = "evals/starter.jsonl")]
        eval: PathBuf,
        /// Path to llama-server executable.
        #[arg(long, default_value = "tools/llama.cpp/llama-server.exe")]
        server: PathBuf,
        /// Vulkan / backend device identifier (e.g. Vulkan0). Use "cpu" with --ngl 0.
        #[arg(long, default_value = "Vulkan0")]
        device: String,
        /// Number of GPU layers to offload (-1 / 99 for full offload, 0 for CPU-only).
        #[arg(long, default_value_t = 99)]
        ngl: i32,
        /// Context window size.
        #[arg(long, default_value_t = 2048)]
        ctx_size: u32,
        /// CPU threads for prompt/fallback layers.
        #[arg(long)]
        threads: Option<u32>,
        /// Timed repeats per task (after 1 warmup request per model).
        #[arg(long, default_value_t = 1)]
        repeats: u32,
        /// Max seconds to cool down between models.
        #[arg(long, default_value_t = 5)]
        cooldown_sec: u64,
        /// Optional target GPU/CPU temp (°C) for early exit from cooldown once settled.
        #[arg(long)]
        cooldown_temp_c: Option<f64>,
        /// Directory containing victus-thermal-rs vendor DLLs (read-only telemetry).
        #[arg(long)]
        telemetry_dll_dir: Option<PathBuf>,
        /// Local port for llama-server.
        #[arg(long, default_value_t = 18089)]
        port: u16,
        /// Output directory for results.json, summary.csv, summary.md.
        #[arg(long, default_value = "results/latest")]
        out: PathBuf,
        /// Limit number of eval tasks (useful for quick smoke tests).
        #[arg(long)]
        limit: Option<usize>,
    },
}

fn collect_gguf_files(inputs: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(p)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|path| {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("gguf"))
                        .unwrap_or(false)
                })
                .collect();
            entries.sort();
            out.extend(entries);
        } else {
            out.push(p.clone());
        }
    }
    Ok(out)
}

fn cmd_inspect(paths: &[PathBuf]) -> io::Result<()> {
    let files = collect_gguf_files(paths)?;
    if files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No .gguf files found",
        ));
    }
    println!(
        "{:<42} {:<16} {:>9} {:<8} {:>7} {:>12}",
        "File", "Quant", "Size(MB)", "Arch", "Layers", "KV(4k FP16)"
    );
    println!("{}", "-".repeat(100));
    for f in files {
        let info = inspect_gguf(&f)?;
        println!(
            "{:<42} {:<16} {:>9.1} {:<8} {:>7} {:>9.1} MB",
            info.file_name,
            info.quant_label,
            info.file_size_mb,
            info.architecture.as_deref().unwrap_or("-"),
            info.block_count
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into()),
            info.estimated_kv_fp16_mb_per_4k.unwrap_or(0.0),
        );
    }
    Ok(())
}

fn cmd_sensors(dll_dir: &Path) -> io::Result<()> {
    let mut v = VictusTelemetry::load(Some(dll_dir));
    println!(
        "Power: {} | Telemetry status: {}",
        TelemetryMonitor::power_source(),
        v.status
    );
    if !v.has_any_sensor() {
        return Ok(());
    }
    let s = v.read();
    println!(
        "GPU core: {} °C | GPU hotspot: {} °C | CPU Tctl: {} °C | Socket power: {} W | STAPM: {} W",
        fmt_opt(s.gpu_core_c),
        fmt_opt(s.gpu_hotspot_c),
        fmt_opt(s.cpu_tctl_c),
        fmt_opt(s.socket_power_w),
        fmt_opt(s.stapm_value_w),
    );
    Ok(())
}

fn fmt_opt(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "-".to_string())
}

fn wait_cooldown(max_sec: u64, target_c: Option<f64>, sensors: Option<&mut VictusTelemetry>) {
    if max_sec == 0 {
        return;
    }
    let Some(target) = target_c else {
        println!("  cooling down {max_sec}s...");
        thread::sleep(Duration::from_secs(max_sec));
        return;
    };
    let Some(v) = sensors.filter(|s| s.has_any_sensor()) else {
        println!("  cooling down {max_sec}s (no thermal sensors active)...");
        thread::sleep(Duration::from_secs(max_sec));
        return;
    };
    println!("  cooldown gate: target <= {target:.1} °C (max {max_sec}s)...");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(max_sec) {
        let s = v.read();
        let hottest = s
            .gpu_hotspot_c
            .or(s.gpu_core_c)
            .into_iter()
            .chain(s.cpu_tctl_c)
            .fold(f64::NEG_INFINITY, f64::max);
        if hottest.is_finite() && hottest <= target {
            println!(
                "  settled at {:.1} °C after {:.1}s",
                hottest,
                start.elapsed().as_secs_f64()
            );
            return;
        }
        thread::sleep(Duration::from_secs(1));
    }
    println!("  cooldown reached max {max_sec}s");
}

#[allow(clippy::too_many_arguments)]
fn cmd_run(
    models: &[PathBuf],
    eval_path: &Path,
    server_path: &Path,
    device: &str,
    ngl: i32,
    ctx_size: u32,
    threads: Option<u32>,
    repeats: u32,
    cooldown_sec: u64,
    cooldown_temp_c: Option<f64>,
    telemetry_dll_dir: Option<&Path>,
    port: u16,
    out_dir: &Path,
    limit: Option<usize>,
) -> io::Result<()> {
    let model_files = collect_gguf_files(models)?;
    if model_files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No .gguf models found",
        ));
    }
    if !server_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("llama-server not found at {}", server_path.display()),
        ));
    }

    let mut tasks = load_eval_tasks(eval_path)?;
    if let Some(n) = limit {
        tasks.truncate(n);
    }
    if tasks.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Eval suite is empty",
        ));
    }

    let dev_opt = if device.eq_ignore_ascii_case("cpu") || ngl == 0 {
        None
    } else {
        Some(device)
    };
    let dev_label = dev_opt.unwrap_or("CPU");

    let stop_tokens = vec!["<|im_end|>".to_string(), "<|endoftext|>".to_string()];
    let mut cooldown_sensors = if cooldown_temp_c.is_some() && model_files.len() > 1 {
        Some(VictusTelemetry::load(telemetry_dll_dir))
    } else {
        None
    };
    let mut results = Vec::new();

    for (idx, model_path) in model_files.iter().enumerate() {
        let info = inspect_gguf(model_path)?;
        println!(
            "\n[{}/{}] {} ({}, {:.1} MB) on {} [{}] (ctx={}, ngl={})",
            idx + 1,
            model_files.len(),
            info.file_name,
            info.quant_label,
            info.file_size_mb,
            dev_label,
            TelemetryMonitor::power_source(),
            ctx_size,
            ngl
        );

        let baseline_ram = TelemetryMonitor::baseline_sys_ram_mb();
        let load_start = Instant::now();
        let server = ServerGuard::start(&ServerConfig {
            llama_server_path: server_path,
            model_path,
            port,
            ctx_size,
            n_gpu_layers: ngl,
            device: dev_opt,
            threads,
            startup_timeout: Duration::from_secs(90),
        })?;
        let load_time_ms = load_start.elapsed().as_secs_f64() * 1000.0;
        println!("  loaded in {:.0} ms (pid {})", load_time_ms, server.pid);

        let monitor = TelemetryMonitor::start(
            server.pid,
            baseline_ram,
            Duration::from_millis(200),
            telemetry_dll_dir.map(|p| p.to_path_buf()),
        );

        // 1 unmeasured warmup request so shader compilation / Vulkan buffers settle.
        let _ = stream_completion(
            port,
            "<|im_start|>user\nSay ok.<|im_end|>\n<|im_start|>assistant\n",
            8,
            0.0,
            42,
            false,
            &stop_tokens,
            Duration::from_secs(60),
        );

        let mut samples = Vec::new();
        let mut ttfts = Vec::new();
        let mut decodes = Vec::new();
        let mut prefills = Vec::new();
        let mut passed_first_pass = 0usize;

        for task in &tasks {
            for r in 0..repeats.max(1) {
                let res = stream_completion(
                    port,
                    &task.prompt,
                    task.max_tokens,
                    0.0,
                    42,
                    false,
                    &stop_tokens,
                    Duration::from_secs(90),
                )?;
                let grade = grade_response(task, &res.content);
                if r == 0 && grade.passed {
                    passed_first_pass += 1;
                }
                println!(
                    "  [{}] {:<22} r={} ttft={:>6.1}ms dec={:>5.1} tok/s ({})",
                    if grade.passed { "PASS" } else { "FAIL" },
                    task.id,
                    r + 1,
                    res.ttft_ms,
                    res.predicted_per_sec,
                    grade.reason
                );

                ttfts.push(res.ttft_ms);
                decodes.push(res.predicted_per_sec);
                if res.prompt_per_sec > 0.0 {
                    prefills.push(res.prompt_per_sec);
                }
                samples.push(TaskSample {
                    task_id: task.id.clone(),
                    category: task.category.clone(),
                    repeat: r + 1,
                    ttft_ms: (res.ttft_ms * 10.0).round() / 10.0,
                    total_ms: (res.total_ms * 10.0).round() / 10.0,
                    prompt_tokens: res.prompt_tokens,
                    predicted_tokens: res.predicted_tokens,
                    prompt_per_sec: (res.prompt_per_sec * 100.0).round() / 100.0,
                    predicted_per_sec: (res.predicted_per_sec * 100.0).round() / 100.0,
                    server_prompt_ms: res.server_prompt_ms.map(|v| (v * 10.0).round() / 10.0),
                    server_predicted_ms: res.server_predicted_ms.map(|v| (v * 10.0).round() / 10.0),
                    passed: grade.passed,
                    grade_reason: grade.reason,
                });
            }
        }

        let telemetry = monitor.finish();
        server.stop();

        let median_ttft_ms = percentile(&mut ttfts, 0.50);
        let p95_ttft_ms = percentile(&mut ttfts, 0.95);
        let median_decode_tps = percentile(&mut decodes, 0.50);
        let p95_decode_tps = percentile(&mut decodes, 0.95);
        let median_prefill_tps = percentile(&mut prefills, 0.50);
        let accuracy_pct = (passed_first_pass as f64 / tasks.len() as f64) * 100.0;

        println!(
            "  => median TTFT {:.1} ms | decode {:.2} tok/s | acc {:.1}% ({}/{}) | peak RSS {:.1} MB | GPU {} / {} °C | CPU {} °C | avg {} W{}",
            median_ttft_ms,
            median_decode_tps,
            accuracy_pct,
            passed_first_pass,
            tasks.len(),
            telemetry.peak_process_rss_mb,
            fmt_opt(telemetry.peak_gpu_core_c),
            fmt_opt(telemetry.peak_gpu_hotspot_c),
            fmt_opt(telemetry.peak_cpu_tctl_c),
            fmt_opt(telemetry.avg_socket_power_w),
            if telemetry.thermal_throttle_warning { " [THROTTLE WARN]" } else { "" },
        );

        results.push(ModelBenchResult {
            gguf: info,
            device: dev_label.to_string(),
            n_gpu_layers: ngl,
            ctx_size,
            repeats: repeats.max(1),
            load_time_ms,
            median_ttft_ms,
            p95_ttft_ms,
            median_decode_tps,
            p95_decode_tps,
            median_prefill_tps,
            passed_tasks: passed_first_pass,
            total_tasks: tasks.len(),
            accuracy_pct,
            telemetry,
            samples,
        });

        if idx + 1 < model_files.len() && cooldown_sec > 0 {
            wait_cooldown(cooldown_sec, cooldown_temp_c, cooldown_sensors.as_mut());
        }
    }

    let report = BenchmarkReport::new(
        server_path.to_string_lossy().to_string(),
        eval_path.to_string_lossy().to_string(),
        results,
    );
    report.write_all(out_dir)?;

    println!("\n{}", report.to_markdown_table());
    println!("Saved report to {}", out_dir.display());
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let res = match cli.command {
        Commands::Inspect { paths } => cmd_inspect(&paths),
        Commands::Sensors { telemetry_dll_dir } => cmd_sensors(&telemetry_dll_dir),
        Commands::Report { inputs, out, title } => {
            report::generate_dashboard(&inputs, &out, &title).map(|n| {
                println!("Generated {} ({n} benchmark runs)", out.display());
            })
        }
        Commands::Run {
            models,
            eval,
            server,
            device,
            ngl,
            ctx_size,
            threads,
            repeats,
            cooldown_sec,
            cooldown_temp_c,
            telemetry_dll_dir,
            port,
            out,
            limit,
        } => cmd_run(
            &models,
            &eval,
            &server,
            &device,
            ngl,
            ctx_size,
            threads,
            repeats,
            cooldown_sec,
            cooldown_temp_c,
            telemetry_dll_dir.as_deref(),
            port,
            &out,
            limit,
        ),
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
