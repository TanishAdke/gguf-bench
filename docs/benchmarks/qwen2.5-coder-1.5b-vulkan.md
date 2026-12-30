# gguf-bench Summary

| Model | Quant | Size (MB) | Device | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |
| :--- | :--- | ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-1.5b-instruct-q3_k_m.gguf` | `MOSTLY_Q3_K_M` | 881.6 | `Vulkan0` | 2048 | 10839 | 365.8 | 17.71 | 141.6 | 83.3% (10/12) | 1156.8 | 51/52 | - | - |
| `qwen2.5-coder-1.5b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 1065.6 | `Vulkan0` | 2048 | 6823 | 359.7 | 22.46 | 145.0 | 91.7% (11/12) | 1324.9 | 49/50 | - | - |
| `qwen2.5-coder-1.5b-instruct-q5_k_m.gguf` | `MOSTLY_Q5_K_M` | 1225.9 | `Vulkan0` | 2048 | 8065 | 362.1 | 20.78 | 143.7 | 83.3% (10/12) | 1446.0 | 48/50 | - | - |
| `qwen2.5-coder-1.5b-instruct-q8_0.gguf` | `MOSTLY_Q8_0` | 1806.8 | `Vulkan0` | 2048 | 8584 | 364.2 | 19.71 | 142.8 | 83.3% (10/12) | 2075.9 | 48/50 | - | - |
