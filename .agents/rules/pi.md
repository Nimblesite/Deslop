---
trigger: glob
description: "Offloading to pi"
globs: ".agents/**"
paths:
  - ".agents/**"
---

# Offloading to pi

🥧 Bounded legwork → pi, first available: `kimi-coding/k3.1-pro-highspeed` (UI), `zai/glm-5.3` (implementation, reviews), `zai/glm-5.3-flash` (fixtures, tests), `deepseek/deepseek-flash` (oracles, tests). `deepseek/deepseek-v4-pro` only for narrow audits  
🔬 Run `pi auth check --model <id>` first. Register each pi, set a timeout, watch its log, remove it after. You own its output: verify it, record model/date/result in `~/Documents/Code/PiNotes`
