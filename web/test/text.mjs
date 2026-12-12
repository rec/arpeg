import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import init, { TokenPlayer } from '../../dist/web/wasm/arpeg_wasm.js';
import { TextKeyboard } from '../text_keyboard.mjs';

await init({ module_or_path: await readFile(new URL('../../dist/web/wasm/arpeg_wasm_bg.wasm', import.meta.url)) });

test('a stalled text timer reports the original error and allows a restart', async t => {
    const fields = ['order', 'swing', 'latch', 'start', 'clear', 'capture', 'status', 'output']
        .map(id => Object.assign(new EventTarget(), { id }));
    const ui = Object.fromEntries(fields.map(field => [field.id, field]));
    ui.order.value = 'ascending';
    ui.swing.value = '1/2';
    ui.latch.checked = false;
    ui.capture.focus = () => {};
    ui.output.append = text => { ui.output.textContent = text; };
    globalThis.document = { querySelectorAll: () => fields };
    globalThis.window = new EventTarget();
    t.after(() => { delete globalThis.document; delete globalThis.window; });
    let ms = 0;
    let tick;
    t.mock.method(performance, 'now', () => ms);
    t.mock.method(globalThis, 'setInterval', callback => { tick = callback; return 1; });
    t.mock.method(globalThis, 'clearInterval', () => { tick = undefined; });
    await import('../../dist/web/text.mjs');
    function startTyping() {
        ui.start.dispatchEvent(new Event('click'));
        ui.capture.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'a', code: 'KeyA' }));
    }
    startTyping();
    ms = 600_000;
    tick();
    assert.match(ui.status.textContent, /catch-up exceeds 4096/);
    assert.equal(tick, undefined);
    assert.equal(ui.start.textContent, 'Start');
    for (const field of [ui.order, ui.swing, ui.latch]) assert.equal(field.disabled, false);
    startTyping();
    tick();
    assert.equal(ui.output.textContent, 'a');
    ui.start.dispatchEvent(new Event('click'));
});

test('the actual WASM engine arpeggiates text in entry order without MIDI messages', () => {
    const keyboard = new TextKeyboard(new TokenPlayer('ascending', false, '1/4', '4/5', '1/2', ['1'], ['1']));
    try {
        keyboard.press(0n, 'KeyZ', 'z');
        keyboard.press(0n, 'KeyA', 'a');
        keyboard.press(0n, 'KeyL', 'λ');
        assert.deepEqual(keyboard.advance(0n), ['z']);
        assert.deepEqual(keyboard.advance(125000n), ['a']);
        assert.deepEqual(keyboard.advance(250000n), ['λ']);
        keyboard.release(300000n, 'KeyZ');
        assert.deepEqual(keyboard.advance(375000n), ['a']);
        assert.deepEqual(keyboard.stop(400000n), []);
        assert.deepEqual(keyboard.advance(500000n), []);
    } finally { keyboard.player.free(); }
});

test('latched text is decoded before its payload is discarded on chord replacement', () => {
    const keyboard = new TextKeyboard(new TokenPlayer('ascending', true, '1/4', '4/5', '1/2', ['1'], ['1']), true);
    try {
        keyboard.press(0n, 'KeyL', 'λ');
        assert.deepEqual(keyboard.advance(0n), ['λ']);
        keyboard.release(50000n, 'KeyL');
        assert.deepEqual(keyboard.press(150000n, 'KeyX', '😀'), ['λ']);
        assert.deepEqual([...keyboard.tokens.values()], ['😀']);
        assert.deepEqual(keyboard.advance(250000n), ['😀']);
        keyboard.stop(300000n);
    } finally { keyboard.player.free(); }
});

test('preset swing delays the second character while keeping the next pair on time', () => {
    const keyboard = new TextKeyboard(new TokenPlayer('ascending', false, '1/4', '4/5', '2/3', ['1'], ['1']));
    try {
        keyboard.press(0n, 'KeyA', 'a');
        keyboard.press(0n, 'KeyB', 'b');
        assert.deepEqual(keyboard.advance(0n), ['a']);
        assert.deepEqual(keyboard.advance(125000n), []);
        assert.deepEqual(keyboard.advance(166667n), ['b']);
        assert.deepEqual(keyboard.advance(250000n), ['a']);
        keyboard.stop(300000n);
    } finally { keyboard.player.free(); }
});

test('a muted opportunity does not consume the next text selection', () => {
    const keyboard = new TextKeyboard(new TokenPlayer('ascending', false, '1/4', '4/5', '1/2', ['1', '0', '1/2'], ['1', '1/2']));
    try {
        keyboard.press(0n, 'KeyA', 'a');
        keyboard.press(0n, 'KeyB', 'b');
        assert.deepEqual(keyboard.advance(0n), ['a']);
        assert.deepEqual(keyboard.advance(125000n), []);
        assert.deepEqual(keyboard.advance(250000n), ['b']);
        keyboard.stop(300000n);
    } finally { keyboard.player.free(); }
});
