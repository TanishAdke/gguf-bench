//! Self-contained, offline interactive HTML/SVG dashboard generator for `gguf-bench`.
//! Merges one or more `results.json` files into a single shareable file with zero external deps.

use crate::metrics::BenchmarkReport;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
struct DashboardEntry {
    label: String,
    model_file: String,
    quant: String,
    size_mb: f64,
    device: String,
    power_source: String,
    ctx_size: u32,
    load_ms: f64,
    median_ttft_ms: f64,
    p95_ttft_ms: f64,
    median_decode_tps: f64,
    median_prefill_tps: f64,
    accuracy_pct: f64,
    passed_tasks: usize,
    total_tasks: usize,
    peak_rss_mb: f64,
    gpu_core_c: Option<f64>,
    gpu_hotspot_c: Option<f64>,
    cpu_tctl_c: Option<f64>,
    avg_socket_w: Option<f64>,
    throttle_warn: bool,
    source_file: String,
    tasks: Vec<TaskPoint>,
}

#[derive(Debug, Clone, Serialize)]
struct TaskPoint {
    task_id: String,
    category: String,
    decode_tps: f64,
    ttft_ms: f64,
    passed: bool,
}

pub fn generate_dashboard(inputs: &[PathBuf], out_path: &Path, title: &str) -> io::Result<usize> {
    let mut entries = Vec::new();
    for path in inputs {
        let raw = fs::read_to_string(path).map_err(|e| {
            io::Error::new(e.kind(), format!("Failed to read {}: {e}", path.display()))
        })?;
        let report: BenchmarkReport = serde_json::from_str(&raw).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid BenchmarkReport JSON in {}: {e}", path.display()),
            )
        })?;
        let source_file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());

        let full_path_str = path.to_string_lossy().to_string();
        for r in report.results {
            let short_model = shorten_model_name(&r.gguf.file_name);
            let power = if r.telemetry.power_source.is_empty() {
                infer_power_from_source(&full_path_str)
            } else {
                r.telemetry.power_source.clone()
            };
            let label = format!("{short_model} · {} · {power}", r.device);

            // Average per task across repeats for compact heatmap cells.
            let mut task_order: Vec<String> = Vec::new();
            let mut task_acc: std::collections::HashMap<String, (String, f64, f64, bool, usize)> =
                std::collections::HashMap::new();
            for s in &r.samples {
                if !task_acc.contains_key(&s.task_id) {
                    task_order.push(s.task_id.clone());
                }
                let e = task_acc
                    .entry(s.task_id.clone())
                    .or_insert_with(|| (s.category.clone(), 0.0, 0.0, true, 0));
                e.1 += s.predicted_per_sec;
                e.2 += s.ttft_ms;
                if s.repeat == 1 {
                    e.3 = s.passed;
                }
                e.4 += 1;
            }
            let tasks = task_order
                .into_iter()
                .filter_map(|id| {
                    let (cat, dec_sum, ttft_sum, passed, n) = task_acc.remove(&id)?;
                    Some(TaskPoint {
                        task_id: id,
                        category: cat,
                        decode_tps: round1(dec_sum / n as f64),
                        ttft_ms: round1(ttft_sum / n as f64),
                        passed,
                    })
                })
                .collect();

            entries.push(DashboardEntry {
                label,
                model_file: r.gguf.file_name,
                quant: r.gguf.quant_label.replace("MOSTLY_", ""),
                size_mb: r.gguf.file_size_mb,
                device: r.device,
                power_source: power,
                ctx_size: r.ctx_size,
                load_ms: r.load_time_ms.round(),
                median_ttft_ms: round1(r.median_ttft_ms),
                p95_ttft_ms: round1(r.p95_ttft_ms),
                median_decode_tps: round2(r.median_decode_tps),
                median_prefill_tps: round1(r.median_prefill_tps),
                accuracy_pct: round1(r.accuracy_pct),
                passed_tasks: r.passed_tasks,
                total_tasks: r.total_tasks,
                peak_rss_mb: round1(r.telemetry.peak_process_rss_mb),
                gpu_core_c: r.telemetry.peak_gpu_core_c,
                gpu_hotspot_c: r.telemetry.peak_gpu_hotspot_c,
                cpu_tctl_c: r.telemetry.peak_cpu_tctl_c,
                avg_socket_w: r.telemetry.avg_socket_power_w,
                throttle_warn: r.telemetry.thermal_throttle_warning,
                source_file: source_file.clone(),
                tasks,
            });
        }
    }

    if entries.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "No benchmark results found in input JSON files",
        ));
    }

    let json_data = serde_json::to_string(&entries)
        .map_err(|e| io::Error::other(format!("JSON serialize failed: {e}")))?
        .replace("</", "<\\/");
    let safe_title = escape_html(title);
    let html = build_html(&safe_title, &json_data);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(out_path, html)?;
    Ok(entries.len())
}

