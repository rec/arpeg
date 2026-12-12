import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { initSync, MidiPlayer } from '../../../dist/web/wasm/arpeg_wasm.js';

test('generated web bindings load and exchange MIDI messages', () => {
    initSync({
        module: readFileSync(new URL('../../../dist/web/wasm/arpeg_wasm_bg.wasm', import.meta.url)),
    });
    const profile = readFileSync(new URL('../../../conformance/up.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        assert.deepEqual(player.accept(0n, new Uint8Array([0x90, 60, 100]), 'both'), []);
        assert.deepEqual(player.advance(0n), [new Uint8Array([0x90, 60, 100])]);
        assert.equal(player.beat, '0');
        assert.equal(player.active, true);
        assert.deepEqual(player.stop(50_000n), [new Uint8Array([0x80, 60, 0])]);
        assert.equal(player.active, false);
        assert.throws(() => player.accept(50_000n, new Uint8Array(), 'both'));
    } finally {
        player.free();
    }
});

test('Envelfo expression updates immediately and restores known values at handoff', () => {
    const profile = readFileSync(new URL('../../../conformance/envelfo-expression.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        assert.deepEqual(player.advance(0n), [new Uint8Array([144, 60, 100])]);
        assert.throws(() => player.control(0n, 'breath', '2'));
        assert.deepEqual(player.control(0n, 'breath', '1/2'), [new Uint8Array([176, 2, 64])]);
        assert.deepEqual(player.control(25_000n, 'bend', '-1'), [new Uint8Array([224, 0, 0])]);
        assert.deepEqual(player.control(50_000n, 'pressure', '1'), [new Uint8Array([208, 127])]);
        assert.deepEqual(player.accept(75_000n, new Uint8Array([176, 2, 127]), 'both'), []);
        assert.deepEqual(player.advance(125_000n), [
            new Uint8Array([128, 60, 0]), new Uint8Array([176, 2, 64]),
            new Uint8Array([224, 0, 0]), new Uint8Array([208, 127]), new Uint8Array([144, 60, 100]),
        ]);
    } finally {
        player.free();
    }
});

test('transposition controls and preset boundaries work through web bindings', () => {
    const profile = readFileSync(new URL('../../../conformance/transpose-fold.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 127, 100]), 'both');
        assert.deepEqual(player.advance(0n), [new Uint8Array([144, 127, 100])]);
        assert.throws(() => player.control(50_000n, 'transposition', '1/2'));
        assert.deepEqual(player.control(50_000n, 'transposition', '-128'), []);
        assert.deepEqual(player.advance(125_000n), [new Uint8Array([128, 127, 0]), new Uint8Array([144, 11, 100])]);
        assert.deepEqual(player.stop(150_000n), [new Uint8Array([128, 11, 0])]);
    } finally {
        player.free();
    }
});

test('selection offset uses source ranks and configurable rests through web bindings', () => {
    const profile = readFileSync(new URL('../../../conformance/offset-rest.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 90]), 'both');
        assert.deepEqual(player.advance(0n), [new Uint8Array([144, 64, 90])]);
        assert.throws(() => player.control(50_000n, 'selection_offset', '1/2'));
        assert.deepEqual(player.control(50_000n, 'selection_offset', '-1'), []);
        assert.deepEqual(player.advance(125_000n), [new Uint8Array([128, 64, 0]), new Uint8Array([144, 60, 100])]);
        player.control(150_000n, 'selection_offset', '2');
        assert.deepEqual(player.advance(250_000n), [new Uint8Array([128, 60, 0])]);
        assert.equal(player.take_events().events.at(-1).port, 'rest');
    } finally {
        player.free();
    }
});

test('Envelfo ports return exact event coordinates and accept step-boundary controls', () => {
    const profile = readFileSync(new URL('../../../conformance/envelfo-ports.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([0x90, 60, 100]), 'both');
        assert.deepEqual(player.control(0n, 'gate', '1/5'), []);
        assert.deepEqual(player.advance(0n), [new Uint8Array([0x90, 60, 100])]);
        assert.deepEqual(player.take_events(), { events: [
            { channel: 1, at: '0', port: 'step', index: 0n, revision: 1n },
            { channel: 1, at: '0', port: 'hit', index: 0n, revision: 1n },
        ], notes: [{ channel: 1, at: '0', port: 'note_start', occurrence: 0n, source: 'input:0', key: 60, velocity: 100 }], exhausted: false });
        assert.throws(() => player.control(10_000n, 'density', '2'));
        assert.throws(() => player.control(10_000n, 'other', '1'));
        assert.throws(() => player.control(10_000n, 'gate', '0.5'));
        assert.deepEqual(player.advance(25_000n), [new Uint8Array([0x80, 60, 0])]);
        assert.deepEqual(player.control(50_000n, 'density', '0'), []);
        assert.deepEqual(player.advance(125_000n), []);
        assert.deepEqual(player.take_events(), { events: [
            { channel: 1, at: '1/4', port: 'step', index: 1n, revision: 1n },
            { channel: 1, at: '1/4', port: 'rest', index: 1n, revision: 1n },
        ], notes: [{ channel: 1, at: '1/20', port: 'note_end', occurrence: 0n, source: 'input:0', key: 60, velocity: 0 }], exhausted: false });
    } finally {
        player.free();
    }
});

test('strums and independent lanes preserve channels and cancel queued attacks', () => {
    const profile = readFileSync(new URL('../../../conformance/strummed-lanes.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        for (const [key, velocity] of [[60, 90], [64, 80], [67, 70]]) {
            player.accept(0n, new Uint8Array([144, key, velocity]), 'both');
        }
        assert.deepEqual(player.advance(0n), [new Uint8Array([144, 60, 90]), new Uint8Array([145, 48, 90])]);
        assert.deepEqual(player.advance(62_500n), [new Uint8Array([144, 64, 80])]);
        assert.deepEqual(player.take_events().notes.map(n => n.channel), [1, 2, 1]);
        assert.deepEqual(player.stop(75_000n), [new Uint8Array([128, 60, 0]), new Uint8Array([128, 64, 0]), new Uint8Array([129, 48, 0])]);
        assert.deepEqual(player.advance(200_000n), []);
    } finally {
        player.free();
    }
});

test('note lifecycle identifies delivered pitches and cleanup releases', () => {
    const profile = readFileSync(new URL('../../../conformance/up.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.advance(0n);
        assert.deepEqual(player.take_events().notes, [{ channel: 1, at: '0', port: 'note_start', occurrence: 0n, source: 'input:0', key: 60, velocity: 100 }]);
        player.control(50_000n, 'transposition', '12');
        player.advance(125_000n);
        assert.deepEqual(player.take_events().notes, [
            { channel: 1, at: '1/5', port: 'note_end', occurrence: 0n, source: 'input:0', key: 60, velocity: 0 },
            { channel: 1, at: '1/4', port: 'note_start', occurrence: 1n, source: 'input:0', key: 72, velocity: 100 },
        ]);
        player.stop(150_000n);
        assert.deepEqual(player.take_events().notes, [{ channel: 1, at: '3/10', port: 'note_end', occurrence: 1n, source: 'input:0', key: 72, velocity: 0 }]);
        player.stop(160_000n);
        assert.deepEqual(player.take_events().notes, []);
    } finally {
        player.free();
    }
});

test('rhythm cycle notifications keep their exact phase through rests and seeks', () => {
    const profile = readFileSync(new URL('../../../conformance/cycle-rests.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.control(0n, 'density', '0');
        assert.deepEqual(player.advance(0n), []);
        assert.deepEqual(player.take_events().events.map(e => [e.port, e.index]), [['cycle', 0n], ['step', 0n], ['rest', 0n]]);
        player.advance(375_000n);
        assert.deepEqual(player.take_events().events.filter(e => e.port === 'cycle'), [
            { channel: 1, at: '3/4', port: 'cycle', index: 3n, revision: 0n },
        ]);
        player.accept(400_000n, new Uint8Array([242, 6, 0]), 'both');
        player.advance(400_000n);
        assert.deepEqual(player.take_events().events.map(e => [e.port, e.index]), [['cycle', 6n], ['step', 6n], ['rest', 6n]]);
    } finally {
        player.free();
    }
});

test('capture readiness reports publication before the step and omits empty undo', () => {
    const profile = readFileSync(new URL('../../../conformance/phrase-wind.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.capture(0n, 'record');
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.capture(10_000n, 'commit');
        assert.deepEqual(player.take_events().events.map(e => e.port), ['step', 'rest']);
        player.advance(125_000n);
        assert.deepEqual(player.take_events(), { events: [
            { channel: 1, at: '1/4', port: 'capture_ready', index: 1n, revision: 1n },
            { channel: 1, at: '1/4', port: 'step', index: 1n, revision: 1n },
            { channel: 1, at: '1/4', port: 'hit', index: 1n, revision: 1n },
        ], notes: [{ channel: 1, at: '1/4', port: 'note_start', occurrence: 0n, source: 'take-0:note-0', key: 60, velocity: 100 }], exhausted: false });
        player.advance(250_000n);
        assert.deepEqual(player.take_events().events.map(e => e.port), ['step', 'hit']);
        player.capture(260_000n, 'undo');
        player.advance(375_000n);
        assert.deepEqual(player.take_events().events.map(e => [e.port, e.revision]), [['step', 2n], ['rest', 2n]]);
    } finally {
        player.free();
    }
});

test('phrase controls publish committed takes and preserve sounding output', () => {
    const profile = readFileSync(new URL('../../../conformance/phrase-wind.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        assert.throws(() => player.capture(0n, 'commit'));
        assert.deepEqual(player.capture(0n, 'record'), []);
        assert.deepEqual(player.capture_state, [true, 0, 0]);
        player.accept(0n, new Uint8Array([0x90, 60, 100]), 'both');
        assert.deepEqual(player.capture(10_000n, 'commit'), []);
        assert.deepEqual(player.capture_state, [false, 0, 0]);
        assert.deepEqual(player.advance(125_000n), [new Uint8Array([0x90, 60, 100])]);
        assert.deepEqual(player.capture_state, [false, 1, 1]);
        player.capture(150_000n, 'record');
        player.accept(160_000n, new Uint8Array([0x90, 64, 90]), 'both');
        player.capture(175_000n, 'overdub');
        assert.deepEqual(player.advance(250_000n), [new Uint8Array([0x80, 60, 0]), new Uint8Array([0x90, 60, 100])]);
        assert.deepEqual(player.capture_state, [false, 2, 2]);
        assert.deepEqual(player.capture(260_000n, 'undo'), []);
        assert.deepEqual(player.advance(375_000n), [new Uint8Array([0x80, 60, 0]), new Uint8Array([0x90, 60, 100])]);
        assert.deepEqual(player.capture_state, [false, 1, 3]);
        assert.deepEqual(player.clear(380_000n), [new Uint8Array([0x80, 60, 0])]);
        assert.deepEqual(player.capture_state, [false, 0, 4]);
    } finally {
        player.free();
    }
});

test('conditional hits preserve selection and tie through the next pass', () => {
    const profile = `name="conditional"
title="Conditional"
[body]
rhythm={kind="pattern",steps=[{kind="hit",duration="1/2 beat",repeats=2,condition={passes=[2],out_of=2}},{kind="tie",duration="1/4 beat"},{kind="rest",duration="1/4 beat"}]}`;
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 80]), 'both');
        assert.deepEqual(player.advance(499_999n), []);
        assert.deepEqual(player.advance(500_000n), [new Uint8Array([144, 60, 100])]);
        assert.deepEqual(player.advance(850_000n), [
            new Uint8Array([128, 60, 0]), new Uint8Array([144, 60, 100]),
            new Uint8Array([128, 60, 0]),
        ]);
        assert.deepEqual(player.advance(1_499_999n), []);
        assert.deepEqual(player.advance(1_500_000n), [new Uint8Array([144, 64, 80])]);
    } finally {
        player.free();
    }
});

test('finite rhythm passes preserve the final gate beyond the ending', () => {
    const profile = `name="finite"
title="Finite"
[body]
patterns={gates=["1","2"]}
rhythm={kind="pattern",cycles=1,steps=[{kind="tie",duration="1/4 beat"},{kind="hit",duration="1/4 beat"}]}`;
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        assert.deepEqual(player.advance(125_000n), [new Uint8Array([144, 60, 100])]);
        assert.deepEqual(player.advance(250_000n), []);
        assert.deepEqual(player.advance(325_000n), [new Uint8Array([128, 60, 0])]);
        assert.deepEqual(player.advance(1_000_000n), []);
        assert.equal(player.active, true);
    } finally {
        player.free();
    }
});

test('groove templates place exact starts through the generated bindings', () => {
    const profile = `name="groove"
title="Groove"
[body]
rhythm={kind="grid",step="1/4 beat",groove=[3,1,2,2]}`;
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 80]), 'both');
        assert.deepEqual(player.advance(0n), [new Uint8Array([144, 60, 100])]);
        assert.deepEqual(player.advance(150_000n), [new Uint8Array([128, 60, 0])]);
        assert.deepEqual(player.advance(187_499n), []);
        assert.deepEqual(player.advance(187_500n), [new Uint8Array([144, 64, 80])]);
        assert.deepEqual(player.advance(237_500n), [new Uint8Array([128, 64, 0])]);
        assert.deepEqual(player.advance(250_000n), [new Uint8Array([144, 60, 100])]);
        assert.deepEqual(player.advance(375_000n), [new Uint8Array([128, 60, 0]), new Uint8Array([144, 64, 80])]);
        assert.throws(() => new MidiPlayer(profile.replace('groove=[3,1,2,2]', 'groove=[3,1,2,2],swing="2/3"'), 'internal', 120, 500_000n));
    } finally {
        player.free();
    }
});

