// Serve dist/web locally before running. Install playwright-core into
// dist/browser-check-tools and use the system Chrome installation.
import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
import { chromium } from '../dist/browser-check-tools/node_modules/playwright-core/index.mjs';

const url = 'http://127.0.0.1:8001/';
const browser = await chromium.launch({ channel: 'chrome', headless: false, args: ['--mute-audio'] });
try {
    const context = await browser.newContext();
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(url);
    await checkBends(page);
    await checkFocus(page, context);
    assert.deepEqual(errors, []);
    console.log(`Chrome ${browser.version()}`);
} finally {
    await browser.close();
}

async function checkFocus(page, context) {
    const cdp = await context.newCDPSession(page);
    await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: false });
    await page.bringToFront();
    await page.locator('#play').click();
    await waitForText(page, '#status', 'Playing');

    const c4 = page.getByRole('button', { name: 'C4', exact: true });
    await c4.scrollIntoViewIfNeeded();
    const box = await c4.boundingBox();
    assert.ok(box);
    await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.8);
    await page.mouse.down();
    await page.keyboard.down('a');
    await page.keyboard.down('d');
    await waitForText(page, '#held', 'C4 · E4');
    await loseFocus(page, 'C4');
    await page.mouse.up();
    await waitForText(page, '#held', 'None');
    await page.keyboard.up('a');
    await page.keyboard.up('d');
    console.log('Window blur released typing owners and retained the captured pointer.');

    await page.locator('#latch').check();
    await page.locator('h1').click();
    await page.keyboard.down('a');
    await waitForText(page, '#held', 'C4');
    await waitForText(page, '#sounding', 'C4');
    await loseFocus(page, 'None');
    await page.keyboard.up('a');
    await waitForText(page, '#sounding', 'None');
    await waitForText(page, '#sounding', 'C4');
    await page.locator('#play').click();
    console.log('The latched chord sounded again after the typing owner was released on blur.');
}

async function loseFocus(page, remainingNotes) {
    await page.evaluate(() => {
        if (!document.hasFocus() || document.hidden) throw new Error('Instrument window must begin focused and visible');
        window.instrumentBlur = undefined;
        window.addEventListener('blur', event => {
            window.instrumentBlur = [event.isTrusted, document.visibilityState];
        }, { once: true });
    });
    await page.evaluate(() => {
        const frame = document.createElement('iframe');
        frame.id = 'focus-check';
        frame.srcdoc = '<button autofocus>Focus target</button>';
        document.body.append(frame);
    });
    try {
        await page.frameLocator('#focus-check').getByRole('button').focus();
        await page.waitForFunction(() => window.instrumentBlur, null, { polling: 50 });
        assert.deepEqual(await page.evaluate(() => window.instrumentBlur), [true, 'visible']);
        await waitForText(page, '#held', remainingNotes);
        assert.equal(await page.locator('#status').textContent(), 'Playing');
    } finally {
        await page.locator('#focus-check').evaluate(frame => frame.remove());
        await page.locator('h1').click();
    }
}

function waitForText(page, selector, expected) {
    return page.waitForFunction(
        ([selector, expected]) => document.querySelector(selector).textContent === expected,
        [selector, expected],
        { polling: 16 },
    );
}

async function checkBends(page) {
    const sampleRate = 48_000;
    const wave = await page.evaluate(async rate => {
        const { Synth } = await import('/synth.mjs');
        const audio = new OfflineAudioContext(1, 2 * rate, rate);
        const synth = new Synth(audio);
        const settings = { waveform: 'sine', attack: 0.01, decay: 0.01, sustain: 1, release: 0.02 };
        synth.pitchBend([0xe0, 127, 127], 0.05);
        synth.pitchBend([0xe1, 0, 0], 0.05);
        synth.note({ port: 'note_start', channel: 1, occurrence: 0n, key: 69, velocity: 100 }, 0.05, settings);
        synth.note({ port: 'note_start', channel: 2, occurrence: 1n, key: 81, velocity: 100 }, 0.05, settings);
        synth.pitchBend([0xe0, 0, 0], 0.65);
        synth.pitchBend([0xe1, 127, 127], 1.25);
        return Array.from((await audio.startRendering()).getChannelData(0));
    }, sampleRate);
    const artifact = new URL('../dist/browser-bends.wav', import.meta.url);
    await writeFile(artifact, wav(wave, sampleRate));

    const expected = [
        [0.2, [493.88, 783.99], [392.00, 987.77]],
        [0.8, [392.00, 783.99], [493.88, 987.77]],
        [1.4, [392.00, 987.77], [493.88, 783.99]],
    ];
    for (const [from, present, absent] of expected) {
        const segment = wave.slice(from * sampleRate, (from + 0.35) * sampleRate);
        for (const frequency of present) {
            assert.ok(magnitude(segment, sampleRate, frequency) > 0.07, `Expected ${frequency} Hz at ${from}s`);
        }
        for (const frequency of absent) {
            assert.ok(magnitude(segment, sampleRate, frequency) < 0.005, `Unexpected ${frequency} Hz at ${from}s`);
        }
        console.log(`Web Audio at ${from}s has peaks at ${present.join(' and ')} Hz.`);
    }
}

function magnitude(samples, rate, frequency) {
    let real = 0;
    let imaginary = 0;
    for (const [index, sample] of samples.entries()) {
        const phase = 2 * Math.PI * frequency * index / rate;
        real += sample * Math.cos(phase);
        imaginary += sample * Math.sin(phase);
    }
    return 2 * Math.hypot(real, imaginary) / samples.length;
}

function wav(samples, rate) {
    const data = Buffer.alloc(44 + samples.length * 2);
    data.write('RIFF', 0);
    data.writeUInt32LE(data.length - 8, 4);
    data.write('WAVEfmt ', 8);
    data.writeUInt32LE(16, 16);
    data.writeUInt16LE(1, 20);
    data.writeUInt16LE(1, 22);
    data.writeUInt32LE(rate, 24);
    data.writeUInt32LE(rate * 2, 28);
    data.writeUInt16LE(2, 32);
    data.writeUInt16LE(16, 34);
    data.write('data', 36);
    data.writeUInt32LE(data.length - 44, 40);
    for (const [index, sample] of samples.entries()) {
        data.writeInt16LE(Math.round(sample * 32767), 44 + index * 2);
    }
    return data;
}
