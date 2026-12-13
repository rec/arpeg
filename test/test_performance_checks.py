from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path

from arpeg.tuning import PreparedTuning

spec = spec_from_file_location(
    "check_performance",
    Path(__file__).resolve().parents[1] / "tools/check_performance.py",
)
assert spec is not None and spec.loader is not None
check_performance = module_from_spec(spec)
spec.loader.exec_module(check_performance)


def test_load_check_explains_independent_playback_failures() -> None:
    assert check_performance.performance_report(0, 3, 3, False).ok
    report = check_performance.performance_report(1, 3, 2, True)
    assert [r.key for r in report.failures] == ["released", "balanced", "capacity"]


def test_tuning_check_reports_each_missing_note_once() -> None:
    tuning = PreparedTuning(first_note=69, pitches=[69, 76], period=None)
    report = check_performance.tuning_report(tuning, [68, 69, 70, 71, 68])
    assert [r.key for r in report.failures] == ["note.68", "note.71"]
