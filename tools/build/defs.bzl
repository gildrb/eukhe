"""Shared rules for eukhe's Rust packages.

The package's Cargo manifest is the dependency source: external crates come
from crate_universe (`all_crate_deps`), while workspace dependencies stay
explicit labels in each BUILD file because crate_universe does not model
path dependencies. Production library sources exclude test-only modules so
a test edit does not invalidate and rebuild a production crate.
"""

load("@crates//:defs.bzl", "all_crate_deps", "crate_edition")
load("@rules_rust//cargo:defs.bzl", "cargo_build_script")
load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library", "rust_test")

VERSION = "0.10.0"

_TEST_SRC_EXCLUDE = [
    "src/**/tests.rs",
    "src/**/tests/**",
    "src/**/*_tests.rs",
]

_SRC_EXCLUDE = ["src/main.rs", "src/bin/**"] + _TEST_SRC_EXCLUDE

_COMPILE_DATA_EXCLUDE = [
    "src/**/*.rs",
    "tests/**",
    "build.rs",
    "Cargo.toml",
    "BUILD.bazel",
]

def _package():
    return native.package_name()

def _rust_sources(exclude, optional):
    srcs = native.glob(["src/**/*.rs"], exclude = exclude + optional.values())
    for disabled, pattern in optional.items():
        srcs = srcs + select({
            disabled: [],
            "//conditions:default": native.glob([pattern], exclude = exclude, allow_empty = False),
        })
    return srcs

def eukhe_rust_library(name, visibility, deps = [], dev_deps = [], test_features = [], compile_data = None, extra_compile_data = [], test_compile_data = [], extra_data = [], build_script = False, unit_tests = False, relative_manifest_dir = True, desktop_srcs = None, **kwargs):
    """Build a workspace Rust library from its production sources."""
    package = _package()
    if (desktop_srcs != None) != (name == "eukhe_core"):
        fail("only eukhe_core owns the desktop integration and must declare desktop_srcs")
    optional_srcs = {}
    crate_features = []
    if desktop_srcs != None:
        optional_srcs = {"//tools/build:no_desktop": desktop_srcs}
        crate_features = select({
            "//tools/build:no_desktop": [],
            "//conditions:default": ["desktop"],
        })
        deps = deps + select({
            "//tools/build:no_desktop": [],
            "//conditions:default": ["//src/integrations/desktop:eukhe_desktop"],
        })
    all_deps = deps + ([":build_script"] if build_script else []) + all_crate_deps(
        normal = True,
        package_name = package,
    )
    if compile_data == None:
        compile_data = native.glob(["**/*"], exclude = _COMPILE_DATA_EXCLUDE, allow_empty = True)
    compile_data = compile_data + extra_compile_data
    rust_library(
        name = name,
        srcs = _rust_sources(_SRC_EXCLUDE, optional_srcs),
        crate_features = crate_features,
        crate_name = name,
        version = VERSION,
        edition = crate_edition(package_name = package),
        deps = all_deps,
        compile_data = compile_data,
        visibility = visibility,
        **kwargs
    )
    native.filegroup(
        name = "test_support",
        srcs = native.glob(["tests/**"], allow_empty = True),
        visibility = visibility,
    )
    native.filegroup(
        name = "source_files",
        srcs = native.glob(["src/**"], allow_empty = True),
        visibility = ["//:__pkg__"],
    )
    native.filegroup(
        name = "build_inputs",
        srcs = native.glob(
            ["**/*"],
            exclude = _TEST_SRC_EXCLUDE + [
                "tests/**",
                "ts/**",
                "benches/**",
                "examples/**",
                "**/target/**",
                "**/node_modules/**",
            ],
        ),
        visibility = ["//:__pkg__"],
    )
    if unit_tests:
        rust_test(
            name = "unit_tests",
            srcs = _rust_sources(["src/main.rs", "src/bin/**"], optional_srcs),
            crate_root = "src/lib.rs",
            crate_name = name,
            version = VERSION,
            edition = crate_edition(package_name = package),
            crate_features = crate_features + test_features,
            rustc_env = {"CARGO_MANIFEST_DIR": package} if relative_manifest_dir else {},
            deps = all_deps + dev_deps + all_crate_deps(normal_dev = True, package_name = package),
            compile_data = native.glob(
                ["**/*"],
                exclude = ["src/**/*.rs", "build.rs", "BUILD.bazel", "ts/**"],
                allow_empty = True,
            ) + extra_compile_data + test_compile_data,
            data = native.glob(
                ["**/*"],
                exclude = ["BUILD.bazel", "ts/**"],
                allow_empty = True,
            ) + extra_data,
            size = "large",
            tags = ["manual"],
            visibility = ["//visibility:private"],
        )

def eukhe_rust_binary(name, srcs, deps = [], crate_name = None, **kwargs):
    """Build a Rust binary from a package's manifest dependencies."""
    package = _package()
    rust_binary(
        name = name,
        srcs = srcs,
        crate_name = crate_name,
        edition = crate_edition(package_name = package),
        deps = deps + all_crate_deps(normal = True, package_name = package),
        visibility = ["//tools/build:embedders"],
        **kwargs
    )

def eukhe_build_script(name = "build_script", deps = [], data = [], compile_data = [], use_cc_toolchain = False):
    """Build a Cargo build script from the package's build-dependencies."""
    package = _package()
    cargo_build_script(
        name = name,
        srcs = ["build.rs"],
        edition = crate_edition(package_name = package),
        version = VERSION,
        rustc_env = {"CARGO_PKG_VERSION": VERSION},
        deps = deps + all_crate_deps(build = True, package_name = package),
        data = data,
        compile_data = compile_data,
        build_script_env = {"EUKHE_BAZEL": "1"},
        use_cc_toolchain = use_cc_toolchain,
        tags = ["manual"],
    )
