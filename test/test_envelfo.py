from fractions import Fraction
from pathlib import Path
from tomllib import loads

import pytest
from envelfo import patch
from middy import codecs
from ufor import arpeggiator_ports, control, envelfo
from ufor.segments import Segment

from arpeg.envelfo import EnveLFOBridge
from arpeg.midi import MidiPlayer, decode_message
from arpeg.profile import parse_profile


@pytest.mark.parametrize("poll_us", [None, 1000])
def test_composition_trace_and_restoration(poll_us: int | None) -> None:
    trace = loads(Path("conformance/envelfo-composition.toml").read_text())
    player = MidiPlayer(profile=parse_profile(trace["profile"]))
    bridge = _bridge()
    previous = 0
    for action in trace["actions"]:
        tick = action["at_us"] * 1000
        output = []
        if poll_us is not None:
            for t in range(previous + poll_us * 1000, tick, poll_us * 1000):
                output.extend(player.advance(t))
                batch = player.take_events()
                assert not batch.exhausted
                assert not any(e.port == "hit" for e in batch.events)
        for data in action.get("data", []):
            output.extend(player.accept(tick, decode_message(data)))
        if action.get("stop"):
            output.extend(player.stop(tick))
        player.schedule(tick, tempo=action.get("tempo"))
        player = MidiPlayer.model_validate_json(player.model_dump_json())
        batch = player.take_events()
        assert not batch.exhausted
        at = Fraction(action["at_us"], 1_000_000)
        for event in batch.events:
            bridge.receive(at, event)
        result = bridge.observe(at, next_delivery=at + Fraction(1, 1000))
        assert result.values == pytest.approx(
            {"breath": action["breath"], "accent": action["accent"]}
        )
        output.extend(player.realize(result.controls))
        assert [list(codecs.encode(m)) for m in output] == action["output"], action
        player = MidiPlayer.model_validate_json(player.model_dump_json())
        bridge = EnveLFOBridge.model_validate_json(bridge.model_dump_json())
        previous = tick


def test_host_tempo_maps_each_child_without_owning_a_second_clock() -> None:
    bridge = _bridge()
    attack = bridge.definition.envelfos["attack"]
    assert isinstance(attack, envelfo.Envelope)
    definition = bridge.definition.model_copy(
        update={
            "envelfos": {
                **bridge.definition.envelfos,
                "attack": attack.model_copy(
                    update={
                        "clock": control.Clock.beats,
                        "segments": [Segment(duration="1/4 beat", to=1)],
                    }
                ),
            }
        }
    )
    tempo = control.TempoMap.model_validate(
        {"points": [{"at_seconds": 0, "beat": 0, "bpm": 120}]}
    )
    bridge.definition = definition
    bridge.state = patch.initial_patch(definition, Fraction(0), tempo_map=tempo)
    bridge.receive(
        Fraction(0),
        arpeggiator_ports.ArpeggiatorOutput(at=0, port="hit", index=0, revision=1),
        tempo_map=tempo,
    )
    result = bridge.observe(
        Fraction(1, 16), next_delivery=Fraction(1, 8), tempo_map=tempo
    )
    assert result.values == {"breath": 0.125, "accent": 0.5}


def test_pending_delivery_survives_snapshot_without_replaying_a_hit() -> None:
    bridge = _bridge()
    bridge.definition = bridge.definition.model_copy(
        update={
            "envelfos": {
                **bridge.definition.envelfos,
                "wave": envelfo.LFO(
                    rate=1,
                    shape="triangle",
                    center=0.5,
                    depth=0.5,
                    markers=[envelfo.Marker(name="tick", position=Fraction(1, 4))],
                ),
                "held": envelfo.Latch(input="wave"),
            },
            "outputs": {**bridge.definition.outputs, "captured": "held"},
            "events": [
                envelfo.PatchEventConnection(
                    source="wave.tick", target="held", action="capture", delay="50 ms"
                )
            ],
        }
    )
    bridge.state = patch.initial_patch(bridge.definition, Fraction(0))
    hit = arpeggiator_ports.ArpeggiatorOutput(at=0, port="hit", index=0, revision=1)
    bridge.receive(Fraction(0), hit)
    bridge.observe(Fraction(1, 4), next_delivery=Fraction(3, 10))
    assert bridge.state.pending
    saved = bridge.model_dump_json()
    restored = EnveLFOBridge.model_validate_json(saved)
    expected = bridge.observe(Fraction(3, 10), next_delivery=Fraction(2, 5))
    actual = restored.observe(Fraction(3, 10), next_delivery=Fraction(2, 5))
    assert actual == expected
    assert actual.values["captured"] == pytest.approx(0.6)
    assert not restored.state.pending
    assert EnveLFOBridge.model_validate_json(saved).state.pending


def test_same_time_hits_and_invalid_samples_preserve_state() -> None:
    bridge = _bridge()
    for index in range(2):
        bridge.receive(
            Fraction(0),
            arpeggiator_ports.ArpeggiatorOutput(
                at=0, port="hit", index=index, revision=1
            ),
        )
    assert bridge.state.children["attack"].runtime.ordinal == 1
    bridge.definition = bridge.definition.model_copy(
        update={"envelfos": {**bridge.definition.envelfos, "wave": envelfo.LFO(rate=1)}}
    )
    before = bridge.model_dump_json()
    with pytest.raises(ValueError, match="breath"):
        bridge.observe(Fraction(3, 4), next_delivery=Fraction(1))
    assert bridge.model_dump_json() == before


