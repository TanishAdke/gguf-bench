# gguf-bench

Lightweight Rust CLI benchmarker for local **GGUF / `llama.cpp`** models across quantizations (`Q3_K_M` vs `Q4_K_M` vs `Q5_K_M` vs `Q8_0`) with read-only **HP Victus thermal telemetry**.

Built to answer a real hardware question on constrained laptops (**AMD Ryzen 5 5600H + Radeon RX 6500M 4 GB VRAM + 8 GB RAM**): *which quantization actually fits without spilling VRAM or throttling, and what accuracy/latency do you trade to get there?*

![Qwen2.5-Coder-1.5B benchmark comparison](docs/benchmarks/qwen1.5b-comparison.svg)

## Real Hardware Benchmarks

**Machine:** HP Victus — AMD Ryzen 5 5600H, AMD Radeon RX 6500M (4080 MiB total / 3443 MiB free), 8 GB RAM (7.3 GB usable), Windows  
**Engine:** `llama.cpp` `b13810` (`llama-server.exe` Vulkan x64)  
**Methodology:** `temperature: 0`, `seed: 42`, `cache_prompt: false`, `ctx_size: 2048`, 1 warmup excluded, deterministic 12-task eval (`evals/starter.jsonl`: 3 JSON extraction, 3 reasoning, 6 Python coding tasks verified via isolated `python -I` assertions with 3s timeout). Vulkan runs use 2 timed repeats; CPU baseline uses 1 timed pass.

### `Qwen2.5-Coder-1.5B-Instruct` — RX 6500M (`Vulkan0`, 2 repeats) vs Ryzen 5 5600H (`CPU`)

| Model | Quant | Size (MB) | Backend | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) |
| :--- | :--- | ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-1.5b-instruct-q3_k_m.gguf` | `MOSTLY_Q3_K_M` | 881.6 | `Vulkan0` | 10839 | 365.8 | 17.71 | 141.6 | 83.3% (10/12) | 1156.8 | 51/52 |
| `qwen2.5-coder-1.5b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 1065.6 | `Vulkan0` | 6823 | **359.7** | 22.46 | **145.0** | **91.7% (11/12)** | 1324.9 | 49/50 |
| `qwen2.5-coder-1.5b-instruct-q5_k_m.gguf` | `MOSTLY_Q5_K_M` | 1225.9 | `Vulkan0` | 8065 | 362.1 | 20.78 | 143.7 | 83.3% (10/12) | 1446.0 | 48/50 |
| `qwen2.5-coder-1.5b-instruct-q8_0.gguf` | `MOSTLY_Q8_0` | 1806.8 | `Vulkan0` | 8584 | 364.2 | 19.71 | 142.8 | 83.3% (10/12) | 2075.9 | 48/50 |
| `qwen2.5-coder-1.5b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 1065.6 | `CPU` | **4557** | 944.8 | **26.91** | 54.5 | **91.7% (11/12)** | 1339.4 | - |

Raw reports: [`docs/benchmarks/`](docs/benchmarks/) (`*.md`, `*.csv`, `*.json`).

### Key Findings

1. **`Q4_K_M` dominates the Vulkan Pareto frontier:** fastest decode (`22.46 tok/s`), fastest prefill (`145.0 tok/s`), lowest TTFT (`359.7 ms`), and highest accuracy (`91.7%`, 11/12) at only `1324.9 MB` peak RSS.
2. **Smaller ≠ faster (`Q3_K_M` < `Q4_K_M` on Vulkan):** `Q3_K_M` is 17% smaller than `Q4_K_M` yet **21% slower** (`17.71` vs `22.46 tok/s`) on RX 6500M — consistent with extra bit-unpacking/dequant overhead for 3-bit K-quants versus 4-bit-aligned `Q4_K_M`.
3. **Decode scales with bytes moved (`Q8_0` < `Q4_K_M`):** `Q8_0` nearly doubles RSS (`2075.9 MB` vs `1324.9 MB`) and drops Vulkan decode from `22.46` → `19.71 tok/s`.
4. **Unexpected split — GPU wins prefill, CPU wins 1.5B decode:** `Vulkan0` is **2.66× faster at prompt prefill** (`145.0` vs `54.5 tok/s`, cutting median TTFT from `944.8 ms` to `359.7 ms`), while Ryzen 5 5600H CPU is **1.20× faster at token decode** (`26.91` vs `22.46 tok/s`) at 1.5B scale (likely reflecting per-token Vulkan dispatch/PCIe overhead versus small-model CPU cache/memory latency).
5. **Cool headroom at 1.5B:** RX 6500M stayed at `48–52 °C` hotspot with zero thermal throttling across all 4 quants; all 4 quants passed **6/6 (100%)** Python coding assertions (every quant missed `qa_bits_3`, "4096 bits to bytes" → `64`, a known 1.5B arithmetic slip).

## Architecture

- **Pure-Rust GGUF v2/v3 header parser** ([`src/gguf.rs`](src/gguf.rs)) — extracts quantization type, architecture, layers, and estimated FP16 KV-cache footprint per 4K context without loading weights or linking C++.
- **Zero-TLS HTTP/1.1 + SSE client** ([`src/client.rs`](src/client.rs)) — streams `/completion` directly over `std::net::TcpStream` for exact client-side TTFT plus server-side `timings`.
- **Isolated child-process runner** ([`src/runner.rs`](src/runner.rs)) — spawns, health-checks, and terminates `llama-server` cleanly via `Drop` so OS memory returns to baseline between quants.
- **Read-only HP Victus thermal telemetry** ([`src/victus.rs`](src/victus.rs)) — direct Win32 `LoadLibraryExW` adapter compatible with [`victus-thermal-rs`](https://github.com/TanishAdke/victus-thermal-rs) vendor DLLs (`ThermalInterop.dll` for ADLX GPU core/hotspot °C without Admin; `libryzenadj.dll` for Ryzen CPU Tctl °C / socket W / STAPM when run elevated). Strictly read-only — no write/limit symbols are loaded.
- **Builds cleanly on `x86_64-pc-windows-gnu`** with zero MSVC / `dlltool` dependencies.

## Usage

Inspect GGUF metadata:

```powershell
.\target\release\gguf-bench.exe inspect models/
```

Probe read-only HP Victus ADLX / RyzenAdj sensors:

```powershell
.\target\release\gguf-bench.exe sensors `
  --telemetry-dll-dir "D:\programming\Temperature control\thermal-controller-rs\vendor"
```

