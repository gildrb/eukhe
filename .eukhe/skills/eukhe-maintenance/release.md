# Release ownership

Nightly and `eukhe-check.timer` gate `origin/main` without publishing; shared locked build dir. `make nightly-status` / `make check-status`. Nightly names once-failing retries as flaky; two failures are red. A green check is not release authorization.

Authorized manual release only: `make release` gates the exact commit, builds Linux x64 and dispatches `eukhe-release.yml`. Rootless Docker/cgroup v2 alongside local gate, no host mounts/shared cache; GitHub imports the checksummed draft only after both pass, builds ARM Linux and macOS, removes draft after publish. Workflow selects next patch of workspace `X.Y.0`, tags `eukhe-vX.Y.P`, title `Eukhe vX.Y.P`, updates `nix/release.json`. Never move a tag. Do not publish the SDK npm package; owner only, by hand.

Nonpublishing x64: `python3 .github/scripts/release/local_linux.py --sha "$(git rev-parse HEAD)" --output /tmp/linux-x64.tar`. Latest green `~/.eukhe/ci/linux-x64.tar` includes SHA, checksums, manifest, executable archive and separate decoder; it does not install the CLI. For a transient failure retry failed jobs of the original run, not another dispatch. Denied publication: `python3 .github/scripts/release/recover.py RUN_ID` checks saved `release-publication` files against that run’s attestations. `--publish` requires explicit authorization and maintainer access.

Linux toolchain: `.github/scripts/release/Dockerfile`; when authorized to publish an image, dispatch `build-image.yml` with `tag=jammy-<YYYYMMDD>` and pin the resulting merge-job digest in `eukhe-release.yml`.
