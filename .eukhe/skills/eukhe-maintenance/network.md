# Outbound allowlist

- eukhe is fully local. Only outbound traffic:
  - the model request to the user's configured provider, and its auth (explicit login, cloud credential metadata);
  - the model lists of the signed-in providers on `eukhe model refresh` and `/models refresh` (each provider's own listing endpoint);
  - the plan usage endpoint of a logged-in provider (Anthropic `api.anthropic.com/api/oauth/usage`, ChatGPT `chatgpt.com/backend-api/wham/usage`, GitHub `api.<domain>/copilot_internal/user`), only on `eukhe usage` (runs read the quota the provider's responses report);
  - user-configured MCP servers;
  - the Signal service, only while `eukhe gateway` runs (through the user's signal-cli);
  - pinned model files from Hugging Face on `eukhe tiny-models download` (each checked against its pinned sha256 before install);
  - the Python kernel's pinned toolchain, once, at the first kernel start or `eukhe kernel install`: Eukhe's uv release and one standalone CPython from github.com (`src/runtime/kernel/kernel-toolchain.json` pins versions and sha256; each archive is checked before use), then locked packages from PyPI when a cell first imports one (`src/runtime/kernel/requirements-kernel.txt`, shipped under `rlm/`, or the project's `.eukhe/requirements-kernel.txt`: exact versions, uv checks each hash) and the resolution of `eukhe kernel lock`;
  - read-only `ssh://` reads to `ssh.hosts` (through the user's `ssh` and `~/.ssh/config`);
  - npm and git traffic of `eukhe package install` and `eukhe package update`;
  - the newest release of gildrb/eukhe from github.com on `eukhe update` and, in the background, at an interactive start of a writable install of the release installer outside CI and offline mode, unless `update.autoDownload` is off (`release.json`, `SHA256SUMS`, the platform tarball) and `nix/release.json` from main on raw.githubusercontent.com; the tarball is checked against both before install. The start only stages it beside the install; `/restart` switches to it.

  No telemetry, automatic catalog fetches, uploads, or automatic model downloads. Nothing is fetched on its own but the kernel's pinned toolchain and its locked packages, and the start's release check (above): pinned or hash-checked, and only when needed.