fn shorten_model_name(file_name: &str) -> String {
    let s = file_name
        .trim_end_matches(".gguf")
        .trim_end_matches(".GGUF");
    s.replace("qwen2.5-coder-", "qwen2.5-")
        .replace("-instruct-", " ")
}

fn infer_power_from_source(source: &str) -> String {
    let lower = source.to_ascii_lowercase();
    if lower.contains("ac-") || lower.contains("\\ac") || lower.contains("/ac") {
        "AC".to_string()
    } else if lower.contains("qwen2.5-coder-1.5b")
        || lower.contains("qwen3b-q4-")
        || lower.contains("batt")
    {
        "Battery".to_string()
    } else {
        "Unknown".to_string()
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn build_html(title: &str, json_data: &str) -> String {
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <title>{title}</title>
  <style>
    :root {{
      --bg-light: #f6f8fa;
      --surface-light: #ffffff;
      --surface-2-light: #eef2f6;
      --border-light: #d0d7de;
      --text-light: #1f2328;
      --muted-light: #59636e;
      --vk-ac-light: #1a7f37;
      --vk-batt-light: #6e7781;
      --cpu-light: #9a6700;
      --warn-light: #cf222e;
      --accent-light: #0969da;

      --bg-dark: #0d1117;
      --surface-dark: #161b22;
      --surface-2-dark: #21262d;
      --border-dark: #30363d;
      --text-dark: #e6edf3;
      --muted-dark: #8b949e;
      --vk-ac-dark: #3fb950;
      --vk-batt-dark: #8b949e;
      --cpu-dark: #d29922;
      --warn-dark: #f85149;
      --accent-dark: #58a6ff;

      --bg: var(--bg-light);
      --surface: var(--surface-light);
      --surface-2: var(--surface-2-light);
      --border: var(--border-light);
      --text: var(--text-light);
      --muted: var(--muted-light);
      --vk-ac: var(--vk-ac-light);
      --vk-batt: var(--vk-batt-light);
      --cpu: var(--cpu-light);
      --warn: var(--warn-light);
      --accent: var(--accent-light);

      color-scheme: light dark;
      font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
    }}

    @media (prefers-color-scheme: dark) {{
      :root {{
        --bg: var(--bg-dark);
        --surface: var(--surface-dark);
        --surface-2: var(--surface-2-dark);
        --border: var(--border-dark);
        --text: var(--text-dark);
        --muted: var(--muted-dark);
        --vk-ac: var(--vk-ac-dark);
        --vk-batt: var(--vk-batt-dark);
        --cpu: var(--cpu-dark);
        --warn: var(--warn-dark);
        --accent: var(--accent-dark);
      }}
    }}

    @supports (color: light-dark(white, black)) {{
      :root {{
        --bg: light-dark(var(--bg-light), var(--bg-dark));
        --surface: light-dark(var(--surface-light), var(--surface-dark));
        --surface-2: light-dark(var(--surface-2-light), var(--surface-2-dark));
        --border: light-dark(var(--border-light), var(--border-dark));
        --text: light-dark(var(--text-light), var(--text-dark));
        --muted: light-dark(var(--muted-light), var(--muted-dark));
        --vk-ac: light-dark(var(--vk-ac-light), var(--vk-ac-dark));
        --vk-batt: light-dark(var(--vk-batt-light), var(--vk-batt-dark));
        --cpu: light-dark(var(--cpu-light), var(--cpu-dark));
        --warn: light-dark(var(--warn-light), var(--warn-dark));
        --accent: light-dark(var(--accent-light), var(--accent-dark));
      }}
    }}

    * {{ box-sizing: border-box; }}
    body {{
      margin: 0;
      background: var(--bg);
      color: var(--text);
      line-height: 1.45;
      accent-color: var(--accent);
      scrollbar-color: var(--muted) var(--surface);
    }}
    main {{
      max-inline-size: 1220px;
      margin: 0 auto;
      padding: 1.5rem 1.25rem 3rem;
      display: grid;
      gap: 1.25rem;
    }}
    header {{
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      align-items: flex-end;
      gap: 1rem;
      border-bottom: 1px solid var(--border);
      padding-bottom: 1rem;
    }}
    h1 {{ margin: 0; font-size: clamp(1.35rem, 2.5vw, 1.8rem); letter-spacing: -0.02em; }}
    .subtitle {{ margin: 0.25rem 0 0; color: var(--muted); font-size: 0.92rem; }}
    .controls {{
      display: flex;
      flex-wrap: wrap;
      gap: 0.6rem;
      align-items: center;
    }}
    select, input[type="search"] {{
      background: var(--surface);
      color: var(--text);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 0.42rem 0.65rem;
      font: inherit;
      font-size: 0.88rem;
    }}
    .kpis {{
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
      gap: 0.85rem;
    }}
    .card {{
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 12px;
      padding: 1rem 1.1rem;
    }}
    .kpi-label {{ color: var(--muted); font-size: 0.78rem; text-transform: uppercase; letter-spacing: 0.04em; }}
    .kpi-value {{ font-size: 1.55rem; font-weight: 700; margin-top: 0.15rem; font-variant-numeric: tabular-nums; }}
    .kpi-sub {{ color: var(--muted); font-size: 0.78rem; margin-top: 0.1rem; }}
    .grid-2 {{
      display: grid;
      grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
      gap: 1.25rem;
    }}
    @media (max-width: 900px) {{
      .grid-2 {{ grid-template-columns: 1fr; }}
    }}
    h2 {{ margin: 0 0 0.75rem; font-size: 1.05rem; font-weight: 600; }}
    .legend {{
      display: flex;
      flex-wrap: wrap;
      gap: 0.9rem;
      font-size: 0.8rem;
      color: var(--muted);
      margin-top: 0.5rem;
    }}
    .dot {{
      display: inline-block;
      inline-size: 10px;
      block-size: 10px;
      border-radius: 50%;
      margin-inline-end: 0.35rem;
      vertical-align: middle;
    }}
    #pareto-svg {{
      inline-size: 100%;
      block-size: auto;
      display: block;
    }}
    .bar-list {{ display: grid; gap: 0.65rem; }}
    .bar-row {{ display: grid; gap: 0.25rem; }}
    .bar-head {{ display: flex; justify-content: space-between; font-size: 0.82rem; gap: 0.5rem; }}
    .bar-track {{
      background: var(--surface-2);
      border-radius: 6px;
      block-size: 12px;
      overflow: hidden;
    }}
    .bar-fill {{ block-size: 100%; border-radius: 6px; transition: inline-size 220ms ease; }}

    .table-wrapper {{
      overflow: auto;
      max-inline-size: 100%;
      max-block-size: min(520px, 75vh);
      container-type: inline-size;
      border-radius: 8px;
    }}
    table {{
      inline-size: 100%;
      min-inline-size: 820px;
      border-collapse: separate;
      border-spacing: 0;
      font-size: 0.86rem;
      font-variant-numeric: tabular-nums;
    }}
    caption {{
      text-align: start;
      font-weight: 600;
      font-size: 1.05rem;
      padding: 0 0 0.7rem;
    }}
    thead {{
      position: sticky;
      inset-block-start: 0;
      z-index: 2;
      background: var(--surface-2);
    }}
    th, td {{
      padding: 0.55rem 0.65rem;
      border-bottom: 1px solid var(--border);
      text-align: end;
      white-space: nowrap;
    }}
    th:first-child, td:first-child,
    tbody th {{
      text-align: start;
    }}
    tbody th {{
      position: sticky;
      inset-inline-start: 0;
      z-index: 1;
      background: var(--surface);
      font-weight: 600;
    }}
    thead th:has(> button) {{ padding: 0; }}
    thead th > button {{
      all: unset;
      box-sizing: border-box;
      display: flex;
      align-items: center;
      justify-content: flex-end;
      gap: 0.3rem;
      inline-size: 100%;
      min-block-size: 36px;
      padding: 0.5rem 0.65rem;
      cursor: pointer;
      font-weight: 600;
      color: var(--text);
    }}
    thead th:first-child > button {{ justify-content: flex-start; }}
    thead th > button:focus-visible {{
      outline: 2px solid var(--accent);
      outline-offset: -2px;
    }}
    .sort-icon::after {{ content: "⇅"; opacity: 0.4; font-size: 0.78em; }}
    th[aria-sort="ascending"] .sort-icon::after {{ content: "↑"; opacity: 1; color: var(--accent); }}
    th[aria-sort="descending"] .sort-icon::after {{ content: "↓"; opacity: 1; color: var(--accent); }}
    .badge {{
      display: inline-block;
      padding: 0.1rem 0.45rem;
      border-radius: 999px;
      font-size: 0.74rem;
      font-weight: 600;
      border: 1px solid var(--border);
      background: var(--surface-2);
    }}
    .badge.warn {{ color: var(--warn); border-color: var(--warn); }}
    .badge.ac {{ color: var(--vk-ac); border-color: var(--vk-ac); }}
    .heat-cell {{
      text-align: center;
      border-radius: 4px;
      font-size: 0.75rem;
      font-weight: 600;
    }}
    .heat-fail {{ outline: 1.5px solid var(--warn); outline-offset: -2px; }}
    .tooltip {{
      position: fixed;
      pointer-events: none;
      background: var(--surface-2);
      color: var(--text);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 0.55rem 0.75rem;
      font-size: 0.8rem;
      box-shadow: 0 8px 24px rgba(0, 0, 0, 0.28);
      z-index: 20;
      opacity: 0;
      transition: opacity 100ms ease;
      max-inline-size: 260px;
    }}
    .sr-only {{
      position: absolute;
      inline-size: 1px;
      block-size: 1px;
      clip-path: inset(50%);
      overflow: hidden;
      white-space: nowrap;
    }}
    @container (width < 640px) {{
      table {{ min-inline-size: 0; }}
      table, thead, tbody, tr, th, td {{ display: block; }}
      thead {{ display: none; }}
      tbody tr {{
        margin-block-end: 0.9rem;
        border: 1px solid var(--border);
        border-radius: 8px;
        overflow: hidden;
      }}
      tbody th {{ position: static; background: var(--surface-2); }}
      td {{ text-align: end; display: flex; justify-content: space-between; }}
      td::before {{ content: attr(data-label); color: var(--muted); font-weight: 500; }}
    }}
    footer {{ color: var(--muted); font-size: 0.8rem; text-align: center; padding-top: 0.5rem; }}
  </style>
</head>
<body>
  <main>
    <header>
      <div>
        <h1>{title}</h1>
        <p class="subtitle">Interactive Pareto frontier, thermal-throttle heatmap &amp; quantization comparison (offline, zero external dependencies).</p>
      </div>
      <div class="controls" aria-label="Filters">
        <select id="filter-device" aria-label="Filter by device">
          <option value="ALL">Device: All</option>
          <option value="Vulkan0">Vulkan0</option>
          <option value="CPU">CPU</option>
        </select>
        <select id="filter-power" aria-label="Filter by power source">
          <option value="ALL">Power: All</option>
          <option value="AC">AC</option>
          <option value="Battery">Battery</option>
        </select>
        <input id="filter-search" type="search" placeholder="Filter model / quant..." aria-label="Filter model or quantization">
      </div>
    </header>

    <section class="kpis" id="kpi-strip" aria-label="Summary KPIs"></section>

    <section class="grid-2">
      <div class="card">
        <h2>Pareto Frontier — Accuracy vs Decode Throughput</h2>
        <svg id="pareto-svg" viewBox="0 0 640 360" role="img" aria-label="Pareto frontier scatter plot of Accuracy versus Decode tokens per second"></svg>
        <div class="legend">
          <span><span class="dot" style="background:var(--vk-ac)"></span>Vulkan0 (AC)</span>
          <span><span class="dot" style="background:var(--vk-batt)"></span>Vulkan0 (Battery)</span>
          <span><span class="dot" style="background:var(--cpu)"></span>CPU</span>
          <span><span class="dot" style="background:transparent;border:2px solid var(--warn)"></span>Hotspot &ge; 87 &deg;C (!)</span>
          <span>Bubble size = Peak RSS (MB)</span>
        </div>
      </div>
      <div class="card">
        <h2>Decode Throughput Comparison (tok/s)</h2>
        <div id="bars" class="bar-list"></div>
      </div>
    </section>

    <section class="card">
      <div tabindex="0" role="region" aria-labelledby="results-caption" class="table-wrapper">
        <table id="results-table">
          <caption id="results-caption">Quantization Benchmark Matrix</caption>
          <thead>
            <tr>
              <th scope="col" data-type="text"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Run <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="text"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Quant <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="text"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Power <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Size MB <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">TTFT ms <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Decode tok/s <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Prefill tok/s <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Acc % <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Peak RSS <span class="sort-icon" aria-hidden="true"></span></button></th>
              <th scope="col" data-type="number"><button type="button" commandfor="results-table" command="--sort" aria-description="Sortable">Hotspot °C <span class="sort-icon" aria-hidden="true"></span></button></th>
            </tr>
          </thead>
          <tbody id="results-body"></tbody>
        </table>
      </div>
      <p id="sort-status" role="status" class="sr-only"></p>
    </section>

    <section class="card">
      <div tabindex="0" role="region" aria-labelledby="heat-caption" class="table-wrapper">
        <table id="heatmap-table">
          <caption id="heat-caption">Per-Task Decode Heatmap (tok/s · red outline = eval FAIL)</caption>
          <thead id="heatmap-head"></thead>
          <tbody id="heatmap-body"></tbody>
        </table>
      </div>
    </section>

    <footer>Generated by <code>gguf-bench report</code> · Pure Rust · Offline self-contained HTML</footer>
  </main>

  <div id="tooltip" class="tooltip" role="tooltip"></div>

  <script>
    const DATA = {json_data};
    const collator = new Intl.Collator(undefined, {{ numeric: true, sensitivity: 'base' }});
    const $dev = document.getElementById('filter-device');
    const $pow = document.getElementById('filter-power');
    const $q = document.getElementById('filter-search');
    const $tip = document.getElementById('tooltip');
    const $table = document.getElementById('results-table');
    const $tbody = document.getElementById('results-body');
    const $status = document.getElementById('sort-status');

    function colorFor(d) {{
      if (d.device === 'CPU') return 'var(--cpu)';
      return d.power_source === 'AC' ? 'var(--vk-ac)' : 'var(--vk-batt)';
    }}

    function filtered() {{
      const dev = $dev.value;
      const pow = $pow.value;
      const q = $q.value.trim().toLowerCase();
      return DATA.filter(d =>
        (dev === 'ALL' || d.device === dev) &&
        (pow === 'ALL' || d.power_source === pow) &&
        (!q || d.label.toLowerCase().includes(q) || d.quant.toLowerCase().includes(q) || d.model_file.toLowerCase().includes(q))
      );
    }}

    function computePareto(rows) {{
      const sorted = [...rows].sort((a, b) => b.median_decode_tps - a.median_decode_tps || b.accuracy_pct - a.accuracy_pct);
      const front = [];
      let bestAcc = -1;
      for (const r of sorted) {{
        if (r.accuracy_pct > bestAcc) {{
          front.push(r);
          bestAcc = r.accuracy_pct;
        }}
      }}
      return front.sort((a, b) => a.median_decode_tps - b.median_decode_tps);
    }}

    function renderKPIs(rows) {{
      const strip = document.getElementById('kpi-strip');
      if (!rows.length) {{ strip.innerHTML = '<div class="card"><div class="kpi-label">No matching runs</div></div>'; return; }}
      const bestDec = rows.reduce((a, b) => b.median_decode_tps > a.median_decode_tps ? b : a);
      const bestAcc = rows.reduce((a, b) => (b.accuracy_pct > a.accuracy_pct || (b.accuracy_pct === a.accuracy_pct && b.median_decode_tps > a.median_decode_tps)) ? b : a);
      const bestTtft = rows.reduce((a, b) => b.median_ttft_ms < a.median_ttft_ms ? b : a);
      const warns = rows.filter(r => r.throttle_warn).length;
      strip.innerHTML = [
        ['Runs Shown', rows.length, `${{DATA.length}} total loaded`],
        ['Peak Decode', `${{bestDec.median_decode_tps.toFixed(2)}} tok/s`, bestDec.label],
        ['Best Accuracy', `${{bestAcc.accuracy_pct.toFixed(1)}}%`, `${{bestAcc.passed_tasks}}/${{bestAcc.total_tasks}} · ${{bestAcc.quant}}`],
        ['Lowest TTFT', `${{bestTtft.median_ttft_ms.toFixed(1)}} ms`, bestTtft.label],
        ['Throttle Alerts', `${{warns}}`, 'GPU hotspot ≥ 87 °C']
      ].map(([k, v, s]) => `<div class="card"><div class="kpi-label">${{k}}</div><div class="kpi-value">${{v}}</div><div class="kpi-sub">${{s}}</div></div>`).join('');
    }}

    function showTip(evt, html) {{
      $tip.innerHTML = html;
      $tip.style.opacity = '1';
      const x = Math.min(window.innerWidth - 275, evt.clientX + 14);
      const y = Math.min(window.innerHeight - 140, evt.clientY + 14);
      $tip.style.left = `${{Math.max(8, x)}}px`;
      $tip.style.top = `${{Math.max(8, y)}}px`;
    }}
    function hideTip() {{ $tip.style.opacity = '0'; }}

    function renderPareto(rows) {{
      const svg = document.getElementById('pareto-svg');
      const ns = 'http://www.w3.org/2000/svg';
      svg.innerHTML = '';
      if (!rows.length) return;
      const W = 640, H = 360, ml = 58, mr = 28, mt = 24, mb = 48;
      const maxX = Math.max(10, Math.ceil(Math.max(...rows.map(r => r.median_decode_tps)) * 1.12));
      const minY = Math.max(0, Math.floor((Math.min(...rows.map(r => r.accuracy_pct)) - 8) / 5) * 5);
      const maxY = 100;
      const sx = x => ml + (x / maxX) * (W - ml - mr);
      const sy = y => H - mb - ((y - minY) / Math.max(1, maxY - minY)) * (H - mt - mb);
      const maxRss = Math.max(...rows.map(r => r.peak_rss_mb), 1);

      const mk = (tag, attrs) => {{
        const el = document.createElementNS(ns, tag);
        for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
        return el;
      }};

      // Grid lines
      for (let i = 0; i <= 4; i++) {{
        const yv = minY + ((maxY - minY) * i) / 4;
        svg.appendChild(mk('line', {{ x1: ml, x2: W - mr, y1: sy(yv), y2: sy(yv), stroke: 'var(--border)', 'stroke-dasharray': i === 0 ? '' : '3 4' }}));
        const lbl = mk('text', {{ x: ml - 8, y: sy(yv) + 4, fill: 'var(--muted)', 'font-size': '11', 'text-anchor': 'end' }});
        lbl.textContent = `${{yv.toFixed(0)}}%`;
        svg.appendChild(lbl);
      }}
      for (let i = 0; i <= 4; i++) {{
        const xv = (maxX * i) / 4;
        svg.appendChild(mk('line', {{ x1: sx(xv), x2: sx(xv), y1: mt, y2: H - mb, stroke: 'var(--border)', 'stroke-dasharray': i === 0 ? '' : '3 4' }}));
        const lbl = mk('text', {{ x: sx(xv), y: H - mb + 18, fill: 'var(--muted)', 'font-size': '11', 'text-anchor': 'middle' }});
        lbl.textContent = `${{xv.toFixed(0)}}`;
        svg.appendChild(lbl);
      }}
      const xTitle = mk('text', {{ x: (ml + W - mr) / 2, y: H - 10, fill: 'var(--muted)', 'font-size': '12', 'text-anchor': 'middle' }});
      xTitle.textContent = 'Median Decode Throughput (tok/s) →';
      svg.appendChild(xTitle);
      const yTitle = mk('text', {{ x: 16, y: (mt + H - mb) / 2, fill: 'var(--muted)', 'font-size': '12', 'text-anchor': 'middle', transform: `rotate(-90 16 ${{(mt + H - mb) / 2}})` }});
      yTitle.textContent = 'Accuracy (%) →';
      svg.appendChild(yTitle);

      // Pareto frontier dashed line
      const front = computePareto(rows);
      if (front.length > 1) {{
        const pts = front.map(r => `${{sx(r.median_decode_tps).toFixed(1)}},${{sy(r.accuracy_pct).toFixed(1)}}`).join(' ');
        svg.appendChild(mk('polyline', {{ points: pts, fill: 'none', stroke: 'var(--accent)', 'stroke-width': '1.8', 'stroke-dasharray': '5 4', opacity: '0.85' }}));
      }}

      // Points
      for (const r of rows) {{
        const cx = sx(r.median_decode_tps), cy = sy(r.accuracy_pct);
        const rad = 6 + (r.peak_rss_mb / maxRss) * 11;
        const c = colorFor(r);
        if (r.throttle_warn) {{
          svg.appendChild(mk('circle', {{ cx, cy, r: rad + 3.5, fill: 'none', stroke: 'var(--warn)', 'stroke-width': '1.8', opacity: '0.9' }}));
        }}
        const dot = mk('circle', {{ cx, cy, r: rad, fill: c, 'fill-opacity': '0.78', stroke: 'var(--surface)', 'stroke-width': '1.5', style: 'cursor:pointer' }});
        dot.addEventListener('pointermove', e => showTip(e,
          `<strong>${{r.label}}</strong><br>Decode: <b>${{r.median_decode_tps.toFixed(2)}} tok/s</b> · Prefill: ${{r.median_prefill_tps.toFixed(1)}}<br>TTFT: ${{r.median_ttft_ms.toFixed(1)}} ms · Acc: ${{r.accuracy_pct.toFixed(1)}}% (${{r.passed_tasks}}/${{r.total_tasks}})<br>RSS: ${{r.peak_rss_mb.toFixed(0)}} MB · GPU Hot: ${{r.gpu_hotspot_c ?? '-'}} °C${{r.throttle_warn ? ' <b>[!]</b>' : ''}}`
        ));
        dot.addEventListener('pointerleave', hideTip);
        svg.appendChild(dot);

        const tag = mk('text', {{ x: cx, y: cy - rad - 5, fill: 'var(--text)', 'font-size': '9.5', 'text-anchor': 'middle', opacity: '0.82' }});
        tag.textContent = r.quant + (r.device === 'CPU' ? ' (CPU)' : r.power_source === 'Battery' ? ' (B)' : '');
        svg.appendChild(tag);
      }}
    }}

    function renderBars(rows) {{
      const el = document.getElementById('bars');
      const sorted = [...rows].sort((a, b) => b.median_decode_tps - a.median_decode_tps);
      const maxV = Math.max(1, ...sorted.map(r => r.median_decode_tps));
      el.innerHTML = sorted.map(r => `
        <div class="bar-row">
          <div class="bar-head"><span>${{r.label}}</span><strong>${{r.median_decode_tps.toFixed(2)}} tok/s${{r.throttle_warn ? ' !' : ''}}</strong></div>
          <div class="bar-track"><div class="bar-fill" style="inline-size:${{(r.median_decode_tps / maxV * 100).toFixed(1)}}%;background:${{colorFor(r)}}"></div></div>
        </div>
      `).join('');
    }}

    function renderTable(rows) {{
      $tbody.innerHTML = rows.map(r => `
        <tr>
          <th scope="row">${{r.label}}</th>
          <td data-label="Quant" data-value="${{r.quant}}"><span class="badge">${{r.quant}}</span></td>
          <td data-label="Power" data-value="${{r.power_source}}"><span class="badge ${{r.power_source === 'AC' ? 'ac' : ''}}">${{r.power_source}}</span></td>
          <td data-label="Size MB" data-value="${{r.size_mb}}">${{r.size_mb.toFixed(1)}}</td>
          <td data-label="TTFT ms" data-value="${{r.median_ttft_ms}}">${{r.median_ttft_ms.toFixed(1)}}</td>
          <td data-label="Decode tok/s" data-value="${{r.median_decode_tps}}"><b>${{r.median_decode_tps.toFixed(2)}}</b></td>
          <td data-label="Prefill tok/s" data-value="${{r.median_prefill_tps}}">${{r.median_prefill_tps.toFixed(1)}}</td>
          <td data-label="Acc %" data-value="${{r.accuracy_pct}}">${{r.accuracy_pct.toFixed(1)}}% (${{r.passed_tasks}}/${{r.total_tasks}})</td>
          <td data-label="Peak RSS" data-value="${{r.peak_rss_mb}}">${{r.peak_rss_mb.toFixed(1)}}</td>
          <td data-label="Hotspot °C" data-value="${{r.gpu_hotspot_c ?? -1}}">${{r.gpu_hotspot_c !== null ? `${{r.gpu_hotspot_c.toFixed(0)}} °C${{r.throttle_warn ? ' <span class="badge warn">!</span>' : ''}}` : '-'}}</td>
        </tr>
      `).join('');
    }}

    function renderHeatmap(rows) {{
      const head = document.getElementById('heatmap-head');
      const body = document.getElementById('heatmap-body');
      const taskIds = [];
      for (const r of rows) for (const t of r.tasks) if (!taskIds.includes(t.task_id)) taskIds.push(t.task_id);
      if (!taskIds.length) {{ head.innerHTML = ''; body.innerHTML = ''; return; }}
      const allTps = rows.flatMap(r => r.tasks.map(t => t.decode_tps));
      const maxTps = Math.max(1, ...allTps);
      head.innerHTML = `<tr><th scope="col">Run</th>${{taskIds.map(id => `<th scope="col">${{id.replace('code_', '').replace('json_', '').replace('qa_', '')}}</th>`).join('')}}</tr>`;
      body.innerHTML = rows.map(r => {{
        const map = new Map(r.tasks.map(t => [t.task_id, t]));
        return `<tr><th scope="row">${{r.label}}</th>${{taskIds.map(id => {{
          const t = map.get(id);
          if (!t) return '<td>-</td>';
          const alpha = (0.14 + 0.62 * Math.min(1, t.decode_tps / maxTps)).toFixed(2);
          const bg = t.decode_tps < 10 ? `rgba(248, 81, 73, ${{Math.max(0.28, alpha)}})` : `rgba(63, 185, 80, ${{alpha}})`;
          return `<td class="heat-cell ${{t.passed ? '' : 'heat-fail'}}" style="background:${{bg}}" title="${{id}}: ${{t.decode_tps}} tok/s · TTFT ${{t.ttft_ms}} ms · ${{t.passed ? 'PASS' : 'FAIL'}}">${{t.decode_tps.toFixed(0)}}</td>`;
        }}).join('')}}</tr>`;
      }}).join('');
    }}

    function sortBy(button) {{
      const th = button.closest('th');
      const direction = th.getAttribute('aria-sort') === 'ascending' ? 'descending' : 'ascending';
      for (const h of $table.tHead.rows[0].cells) h.removeAttribute('aria-sort');
      th.setAttribute('aria-sort', direction);
      const factor = direction === 'ascending' ? 1 : -1;
      const idx = th.cellIndex;
      const type = th.dataset.type;
      const val = row => row.cells[idx].dataset.value ?? row.cells[idx].textContent.trim();
      const sorted = [...$tbody.rows].sort((a, b) =>
        factor * (type === 'number' ? Number(val(a)) - Number(val(b)) : collator.compare(val(a), val(b)))
      );
      if ('moveBefore' in $tbody) {{
        for (const r of sorted) $tbody.moveBefore(r, null);
      }} else {{
        for (const r of sorted) $tbody.appendChild(r);
      }}
      $status.textContent = `Sorted by ${{button.textContent.trim()}}, ${{direction}}, ${{sorted.length}} rows`;
    }}

    $table.addEventListener('command', e => {{ if (e.command === '--sort') sortBy(e.source); }});
    if (!('commandForElement' in HTMLButtonElement.prototype)) {{
      for (const btn of $table.tHead.querySelectorAll('button[command="--sort"]')) {{
        btn.addEventListener('click', () => sortBy(btn));
      }}
    }}

    function renderAll() {{
      const rows = filtered();
      renderKPIs(rows);
      renderPareto(rows);
      renderBars(rows);
      renderTable(rows);
      renderHeatmap(rows);
    }}

    $dev.addEventListener('change', renderAll);
    $pow.addEventListener('change', renderAll);
    $q.addEventListener('input', renderAll);
    renderAll();
  </script>
</body>
</html>
"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_model_name_cleanly() {
        assert_eq!(
            shorten_model_name("qwen2.5-coder-1.5b-instruct-q4_k_m.gguf"),
            "qwen2.5-1.5b q4_k_m"
        );
    }

    #[test]
    fn escapes_html_title() {
        assert_eq!(escape_html("A <B> & \"C\""), "A &lt;B&gt; &amp; &quot;C&quot;");
    }
}
