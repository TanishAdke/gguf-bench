# gguf-bench

Lightweight Rust CLI benchmarker for local **GGUF / `llama.cpp`** models across quantizations (`Q8_0` vs `Q5_K_M` vs `Q4_K_M` vs `Q3_K_M`).

Built to answer a real hardware question on constrained laptops (tested on **AMD Ryzen 5 5600H + Radeon RX 6500M 4 GB VRAM + 8 GB RAM**): *which quantization fits without spilling VRAM or throttling, and what accuracy do you lose to get there?*

## What It Measures

- **GGUF header metadata** (pure-Rust parser, zero C++ FFI): quantization type, architecture, layer count, and estimated FP16 KV-cache footprint per 4K tokens.
- **TTFT** (client-side streaming SSE time to first token, with `cache_prompt: false` so cached prompts never skew timings).
- **Throughput**: median & p95 decode tok/s and prefill tok/s across deterministic runs (`temperature: 0`, fixed `seed`, 1 warmup excluded).
- **Memory**: baseline system RAM, peak delta, and `llama-server` process RSS sampled at 5 Hz.
- **Objective Eval Accuracy**: JSON schema/key-value extraction, reasoning, and Python coding tasks verified by isolated subprocess assertions with timeout.
- **Thermal telemetry** *(Phase 3)*: read-only integration with [`victus-thermal-rs`](https://github.com/TanishAdke/victus-thermal-rs) ADLX & RyzenAdj DLLs for GPU core/hotspot temps, CPU Tctl, and socket wattage.

## Usage

Inspect GGUF headers without loading weights:

```powershell
cargo run --release -- inspect models/
```

Benchmark all quants in `models/` on Vulkan (`RX 6500M`):

```powershell
cargo run --release -- run `
  --models models/ `
  --eval evals/starter.jsonl `
  --server tools/llama.cpp/llama-server.exe `
  --device Vulkan0 `
  --ctx-size 2048 `
  --repeats 3 `
  --out results/qwen1.5b-vulkan
```

Outputs:
- `results.json` — full per-task raw samples & metadata
- `summary.csv` — flat summary table for plotting
- `summary.md` — Markdown comparison table

## Roadmap

- [x] **Phase 1:** Pure-Rust GGUF parser, HTTP/SSE `llama-server` runner, RAM sampler, eval harness, JSON/CSV/Markdown reports
- [ ] **Phase 2:** Run & publish full `Qwen2.5-Coder-1.5B-Instruct` & `3B` (VRAM-cliff) benchmarks on RX 6500M Vulkan vs CPU
- [ ] **Phase 3:** Read-only `victus-thermal-rs` telemetry (GPU hotspot, CPU Tctl, socket wattage, thermal-throttle flags & cooldown gate)
- [ ] **Phase 4:** Context-window KV-cache sweep (`1024` / `2048` / `4096` / `8192`) & Vulkan vs CPU comparison
- [ ] **Phase 5:** Optional `egui` desktop dashboard with Pareto charts (Accuracy vs tok/s vs Peak Temp/RAM)
