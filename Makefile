check: fmt
	cargo clippy --workspace --all-targets --locked -- -D warnings
	python3 tools/ci/ci_local.py sdk-boundary
	python3 tools/ci/ci_local.py budget-paths
	@command -v uv >/dev/null 2>&1 || { echo "uv not installed: the real-kernel tests build their venv from src/runtime/kernel/uv.lock"; exit 1; }
	UV_PROJECT_ENVIRONMENT=$(CURDIR)/target/acceptance-venv uv run --no-config --locked --only-group acceptance --python 3.14 --project src/runtime/kernel cargo nextest run --workspace --locked
	cargo test --workspace --doc --locked
	$(MAKE) runtime-test
	cargo build --release --workspace --locked

fmt:
	CHECK_RUSTFMT="$$RUSTFMT" RUSTFMT="$(CURDIR)/tools/ci/rustfmt_check.py" cargo fmt --all --check
	ruff format --check --config 'include = ["*.py"]' .
	ruff check --config 'include = ["*.py"]' .

ci-fast:
	@python3 tools/ci/ci_local.py fast

.PHONY: push-main
push-main:
	@python3 tools/ci/ci_nightly.py push-main

ci-local:
	@python3 tools/ci/ci_local.py full

lock:
	@python3 tools/ci/ci_local.py lock

nightly:
	@python3 tools/ci/ci_nightly.py run

release:
	@python3 tools/ci/ci_nightly.py release

nightly-status:
	@python3 tools/ci/ci_nightly.py status

check-status:
	@python3 tools/ci/ci_nightly.py check-status

hooks:
	@command -v prek >/dev/null 2>&1 || { echo "prek not installed (mise use -g github:j178/prek@0.5.7)"; exit 1; }
	prek install --allow-missing-config --hook-type pre-commit --hook-type pre-push

runtime-test:
	UV_PROJECT_ENVIRONMENT=$(CURDIR)/target/runtime-venv uv run --no-config --locked --group kernel --python 3.14 --project src/runtime/kernel python -m unittest discover -s src/runtime/kernel/test

nix-test:
	python3 tools/nix/test_merge_settings.py

nix-check:
	nix flake check --all-systems

nix-vendor:
	nix build --no-link .#eukhe-from-source.cargoDeps

include tools/ci/toolchain.env

laws:
	@bend="$$(python3 tools/ci/pinned_bend.py)" && \
	"$$bend" verification/PROOF.bend | tee /dev/stderr | grep -qx 'ALL PROOFS CHECK' && \
	"$$bend" verification/PROOF.bend --verdict | tee /dev/stderr | grep -qx 'ALL PROOFS CHECK'

bend-core:
	BEND_BIN="$$(python3 tools/ci/pinned_bend.py)" && export BEND_BIN && python3 tools/ci/bend_core.py generate

bend-core-check:
	BEND_BIN="$$(python3 tools/ci/pinned_bend.py)" && export BEND_BIN && python3 tools/ci/bend_core.py check

EMBEDDED_JS_DEPS = src/apps/dashboard/ui/node_modules/.package-lock.json

$(EMBEDDED_JS_DEPS): src/apps/dashboard/ui/package-lock.json
	cd src/apps/dashboard/ui && npm ci --no-audit --no-fund

embedded-js: $(EMBEDDED_JS_DEPS)
	cd src/apps/dashboard/ui && node scripts/embedded-js.ts generate

embedded-js-check: $(EMBEDDED_JS_DEPS)
	cd src/apps/dashboard/ui && node scripts/embedded-js.ts check && npx vp test run scripts/

dashboard-tokens:
	cargo test -p eukhe-bend --lib rules::tokens::tests::regenerate_dashboard_tokens -- --ignored --exact



deny:
	@command -v cargo-deny >/dev/null 2>&1 || { echo "cargo-deny not installed (cargo install cargo-deny --locked)"; exit 1; }
	cargo deny --all-features --workspace --config .config/deny.toml check advisories bans licenses sources

