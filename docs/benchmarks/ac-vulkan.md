# gguf-bench Summary

| Model | Quant | Size (MB) | Device | Power | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |
| :--- | :--- | ---: | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-1.5b-instruct-q3_k_m.gguf` | `MOSTLY_Q3_K_M` | 881.6 | `Vulkan0` | AC | 2048 | 5860 | 128.7 | 57.77 | 421.7 | 83.3% (10/12) | 661.5 | 58/102 ! | - | - |
| `qwen2.5-coder-1.5b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 1065.6 | `Vulkan0` | AC | 2048 | 5040 | 131.7 | 75.78 | 459.6 | 91.7% (11/12) | 1383.0 | 59/101 ! | - | - |
| `qwen2.5-coder-1.5b-instruct-q5_k_m.gguf` | `MOSTLY_Q5_K_M` | 1225.9 | `Vulkan0` | AC | 2048 | 4536 | 125.0 | 65.31 | 437.4 | 83.3% (10/12) | 1510.1 | 58/103 ! | - | - |
| `qwen2.5-coder-1.5b-instruct-q8_0.gguf` | `MOSTLY_Q8_0` | 1806.8 | `Vulkan0` | AC | 2048 | 4283 | 112.4 | 51.43 | 493.2 | 83.3% (10/12) | 2059.3 | 59/104 ! | - | - |
| `qwen2.5-coder-3b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 2007.4 | `Vulkan0` | AC | 2048 | 5278 | 213.2 | 39.46 | 257.4 | 83.3% (10/12) | 2366.6 | 59/104 ! | - | - |
