from arpeg.tuning import PreparedTuning
from tools.check_performance import performance_report, tuning_report


def test_load_check_explains_independent_playback_failures() -> None:
    assert performance_report(0, 3, 3, False).ok
    report = performance_report(1, 3, 2, True)
    assert [r.key for r in report.failures] == ["released", "balanced", "capacity"]


def test_tuning_check_reports_each_missing_note_once() -> None:
    tuning = PreparedTuning(first_note=69, pitches=[69, 76], period=None)
    report = tuning_report(tuning, [68, 69, 70, 71, 68])
    assert [r.key for r in report.failures] == ["note.68", "note.71"]
