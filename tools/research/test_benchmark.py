import io
import os
import unittest
from contextlib import ExitStack, redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from tools.research import benchmark


def measurements():
  return {
    benchmark.interactive: {
      "first_echo_ms": 600,
      "first_turn_ms": 10,
      "interactive_pss_mib": 42,
      "interactive_anon_mib": 30,
    },
    benchmark.turns: {"kernel_turn_ms": 5, "warm_turns_ms": 5, "export_ms": 20},
    benchmark.mutation: {"mutation_ms": 5},
    benchmark.parallel: {"parallel_ms": 5},
    benchmark.children: {"children_ms": 5},
    benchmark.recovery: {"resume_ms": 5},
    benchmark.acp: {"acp_ms": 5},
    benchmark.provider: {"provider_ms": 5},
    benchmark.history: {"history_ms": 5, "cached_history_ms": 5, "render_ms": 5},
    benchmark.gateway: {"gateway_ms": 5},
    benchmark.dashboard: {"dashboard_ms": 5, "dashboard_refresh_ms": 5},
  }


class HistoryTests(unittest.TestCase):
  def measure(self, index, elapsed):
    passes = [
      f"pass={i} parity=exact cache_hit={'true' if i else 'false'} elapsed_ms={i + 1}.000"
      for i in range(8)
    ]
    passes[index] = passes[index].replace(f"{index + 1}.000", elapsed)
    home = SimpleNamespace(path=".", eukhe="eukhe", cwd=".", env={})
    frame = benchmark.history.SENTINEL.encode()
    outputs = [("header\n" + "\n".join(passes)).encode(), frame, frame]
    with (
      patch.object(benchmark.history, "_transcript"),
      patch.object(
        benchmark.history.subprocess,
        "run",
        side_effect=[SimpleNamespace(returncode=0, stdout=data) for data in outputs],
      ),
    ):
      return benchmark.history.measure(home)

  def test_invalid_pass_cannot_disappear_in_the_median(self):
    for index, elapsed in [
      (0, "20.000 elapsed_ms=0.000"),
      (4, "-1.000"),
      (7, "NaN"),
      (2, "inf"),
    ]:
      with self.subTest(index=index, elapsed=elapsed), self.assertRaises(RuntimeError):
        self.measure(index, elapsed)

  def test_cold_and_cached_measurements_are_separate(self):
    result = self.measure(0, "20.000")
    self.assertEqual((result["history_ms"], result["cached_history_ms"]), (20, 5))


class BenchmarkTests(unittest.TestCase):
  def setUp(self):
    self.runs = [measurements() for _ in range(4)]
    self.residents = [
      {f"{name}_pss_mib": 50, f"{name}_anon_mib": 25}
      for _ in self.runs
      for name in ("turns", "parallel", "children", "acp")
    ]
    self.peaks = [i * benchmark.ram_map.KB for i in range(1, 12)]
    self.output = io.StringIO()
    self.errors = io.StringIO()

  def benchmark(self):
    with ExitStack() as stack:
      stack.enter_context(redirect_stdout(self.output))
      stack.enter_context(redirect_stderr(self.errors))
      stack.enter_context(patch.dict(os.environ, UV_PROJECT_ENVIRONMENT="/unused"))
      stack.enter_context(patch.object(benchmark, "stage", return_value=Path("unused")))
      stack.enter_context(patch.object(benchmark.signal, "alarm"))
      stack.enter_context(patch.object(benchmark.ram_map, "Home"))
      stack.enter_context(patch.object(benchmark.ram_map, "parents", return_value={}))
      stack.enter_context(
        patch.object(benchmark, "sample_peak", side_effect=self.peaks)
      )
      resident = stack.enter_context(
        patch.object(benchmark.turns, "resident", side_effect=self.residents)
      )
      for scenario in self.runs[0]:
        rows = [run[scenario] for run in self.runs]
        stack.enter_context(patch.object(scenario, "measure", side_effect=rows))
      benchmark.main()
      self.assertEqual(resident.call_count, 16)
      for scenario in self.runs[0]:
        self.assertEqual(scenario.measure.call_count, 4)

  def assert_rejected(self):
    with self.assertRaises(RuntimeError):
      self.benchmark()
    self.assertEqual(self.output.getvalue(), "")

  def test_missing_export_cannot_reduce_workload_from_100_to_80(self):
    for run in self.runs:
      del run[benchmark.turns]["export_ms"]
    self.assert_rejected()

  def test_complete_workload(self):
    self.benchmark()
    self.assertIn("METRIC workload_ms=100.000\n", self.output.getvalue())

  def test_medians_use_three_workloads_and_peaks_use_only_the_profile(self):
    self.runs[0][benchmark.turns]["export_ms"] = 900
    self.runs[2][benchmark.turns].update(kernel_turn_ms=55, export_ms=0)
    self.runs[3][benchmark.turns].update(kernel_turn_ms=0, export_ms=40)
    self.residents[0]["turns_pss_mib"] = 300
    self.residents[4]["turns_pss_mib"] = 60
    self.residents[8]["turns_pss_mib"] = 30
    self.benchmark()
    expected = {"workload_ms": 115}
    for i, (scenario, values) in enumerate(measurements().items(), 1):
      expected.update(values)
      name = scenario.__name__.rsplit(".", 1)[1]
      expected[f"{name}_sampled_peak_mib"] = i
    for values in self.residents[-4:]:
      expected.update(values)
    self.assertCountEqual(
      self.output.getvalue().splitlines(),
      [f"METRIC {key}={value:.3f}" for key, value in expected.items()],
    )
    self.assertIn("workload_ms: 100.000..130.000, MAD 15.000", self.errors.getvalue())

  def test_profile_requires_even_the_excluded_echo(self):
    del self.runs[0][benchmark.interactive]["first_echo_ms"]
    self.assert_rejected()

  def test_extra_metric_in_last_trial(self):
    self.runs[-1][benchmark.dashboard]["extra_ms"] = 1
    self.assert_rejected()

  def test_another_scenario_cannot_overwrite_export(self):
    self.runs[2][benchmark.mutation]["export_ms"] = 0
    self.assert_rejected()

  def test_another_scenario_cannot_supply_a_missing_export(self):
    for run in self.runs:
      run[benchmark.mutation]["export_ms"] = run[benchmark.turns].pop("export_ms")
    self.assert_rejected()

  def test_incomplete_resident_measurement(self):
    del self.residents[-1]["acp_anon_mib"]
    self.assert_rejected()

  def test_invalid_measurement_cannot_hide_behind_median(self):
    for value in (float("nan"), float("inf"), -1):
      with self.subTest(value=value):
        self.runs[-1][benchmark.turns]["export_ms"] = value
        self.assert_rejected()

  def test_invalid_peak(self):
    self.peaks[-1] = -1
    self.assert_rejected()

  def test_invalid_resident_measurement(self):
    self.residents[-1]["acp_anon_mib"] = float("nan")
    self.assert_rejected()

  def test_nonfinite_workload_from_finite_components(self):
    self.runs[-1][benchmark.turns].update(kernel_turn_ms=1e308, export_ms=1e308)
    self.assert_rejected()


if __name__ == "__main__":
  _ = unittest.main()
