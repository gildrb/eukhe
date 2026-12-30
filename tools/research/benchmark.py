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

SCENARIOS = (
  interactive,
  turns,
  mutation,
  parallel,
  children,
  recovery,
  acp,
  provider,
  history,
  gateway,
  dashboard,
)


def stage(root: Path) -> Path:
  repo = package_release.ROOT
  build = repo / "target/release"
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


def trial(root: Path, binary: Path, profile: bool) -> dict[str, float]:
  metrics: dict[str, float] = {}
  python = Path(os.environ["UV_PROJECT_ENVIRONMENT"]) / "bin/python"
  for scenario in SCENARIOS:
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
            metrics.update(scenario.measure(home))
          finally:
            stop.set()
          peak = sampler.result()
          if not peak:
            raise RuntimeError(f"no PSS samples for {name}")
          metrics[f"{name}_sampled_peak_mib"] = peak / ram_map.KB
      else:
        metrics.update(scenario.measure(home))
      if scenario in (turns, parallel, children, acp):
        metrics.update(turns.resident(home, name))
    finally:
      home.stop()
      signal.alarm(0)
  metrics["workload_ms"] = sum(
    v for k, v in metrics.items() if k.endswith("_ms") and k != "first_echo_ms"
  )
  return metrics


def main() -> None:
  with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    binary = stage(root)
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
  main()
