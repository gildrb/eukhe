import math
import os
import signal
import statistics
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from tools.ci import package_release, ram_map
from tools.release import bundle_catalog
from tools.research import (
  acp,
  children,
  dashboard,
  gateway,
  history,
  interactive,
  mutation,
  parallel,
  provider,
  recovery,
  turns,
)

SCENARIOS = {
  interactive: (
    "first_echo_ms",
    "first_turn_ms",
    "interactive_pss_mib",
    "interactive_anon_mib",
  ),
  turns: ("kernel_turn_ms", "warm_turns_ms", "export_ms"),
  mutation: ("mutation_ms",),
  parallel: ("parallel_ms",),
  children: ("children_ms",),
  recovery: ("resume_ms",),
  acp: ("acp_ms",),
  provider: ("provider_ms",),
  history: ("history_ms", "cached_history_ms", "render_ms"),
  gateway: ("gateway_ms",),
  dashboard: ("dashboard_ms", "dashboard_refresh_ms"),
}


def stage(root: Path) -> Path:
  repo = package_release.ROOT
  build = Path(os.environ.get("CARGO_TARGET_DIR", repo / "target")) / "release"
  catalog = root / "catalog"
  bundle_catalog.generate_bundled_catalog_assets(
    bundle_catalog.parse_args(["generate", "--out", str(catalog)])
  )
  dist = root / "dist"
  package_release.stage(
    repo, build / "eukhe", package_release.local_version(repo), dist, catalog, "eukhe"
  )
  (dist / "session_open_bench").symlink_to(build / "examples/session_open_bench")
  (dist / "eukhe-tui-replay").symlink_to(build / "eukhe-tui-replay")
  return dist / "eukhe"


def sample_peak(stop: threading.Event, baseline: set[int]) -> int:
  peak = 0
  while True:
    last = stop.wait(0.01)
    pss = sum(
      fields["Pss"]
      for pid in ram_map.parents().keys() - baseline
      if (fields := ram_map.rollup(pid))
    )
    peak = max(peak, pss)
    if last:
      return peak


def _record(metrics: dict[str, float], key: str, value: float) -> None:
  if key in metrics:
    raise RuntimeError(f"duplicate metric: {key}")
  if type(value) not in (float, int) or not math.isfinite(value) or value < 0:
    raise RuntimeError(f"invalid measurement: {key}")
  metrics[key] = value


def _collect(
  metrics: dict[str, float],
  name: str,
  expected: tuple[str, ...],
  values: dict[str, float],
) -> None:
  required = set(expected)
  if values.keys() != required:
    raise RuntimeError(
      f"{name}: missing {required - values.keys()}, unexpected {values.keys() - required}"
    )
  for key, value in values.items():
    _record(metrics, key, value)


def trial(root: Path, binary: Path, profile: bool) -> dict[str, float]:
  metrics: dict[str, float] = {}
  python = Path(os.environ["UV_PROJECT_ENVIRONMENT"]) / "bin/python"
  for scenario, expected in SCENARIOS.items():
    name = scenario.__name__.rsplit(".", 1)[1]
    home = ram_map.Home(str(root / name), str(binary), str(python))
    home.env.update(EUKHE_OFFLINE="1", UV_OFFLINE="1", TZ="UTC", PYTHONHASHSEED="0")
    signal.alarm(30)
    try:
      if profile:
        stop = threading.Event()
        with ThreadPoolExecutor(max_workers=1) as pool:
          sampler = pool.submit(sample_peak, stop, set(ram_map.parents()))
          try:
            values = scenario.measure(home)
          finally:
            stop.set()
          peak = sampler.result()
          if not peak:
            raise RuntimeError(f"no PSS samples for {name}")
          _record(metrics, f"{name}_sampled_peak_mib", peak / ram_map.KB)
      else:
        values = scenario.measure(home)
      _collect(metrics, name, expected, values)
      if scenario in (turns, parallel, children, acp):
        resident = (f"{name}_pss_mib", f"{name}_anon_mib")
        _collect(metrics, name, resident, turns.resident(home, name))
    finally:
      home.stop()
      signal.alarm(0)
  workload = sum(
    v for k, v in metrics.items() if k.endswith("_ms") and k != "first_echo_ms"
  )
  _record(metrics, "workload_ms", workload)
  return metrics


def main(binary: Path) -> None:
  with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    profile = trial(root / "0", binary, True)
    runs = [trial(root / str(i), binary, False) for i in range(1, 4)]
    for key in runs[0]:
      values = [run[key] for run in runs]
      median = statistics.median(values)
      mad = statistics.median(abs(value - median) for value in values)
      print(
        f"{key}: {min(values):.3f}..{max(values):.3f}, MAD {mad:.3f}", file=sys.stderr
      )
      print(f"METRIC {key}={median:.3f}")
    for key, value in profile.items():
      if key.endswith("_sampled_peak_mib"):
        print(f"METRIC {key}={value:.3f}")


if __name__ == "__main__":
  with tempfile.TemporaryDirectory() as tmp:
    main(stage(Path(tmp)))
