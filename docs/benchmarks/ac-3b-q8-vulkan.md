# gguf-bench Summary

| Model | Quant | Size (MB) | Device | Power | Ctx | Load (ms) | Median TTFT (ms) | Decode (tok/s) | Prefill (tok/s) | Accuracy | Peak RSS (MB) | GPU Core/Hot (°C) | CPU Tctl (°C) | Avg W |
| :--- | :--- | ---: | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5-coder-3b-instruct-q8_0.gguf` | `MOSTLY_Q8_0` | 3448.6 | `Vulkan0` | AC | 2048 | 6892 | 230.2 | 24.27 | 262.8 | 83.3% (10/12) | 2835.2 | 59/103 ! | - | - |