actionlint:
	@command -v actionlint >/dev/null 2>&1 || { echo "actionlint not installed (see rhysd/actionlint releases)"; exit 1; }
	actionlint .github/workflows/eukhe-release.yml .github/workflows/build-image.yml

glibc-gate:
	@case "$(TARGET)" in *-linux-gnu) \
		if ! objdump -T "$(GLIBC_BINARY)" >/dev/null 2>&1; then \
			echo "glibc-gate: unable to inspect $(GLIBC_BINARY) with objdump (build and split first)" >&2; exit 1; \
		fi; \
		syms="$$(objdump -T "$(GLIBC_BINARY)" | grep -o 'GLIBC_[0-9.]*' || true)"; \
		if [ -z "$$syms" ]; then \
			echo "glibc-gate: no GLIBC symbols found in $(GLIBC_BINARY) - refusing to pass without evidence" >&2; exit 1; \
		fi; \
		max_glibc="$$(printf '%s\n' "$$syms" | sort -Vu | tail -1)"; \
		echo "highest GLIBC symbol required: $${max_glibc}"; \
		top="$$(printf '%s\nGLIBC_2.35\n' "$$max_glibc" | sort -Vu | tail -1)"; \
		if [ "$$top" != "GLIBC_2.35" ]; then \
			echo "binary requires $${max_glibc}, above the GLIBC_2.35 (Ubuntu 22.04) baseline" >&2; exit 1; \
		fi \
		;; esac

VERSION := $(shell sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -1)-dev
TARGET := $(shell rustc -vV | sed -n 's/^host: //p')
RUNTIME_DIR ?=
RUNTIME_FLAG = $(if $(RUNTIME_DIR),--runtime-dir $(RUNTIME_DIR),)

CATALOG_ASSETS_DIR = target/catalog-assets
CATALOG_ASSETS_FLAG = --catalog-assets $(CATALOG_ASSETS_DIR)

ifneq ($(filter %-unknown-linux-gnu,$(TARGET)),)
RELEASE_BINARY = target/package/eukhe
RELEASE_DECODER = target/package/eukhe-$(VERSION)-$(if $(filter aarch64-%,$(TARGET)),linux-arm64,linux-x64).debug.gz
RELEASE_ASSEMBLE_FLAGS = --binary $(RELEASE_BINARY) --decoder $(RELEASE_DECODER)
RELEASE_SPLIT = python3 tools/release/split_debug.py --binary target/dist/eukhe --shipped $(RELEASE_BINARY) --out target/package --version "$(VERSION)" --target "$(TARGET)"
RELEASE_VERIFY_DECODER = python3 tools/release/verify_decoders.py target/package
RELEASE_PACKAGE_BUILD = $(RELEASE_CARGO_BUILD)
RELEASE_PACKAGE_FLAGS = --binary $(RELEASE_BINARY) --decoder $(RELEASE_DECODER) --skip-build
GLIBC_BINARY = $(RELEASE_BINARY)
RELEASE_LINK_FLAGS = -C link-arg=-Wl,--build-id
else
ifeq ($(TARGET),aarch64-apple-darwin)
export CARGO_PROFILE_DIST_LTO = false
export CARGO_PROFILE_DIST_DEBUG = 0
export CARGO_PROFILE_DIST_STRIP = debuginfo
endif
RELEASE_ASSEMBLE_FLAGS =
RELEASE_SPLIT = :
RELEASE_VERIFY_DECODER = :
RELEASE_PACKAGE_BUILD = :
RELEASE_PACKAGE_FLAGS =
RELEASE_LINK_FLAGS =
endif

CARGO_HOME_DIR := $(or $(CARGO_HOME),$(HOME)/.cargo)
RELEASE_RUSTFLAGS = --remap-path-prefix=$(CURDIR)=/eukhe --remap-path-prefix=$(CARGO_HOME_DIR)=/cargo $(RELEASE_LINK_FLAGS)
RELEASE_CARGO_BUILD = SOURCE_DATE_EPOCH="$$(git log -1 --format=%ct)" RUSTFLAGS="$(RELEASE_RUSTFLAGS)" cargo build --profile dist --locked --workspace