test('weighted transition profiles select the same path through web bindings', () => {
    const profile = readFileSync(new URL('../../../conformance/transition.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 80]), 'both');
        player.accept(0n, new Uint8Array([144, 67, 60]), 'both');
        assert.deepEqual(player.advance(500_000n).filter(m => m[0] === 144).map(m => m[1]), [60, 64, 67, 64, 67]);
        assert.throws(() => new MidiPlayer(profile.replace('seed = 42', ''), 'internal', 120, 500_000n));
    } finally {
        player.free();
    }
});

test('interval envelopes select signed rank moves through web bindings', () => {
    const profile = readFileSync(new URL('../../../conformance/interval-envelope.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 80]), 'both');
        player.accept(0n, new Uint8Array([144, 67, 60]), 'both');
        assert.deepEqual(player.advance(750_000n).filter(m => m[0] === 144).map(m => m[1]), [60, 60, 67, 60, 64, 60, 64]);
        assert.throws(() => new MidiPlayer(profile.replace('seed = 42', ''), 'internal', 120, 500_000n));
    } finally {
        player.free();
    }
});

test('finite grammars prepare deterministic index patterns through web bindings', () => {
    const profile = readFileSync(new URL('../../../conformance/grammar.toml', import.meta.url), 'utf8');
    const player = new MidiPlayer(profile, 'internal', 120, 500_000n);
    try {
        player.accept(0n, new Uint8Array([144, 60, 100]), 'both');
        player.accept(0n, new Uint8Array([144, 64, 80]), 'both');
        assert.deepEqual(player.advance(625_000n).filter(m => m[0] === 144).map(m => m[1]), [60, 64, 60, 60, 64, 60]);
        assert.throws(() => new MidiPlayer(profile.replace('rounds=3', 'rounds=33'), 'internal', 120, 500_000n));
    } finally {
        player.free();
    }
});