def test_performance_controls_publish_on_the_next_step() -> None:
    trace = loads(Path("conformance/envelfo-performance.toml").read_text())
    for case in trace["cases"]:
        player = MidiPlayer(profile=parse_profile(trace["profile"]))
        for key, velocity in [(60, 100), (64, 90), (67, 80)]:
            player.accept(0, decode_message([144, key, velocity]))
        bridge = _performance_bridge(
            {p: case[p] for p in ("gate", "density", "selection_offset")}
        )
        player.schedule(0)
        observation = bridge.observe(Fraction(0), next_delivery=Fraction(1, 8))
        output = player.realize(observation.controls)
        assert [list(codecs.encode(m)) for m in output] == case["first"]
        for sample in observation.step_controls:
            assert player.control(0, sample) == []
        player = MidiPlayer.model_validate_json(player.model_dump_json())
        bridge = EnveLFOBridge.model_validate_json(bridge.model_dump_json())
        assert (
            bridge.observe(Fraction(1, 8), next_delivery=Fraction(1, 4)).step_controls
            == observation.step_controls
        )
        output = player.advance(125_000_000)
        assert [list(codecs.encode(m)) for m in output] == case["next"]
        output = player.stop(187_500_000)
        assert [list(codecs.encode(m)) for m in output] == case["stop"]


@pytest.mark.parametrize(
    ("port", "value"),
    [
        ("gate", -0.5),
        ("density", 1.5),
        ("selection_offset", 0.5),
        ("selection_offset", float(2**63)),
    ],
)
def test_invalid_performance_sample_preserves_observation(
    port: str, value: float
) -> None:
    bridge = _performance_bridge({port: value})
    saved = bridge.model_dump_json()
    with pytest.raises(ValueError):
        bridge.observe(Fraction(1, 8), next_delivery=Fraction(1, 4))
    assert bridge.model_dump_json() == saved


def test_performance_mappings_require_supported_ports_and_named_outputs() -> None:
    bridge = _bridge()
    data = bridge.model_dump()
    for mapping in [{"gate": "missing"}, {"transposition": "breath"}]:
        with pytest.raises(ValueError):
            EnveLFOBridge.model_validate({**data, "performance": mapping})


def test_performance_samples_follow_the_patch_clock() -> None:
    trace = loads(Path("conformance/envelfo-performance.toml").read_text())
    bridge = _bridge()
    bridge.performance = {"gate": "breath", "density": "breath"}
    for action in trace["observations"]:
        at = Fraction(action["at_us"], 1_000_000)
        observation = bridge.observe(at, next_delivery=at + Fraction(1, 1000))
        expected = Fraction(action["value"])
        assert [(s.port.value, s.value) for s in observation.step_controls] == [
            ("gate", expected),
            ("density", expected),
        ]


def test_density_keeps_the_decimal_sample() -> None:
    case = loads(Path("conformance/envelfo-performance.toml").read_text())[
        "fractional_density"
    ]
    bridge = _performance_bridge({"density": case["sample"]})
    observation = bridge.observe(Fraction(0), next_delivery=Fraction(1, 8))
    assert observation.step_controls[0].value == Fraction(case["python"])


@pytest.mark.parametrize("value", [float(-(2**63)), float(2**63 - 1024)])
def test_selection_mapping_preserves_large_whole_ranks(value: float) -> None:
    bridge = _performance_bridge({"selection_offset": value})
    observation = bridge.observe(Fraction(0), next_delivery=Fraction(1, 8))
    assert observation.step_controls[0].value == Fraction(value)


def _performance_bridge(values: dict[str, float]) -> EnveLFOBridge:
    definition = _bridge().definition
    definition = definition.model_copy(
        update={
            "envelfos": {
                **definition.envelfos,
                **{
                    p: envelfo.Affine(input="wave", scale=0, offset=v)
                    for p, v in values.items()
                },
            },
            "outputs": {**definition.outputs, **{p: p for p in values}},
        }
    )
    return EnveLFOBridge.model_validate(
        {
            "definition": definition,
            "state": patch.initial_patch(definition, Fraction(0)),
            "hit_target": "attack",
            "expression": {},
            "performance": {p: p for p in values},
        }
    )


def _bridge() -> EnveLFOBridge:
    definition = patch.PreparedPatch(
        envelfos={
            "wave": envelfo.LFO(rate=1, shape="triangle", center=0.5, depth=0.5),
            "attack": envelfo.Envelope(
                start="event",
                retrigger="reset",
                segments=[Segment(duration="250 ms", to=1)],
            ),
        },
        outputs={"breath": "wave", "accent": "attack"},
    )
    return EnveLFOBridge(
        definition=definition,
        state=patch.initial_patch(definition, Fraction(0)),
        hit_target="attack",
        expression={"breath": "breath", "pressure": "accent"},
    )