Run a full quantization sweep with live thermal telemetry and a cooldown gate:

```powershell
.\target\release\gguf-bench.exe run `
  --models models/ `
  --eval evals/starter.jsonl `
  --server tools/llama.cpp/llama-server.exe `
  --device Vulkan0 `
  --ctx-size 2048 `
  --repeats 2 `
  --cooldown-sec 20 `
  --cooldown-temp-c 55 `
  --telemetry-dll-dir "D:\programming\Temperature control\thermal-controller-rs\vendor" `
  --out results/qwen1.5b-vulkan
```

CPU-only baseline:

```powershell
.\target\release\gguf-bench.exe run `
  --models models/qwen2.5-coder-1.5b-instruct-q4_k_m.gguf `
  --device cpu --ngl 0 --ctx-size 2048 --out results/qwen1.5b-cpu
```

Outputs: `results.json` (full raw samples & server timings), `summary.csv`, `summary.md`.

## Roadmap

- [x] **Phase 1:** Pure-Rust GGUF parser, HTTP/SSE `llama-server` runner, RAM sampler, eval harness, JSON/CSV/Markdown reports
- [x] **Phase 2:** Full `Qwen2.5-Coder-1.5B-Instruct` 4-quant Vulkan sweep + CPU baseline + published results & SVG chart
- [x] **Phase 3:** Read-only `victus-thermal-rs` telemetry (`sensors` CLI, ADLX GPU core/hotspot °C, RyzenAdj CPU Tctl °C / W, throttle flag, cooldown gate)
- [ ] **Phase 4:** `Qwen2.5-Coder-3B-Instruct` VRAM-cliff sweep (`Q4_K_M` vs `Q8_0` at 3,449 MB vs 3,443 MiB free VRAM) + context-length KV-cache sweep (`1024`–`8192`)
- [ ] **Phase 5:** Optional `egui` desktop dashboard with Pareto plots (Accuracy vs tok/s vs Peak Temp / RAM)
