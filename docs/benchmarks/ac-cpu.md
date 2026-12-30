# gguf-bench Summary

| Model | Quant | Size (MB) | Device | Power | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |
| :--- | :--- | ---: | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-1.5b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 1065.6 | `CPU` | AC | 2048 | 3280 | 454.0 | 34.00 | 115.1 | 91.7% (11/12) | 1229.6 | - | - | - |
| `qwen2.5-coder-3b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 2007.4 | `CPU` | AC | 2048 | 2524 | 852.0 | 18.16 | 60.0 | 83.3% (10/12) | 2170.6 | - | - | - |