catalog-assets:
	python3 tools/release/bundle_catalog.py generate --out $(CATALOG_ASSETS_DIR)

MODELS_DEV_REF ?= main
models-dev-pin:
	python3 tools/release/models_dev.py refresh --commit $(MODELS_DEV_REF)
	python3 tools/ci/generate-catalog-fixture.py

rust-pin:
	python3 tools/release/rust_toolchain.py

release-dry-run:
	$(RELEASE_CARGO_BUILD)
	$(RELEASE_SPLIT)
	$(MAKE) glibc-gate
	python3 tools/release/bundle_catalog.py generate --out $(CATALOG_ASSETS_DIR)
	python3 tools/release/assemble_artifacts.py \
		--repo-root . --version "$(VERSION)" --target "$(TARGET)" $(RUNTIME_FLAG) \
		$(RELEASE_ASSEMBLE_FLAGS) $(CATALOG_ASSETS_FLAG) --out-dir target/package
	$(RELEASE_VERIFY_DECODER)
	python3 tools/release/verify_release.py \
		--dist-dir target/package --version "$(VERSION)" --target "$(TARGET)"

audit-build:
	@command -v cargo-auditable >/dev/null 2>&1 || { echo "cargo-auditable not installed (cargo install cargo-auditable --locked)"; exit 1; }
	cargo auditable build --profile dist --locked --workspace

package:
	$(RELEASE_PACKAGE_BUILD)
	$(RELEASE_SPLIT)
	python3 tools/release/bundle_catalog.py generate --out $(CATALOG_ASSETS_DIR)
	python3 tools/ci/package_release.py $(RELEASE_PACKAGE_FLAGS) $(CATALOG_ASSETS_FLAG)

catalog-assets-gates:
	python3 tools/release/test_catalog_assets.py
	python3 tools/release/test_models_dev.py
	python3 tools/release/test_import_linux.py

RUNTIME_LOCK_EXPORT = uv export --frozen --no-header --format requirements-txt --no-emit-project --no-default-groups --group kernel

runtime-lock:
	cd src/runtime/kernel && uv lock && $(RUNTIME_LOCK_EXPORT) > requirements-kernel.txt

runtime-lock-check:
	cd src/runtime/kernel && uv lock --check --offline
	cd src/runtime/kernel && $(RUNTIME_LOCK_EXPORT) | diff -u requirements-kernel.txt -
	python3 tools/release/test_runtime_lock.py

dashboard-ui:
	cd src/apps/dashboard/ui && npm ci --no-audit --no-fund && npx vp check && npx vp test run && npx vp build

SDK_TS_VENV = $(CURDIR)/target/sdk-ts-venv

sdk-ts:
	cargo build --locked -p eukhe-cli --bin eukhe
	UV_PROJECT_ENVIRONMENT=$(SDK_TS_VENV) uv sync --no-config --locked --group kernel --group dev --python 3.14 --project src/runtime/kernel
	uv pip install --no-config --python $(SDK_TS_VENV)/bin/python --no-deps --no-index --no-build-isolation $(addprefix --editable ,$(patsubst %/pyproject.toml,%,$(wildcard skills/*/pyproject.toml)))
	cd src/protocol/sdk/ts && npm ci --no-audit --no-fund && npm run check && \
		EUKHE_E2E_BIN=$(CURDIR)/target/debug/eukhe EUKHE_KERNEL_PYTHON=$(SDK_TS_VENV)/bin/python npm test

.PHONY: check fmt ci-fast ci-local lock nightly release nightly-status check-status hooks runtime-test nix-test nix-check nix-vendor laws bend-core bend-core-check embedded-js embedded-js-check dashboard-tokens deny actionlint glibc-gate release-dry-run audit-build package catalog-assets models-dev-pin rust-pin catalog-assets-gates runtime-lock runtime-lock-check dashboard-ui sdk-ts
