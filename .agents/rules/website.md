---
trigger: glob
description: "Website and documentation films"
globs: "site/**"
paths:
  - "site/**"
---

# Website and documentation films

🎯 Check facts against the latest release, not memory. Claims link to their source, examples run and show real output  
✂ Simple, sharp pages, one concept each  
🔍 Tune title, H1, description and first paragraph to Google Trends. Never stuff keywords or mention SEO on a page  
🏷 Every page: unique title and description, canonical URL, social image  
↪ Page moved or deleted → redirect its old URL and fix links in the same commit  
📱 Works on phone and desktop, light and dark, by keyboard  
🎨 CSS: no duplicate rules, `prose` classes, ≤ 2.5k LOC across `site/src/assets/css/`  
🤖 Keep `site/src/docs/for-ai.md` current for agents using Deslop  
🔁 Run [`/website-audit`](../skills/website-audit/SKILL.md) after each batch of website work

## Films [DOC-FILMS-DELIVERY]

📦 Only finished deliveries live here: MP4, poster, captions, chapters (LFS, `site/src/assets/video/`) and the generated `site/src/_data/docFilms.json`  
🎥 Sources, tooling and reports live in the sibling [Videos](https://github.com/MelbourneDeveloper/Videos) repo, under `projects/deslop/videos/doc-series/`; its `README.md` has every step  
🔁 Never patch an MP4. Fix the source, then from Videos: `node projects/deslop/videos/doc-series/prepare-workflows.mjs <slug>` → `node projects/deslop/videos/doc-series/scripts/cut-user-workflows.mjs <slug> --install` (`DESLOP_ROOT` overrides the sibling path)
