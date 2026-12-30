# gguf-bench

[![Live Dashboard](https://img.shields.io/badge/Live_Dashboard-GitHub_Pages-3fb950?logo=githubpages&logoColor=white)](https://tanishadke.github.io/gguf-bench/)
[![CI](https://github.com/TanishAdke/gguf-bench/actions/workflows/ci.yml/badge.svg)](https://github.com/TanishAdke/gguf-bench/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Lightweight Rust CLI benchmarker for local **GGUF / `llama.cpp`** models across quantizations (`Q3_K_M` vs `Q4_K_M` vs `Q5_K_M` vs `Q8_0`) with **automatic AC/Battery power tracking** and read-only **HP Victus thermal telemetry**.

**Interactive Pareto dashboard:** [https://tanishadke.github.io/gguf-bench/](https://tanishadke.github.io/gguf-bench/) *(self-contained offline HTML/SVG — frontier scatter plot, filterable matrix & thermal-throttle heatmap)*

Built to answer a real hardware question on constrained laptops (**AMD Ryzen 5 5600H + Radeon RX 6500M 4 GB VRAM + 8 GB RAM**): *which quantization fits without spilling VRAM or throttling, and what accuracy/latency do you trade to get there?*

![AC full-matrix & power-state comparison](docs/benchmarks/ac-vs-battery-and-3b.svg)

## Real Hardware Benchmarks

**Machine:** HP Victus — AMD Ryzen 5 5600H, AMD Radeon RX 6500M (`4080 MiB` total / `3443 MiB` free), 8 GB RAM (`7.3 GB` usable), Windows  
**Engine:** `llama.cpp` `b13810` (`llama-server.exe` Vulkan x64)  
**Methodology:** `temperature: 0`, `seed: 42`, `cache_prompt: false`, `ctx_size: 2048`, 1 warmup excluded, deterministic 12-task eval (`evals/starter.jsonl`: 3 JSON extraction, 3 reasoning, 6 Python coding assertions run via isolated `python -I` with 3s timeout). `!` flags GPU hotspot ≥ 87 °C (`thermal_throttle_warning`).

### 1. AC Power — Full Apples-to-Apples Matrix (`1.5B` & `3B`, `Vulkan0` vs `CPU`)

| Model | Quant | Size (MB) | Backend | Power | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) |
| :--- | :--- | ---: | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `1.5B` | `MOSTLY_Q3_K_M` | 881.6 | `Vulkan0` | AC | 5860 | 128.7 | 57.77 | 421.7 | 83.3% (10/12) | 661.5\* | 58/102 ! |
| `1.5B` | **`MOSTLY_Q4_K_M`** | 1065.6 | `Vulkan0` | AC | 5040 | 131.7 | **75.78** | 459.6 | **91.7% (11/12)** | 1383.0 | 59/101 ! |
| `1.5B` | `MOSTLY_Q5_K_M` | 1225.9 | `Vulkan0` | AC | 4536 | 125.0 | 65.31 | 437.4 | 83.3% (10/12) | 1510.1 | 58/103 ! |
| `1.5B` | `MOSTLY_Q8_0` | 1806.8 | `Vulkan0` | AC | 4283 | **112.4** | 51.43 | **493.2** | 83.3% (10/12) | 2059.3 | 59/104 ! |
| `3B` | `MOSTLY_Q4_K_M` | 2007.4 | `Vulkan0` | AC | 5278 | 213.2 | **39.46** | 257.4 | **83.3% (10/12)** | 2366.6 | 59/104 ! |
| `3B` | `MOSTLY_Q8_0` | 3448.6 | `Vulkan0` | AC | 6892 | 230.2 | 24.27 | 262.8 | 83.3% (10/12) | 2835.2 | 59/103 ! |
| `1.5B` | `MOSTLY_Q4_K_M` | 1065.6 | `CPU` | AC | 3280 | 454.0 | 34.00 | 115.1 | 91.7% (11/12) | 1229.6 | - |
| `3B` | `MOSTLY_Q4_K_M` | 2007.4 | `CPU` | AC | **2524** | 852.0 | 18.16 | 60.0 | 83.3% (10/12) | 2170.6 | - |
| `3B` | `MOSTLY_Q8_0` | 3448.6 | `CPU` | AC | 3282 | 1313.0 | 10.87 | 39.8 | 75.0% (9/12) | 3386.5 | - |

*\*Windows mapped part of the small `Q3_K_M` buffers in GPU/shared memory, lowering process working-set RSS below file size.*

### 2. Why Power-State & Thermal Tracking Matters (AC vs Battery)

Live ADLX telemetry caught a **2.6×–3.4× performance swing** between Battery and AC power — prompting automatic Win32 `GetSystemPowerStatus` logging on every run:

| Model (`Vulkan0`) | Battery Decode (tok/s) | Battery Hotspot (°C) | AC Decode (tok/s) | AC Hotspot (°C) | AC Speedup |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `1.5B Q3_K_M` | 17.71 | 52 | 57.77 | 102 ! | **3.26×** |
| `1.5B Q4_K_M` | 22.46 | 50 | 75.78 | 101 ! | **3.37×** |
| `1.5B Q5_K_M` | 20.78 | 50 | 65.31 | 103 ! | **3.14×** |
| `1.5B Q8_0` | 19.71 | 50 | 51.43 | 104 ! | **2.61×** |
| `3B Q4_K_M` | 12.80 | 50 | 39.46 | 104 ! | **3.08×** |

- On **Battery**, `Vulkan0` (`22.46 tok/s`) actually lost to `CPU` (`26.91 tok/s`) on 1.5B decode while staying at `50 °C`!
- On **AC**, `Vulkan0` jumped to **`75.78 tok/s`** (**2.23× faster than AC CPU `34.00 tok/s`**), **but** RX 6500M hotspot hit **`101–104 °C`** — triggering real mid-run thermal-throttle dips down to **`7.8 tok/s`** (`1.5B Q4_K_M`) and **`2.4–6.9 tok/s`** (`3B Q8_0`).

### 3. Key Findings

1. **`Q4_K_M` is the clear Pareto winner at both 1.5B and 3B:** fastest decode (`75.78` / `39.46 tok/s`), best accuracy (`91.7%` / `83.3%`), and far smaller footprint than `Q8_0`.
2. **Smaller ≠ faster (`Q3_K_M` < `Q4_K_M`):** on both Battery (`17.71` vs `22.46`) and AC (`57.77` vs `75.78`), 3-bit K-quant unpacking ran **~21–24% slower** on RX 6500M Vulkan than 4-bit-aligned `Q4_K_M`.
3. **`3B Q8_0` VRAM-edge penalty:** at **`3,448.6 MB`** vs **`3,443 MiB` free VRAM**, decode fell **38.5%** (`39.46 → 24.27 tok/s`), process RSS climbed to `2,835 MB`, and accuracy showed **no gain** over `Q4_K_M` (`83.3%`).
4. **KV-cache math matches reality within 0.9%:** on `1.5B Q4_K_M`, our pure-Rust GGUF parser predicted **`112.0 MB` FP16 KV cache per 4K context**; measured RSS from `ctx=4096 → 8192` grew **`+113.0 MB`** ([details & chart](docs/benchmarks/qwen1.5b-ctx-sweep.md)).

![KV-cache memory scaling](docs/benchmarks/qwen1.5b-kv-cache.svg)

Raw reports & CSVs: [`docs/benchmarks/`](docs/benchmarks/).

## Architecture & Project Layout

```text
gguf-bench/
├── src/
│   ├── main.rs        # CLI subcommands: inspect, sensors, run, report
│   ├── gguf.rs        # Pure-Rust GGUF v2/v3 header parser & FP16 KV-cache estimator
│   ├── client.rs      # Zero-TLS HTTP/1.1 + SSE client over TcpStream (exact TTFT)
│   ├── runner.rs      # Isolated llama-server lifecycle manager (Drop cleanup)
│   ├── eval.rs        # Deterministic JSON/reasoning/python -I assertion grader
│   ├── telemetry.rs   # 5 Hz RAM/RSS sampler + Win32 GetSystemPowerStatus (AC/Battery)
│   ├── victus.rs      # Read-only LoadLibraryExW adapter for ADLX / RyzenAdj DLLs
│   ├── metrics.rs     # Median/p95 aggregation + JSON/CSV/Markdown report writer
│   └── report.rs      # Offline interactive HTML/SVG Pareto dashboard generator
├── evals/
│   └── starter.jsonl  # 12 deterministic eval tasks (JSON, reasoning, Python coding)
├── docs/
│   ├── dashboard.html # Live GitHub Pages dashboard (16 real benchmark runs)
│   ├── index.html     # Redirect to dashboard.html
│   └── benchmarks/    # Curated CSV/JSON/Markdown reports & SVG charts
└── .github/workflows/ # Cross-platform CI (cargo test & release build)
```

- **Zero C++ FFI / zero `dlltool`:** compiles cleanly on `x86_64-pc-windows-gnu` with no MSVC or MinGW-w64 installer required.
- **Strictly read-only hardware telemetry:** reuses [`victus-thermal-rs`](https://github.com/TanishAdke/victus-thermal-rs) vendor DLLs (`ThermalInterop.dll` ADLX without Admin; `libryzenadj.dll` SMU when elevated) without loading any power-limit or clock write symbols.

## Usage

> **Note:** On **AMD/Intel** GPUs (Windows), use the prebuilt `llama.cpp` **Vulkan** release (`--device Vulkan0`). On **NVIDIA** GPUs, use the **CUDA** release; on **Apple Silicon**, use **Metal**.

```powershell
# Inspect GGUF headers without loading weights
cargo run --release -- inspect models/

# Probe power state & read-only Victus ADLX / RyzenAdj sensors
cargo run --release -- sensors `
  --telemetry-dll-dir "<path-to-victus-thermal-rs>\vendor"

# Benchmark with live telemetry and cooldown gate
cargo run --release -- run `
  --models models/qwen2.5-coder-1.5b-instruct-q4_k_m.gguf `
  --models models/qwen2.5-coder-3b-instruct-q4_k_m.gguf `
  --eval evals/starter.jsonl `
  --server tools/llama.cpp/llama-server.exe `
  --device Vulkan0 `
  --ctx-size 2048 `
  --repeats 2 `
  --cooldown-sec 15 `
  --cooldown-temp-c 60 `
  --telemetry-dll-dir "<path-to-victus-thermal-rs>\vendor" `
  --out results/ac-vulkan

# Generate the interactive offline Pareto dashboard
cargo run --release -- report `
  --input results/ac-vulkan/results.json `
  --input results/ac-cpu/results.json `
  --out docs/dashboard.html
```

Outputs: `results.json`, `summary.csv`, `summary.md`, and self-contained `dashboard.html`.

### Running the Winning `Q4_K_M` Model Offline (Free OpenAI-Compatible API)

Once you pick your winning model, serve it locally for chat, VS Code coding assistants, or a zero-cost local RAG backend:

```powershell
.\tools\llama.cpp\llama-server.exe `
  -m .\models\qwen2.5-coder-3b-instruct-q4_k_m.gguf `
  --device Vulkan0 -ngl 99 -c 4096 --port 8080
```

- Chat UI: `http://127.0.0.1:8080`
- OpenAI-compatible endpoint: `http://127.0.0.1:8080/v1` (any dummy API key)

## Roadmap

- [x] **Phase 1:** Pure-Rust GGUF parser, HTTP/SSE runner, RAM sampler, eval harness, JSON/CSV/Markdown reports
- [x] **Phase 2:** `Qwen2.5-Coder-1.5B-Instruct` 4-quant Vulkan vs CPU sweep + SVG charts
- [x] **Phase 3:** Read-only `victus-thermal-rs` ADLX/RyzenAdj telemetry, `sensors` CLI, throttle warnings, cooldown gate, Win32 AC/Battery tracking
- [x] **Phase 4:** `Qwen2.5-Coder-3B-Instruct` (`Q4_K_M` vs `Q8_0` VRAM-edge cliff), AC vs Battery comparison, and `1024–8192` KV-cache sweep
- [x] **Phase 5:** Self-contained interactive HTML/SVG Pareto dashboard (`gguf-bench report` → [`docs/dashboard.html`](docs/dashboard.html)) deployed via GitHub Pages

## License

MIT — see [LICENSE](LICENSE).
