# Set up this repo in the cloud

All three cloud coding surfaces share one install script: [`.devcontainer/setup.sh`](.devcontainer/setup.sh).

## Claude Code (web, mobile, desktop)

Do this once. Afterwards `Deslop` is in the environment list on your phone, the web and the desktop app.

1. Open https://claude.ai/settings/claude-code in a browser and find **Cloud environments**.
2. Click **Add**. **Name:** `Deslop`. **Repositories:** `Nimblesite/Deslop`.
3. **Network access:** choose **Full**.
4. **Setup script:** paste this:

```bash
#!/bin/bash
# Runs .devcontainer/setup.sh from the cloned repo.
{ find / -maxdepth 6 \( -path /proc -o -path /sys \) -prune -o -path '*/.devcontainer/setup.sh' -print0 2>/dev/null || true; } | xargs -0 -r -n1 bash
```

5. Click **Add environment**.

**Start working:** pick the Deslop repo and the `Deslop` environment, or open
https://claude.ai/code?repositories=Nimblesite/Deslop&environment=Deslop

## Google Antigravity (Remote Agents — web, mobile, desktop, CLI)

No manual setup script is needed. [`.agents/environment.json`](.agents/environment.json) runs `bash .devcontainer/setup.sh` automatically on every new Remote Agents session from [antigravity.google.com](https://antigravity.google.com), the Antigravity App (**Remote**), Antigravity Mobile (Android/iOS), or `agy --remote-agent`. Connect `Nimblesite/Deslop` under **Projects > Resources > GitHub** and start working.

## OpenAI Codex (web, mobile, desktop)

Do this once so `Deslop` appears in the Codex mobile app and web composer.

1. Open https://chatgpt.com/codex/settings/environments and click **Create environment**.
2. **Name:** `Deslop`. **Repository:** `Nimblesite/Deslop`.
3. **Setup script** (and **Maintenance script**, if shown): `bash .devcontainer/setup.sh`.
4. **Agent internet access:** enable **Unrestricted / Full** access, then save/publish the environment.
