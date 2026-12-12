from fractions import Fraction
from pathlib import Path
from tomllib import loads
from typing import TYPE_CHECKING

from ufor.arpeggiator import Grid, Strum

from arpeg.engine import EngineSettings

if TYPE_CHECKING:
    from reccy.pytest_plugin import SampleConfigRegression

pytest_plugins = ["reccy.pytest_plugin"]


class ExampleSettings(EngineSettings, frozen=True):
    rhythm: Grid = Grid(step="1/4 beat", groove=[Fraction(1)])
    strum: Strum | None = Strum(spacing="1/32 beat")


def test_sample_config(sample_config_regression: "SampleConfigRegression") -> None:
    sample_config_regression(ExampleSettings)
    sample = EngineSettings.model_validate(
        loads(Path("doc/sample-config.toml").read_text())
    )
    assert sample.model_dump() == ExampleSettings(seed=0).model_dump()
