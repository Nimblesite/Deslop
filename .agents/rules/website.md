---
trigger: glob
description: "Website and documentation films"
globs: "site/**"
paths:
  - "site/**"
---

# Website and documentation films

🎯 Facts match the latest release: check code and `deslop --help`, ❌ memory. ❌ Invented numbers or quotes; claims and comparisons link to their source  
🧪 Examples run on the released build and show the output it prints  
✂ Simple, sharp pages, one concept each. 🗑 fluff, repetition, stale pages  
🔍 Tune title, H1, description and first paragraph to Google Trends. ❌ Keyword stuffing, ❌ mention SEO or search volume on a page  
🏷 Every page: unique title and description, canonical URL, social image, current metadata  
↪ Page moved or deleted → redirect its old URL and fix links in the same commit  
📱 Works on phone and desktop, light and dark, by keyboard. ❌ Console errors, broken links  
🎨 CSS: zero duplicate rules, `prose` classes, ≤ 2.5k LOC across `site/src/assets/css/`  
🤖 Keep `site/src/docs/for-ai.md` current for agents using Deslop  
🔁 [`/website-audit`](../skills/website-audit/SKILL.md) after each batch of website work

## 🎬 Films [DOC-FILMS-DELIVERY]

📦 This repo holds only finished deliveries: MP4, poster, captions, chapters (LFS, `site/src/assets/video/`) and the installer-written `site/src/_data/docFilms.json`  
🎥 Everything else lives in [Videos](https://github.com/MelbourneDeveloper/Videos), cloned beside this repo, under `projects/deslop/videos/doc-series/` (steps: its `README.md`). ❌ Film tooling, intermediates, reports here  
🔁 ❌ Patch a delivered MP4: fix the source, re-render, install. From Videos: `node projects/deslop/videos/doc-series/prepare-workflows.mjs <slug>` → `node projects/deslop/videos/doc-series/scripts/cut-user-workflows.mjs <slug> --install` (`DESLOP_ROOT` overrides the sibling path)
