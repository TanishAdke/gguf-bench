# gguf-bench Summary

| Model | Quant | Size (MB) | Device | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |
| :--- | :--- | ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-3b-instruct-q4_k_m.gguf` | `MOSTLY_Q4_K_M` | 2007.4 | `Vulkan0` | 2048 | 10106 | 718.2 | 12.80 | 73.1 | 83.3% (10/12) | 2297.4 | 48/50 | - | - |
