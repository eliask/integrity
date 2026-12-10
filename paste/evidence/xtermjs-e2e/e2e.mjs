import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const [packageDir, chromiumPath, shellHome] = process.argv.slice(2);
if (!packageDir || !chromiumPath) {
  console.error('Usage: node e2e.mjs PACKAGE_DIRECTORY CHROMIUM_PATH [BASH_SCRATCH_DIRECTORY]');
  process.exit(2);
}

const require = createRequire(resolve(packageDir, 'package.json'));
const { chromium } = require('playwright-core');
const xterm = resolve(packageDir, 'node_modules/@xterm/xterm');
const { version } = JSON.parse(readFileSync(resolve(xterm, 'package.json'), 'utf8'));
assert.equal(version, '6.0.0');
const xtermJs = readFileSync(resolve(xterm, 'lib/xterm.js'), 'utf8');
const xtermCss = readFileSync(resolve(xterm, 'css/xterm.css'), 'utf8');
const bridgePath = fileURLToPath(new URL('./ptybridge.py', import.meta.url));

const sleep = ms => new Promise(r => setTimeout(r, ms));
const strip = s => s.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '').replace(/\x1b[()][0-9A-Za-z]/g, '');
const opening = '\x1b[200~';
const closing = '\x1b[201~';

async function bashTrial(browser, label, text, attempt) {
  const page = await browser.newPage();
  await page.setContent(`<html><head><style>${xtermCss}</style></head><body><div id="t"></div></body></html>`);
  await page.addScriptTag({ content: xtermJs });
  await page.evaluate(() => {
    window.term = new Terminal({ cols: 80, rows: 24 });
    term.open(document.getElementById('t'));
  });

  const bridge = spawn('uv', ['run', '--offline', '--no-project', 'python', '-I', bridgePath, shellHome]);
  let output = '';
  let diagnostics = '';
  let relayError = null;
  let exited = false;
  const closed = new Promise(done => {
    bridge.once('close', (code, signal) => {
      exited = true;
      done({ code, signal });
    });
  });
  bridge.on('error', error => { relayError = error.message; });
  bridge.stdin.on('error', error => { relayError = error.message; });
  bridge.stdout.setEncoding('utf8').on('data', chunk => { output += chunk; });
  bridge.stderr.setEncoding('utf8').on('data', chunk => { diagnostics += chunk; });

  let prompt = false;
  let bracketed = false;
  let seen = 0;
  let sent = '';
  let after = '';
  let writtenBytes = null;
  let exitedBeforeObservation = false;
  try {
    const deadline = Date.now() + 5000;
    while (!exited && Date.now() < deadline) {
      const current = output;
      bracketed = await page.evaluate(async chunk => {
        await new Promise(done => term.write(chunk, done));
        return term.modes.bracketedPasteMode;
      }, current.slice(seen));
      seen = current.length;
      prompt = current.includes('PROMPT> ');
      if (prompt && bracketed) break;
      await sleep(50);
    }

    if (prompt && bracketed && !exited) {
      sent = await page.evaluate(value => {
        const chunks = [];
        const listener = term.onData(chunk => chunks.push(chunk));
        term.focus();
        const clipboardData = new DataTransfer();
        clipboardData.setData('text/plain', value);
        term.textarea.dispatchEvent(new ClipboardEvent('paste', {
          clipboardData, bubbles: true, cancelable: true,
        }));
        listener.dispose();
        return chunks.join('');
      }, text);
      if (sent) {
        const before = output.length;
        bridge.stdin.write(sent);
        const writeDeadline = Date.now() + 5000;
        while (!diagnostics.includes('\n') && !exited && !relayError && Date.now() < writeDeadline) {
          await sleep(20);
        }
        const written = /^wrote (\d+) bytes\n$/.exec(diagnostics);
        if (written) {
          writtenBytes = Number(written[1]);
          await sleep(1500);
          after = strip(output.slice(before));
        }
      }
    }
    exitedBeforeObservation = exited;
  } finally {
    bridge.stdin.end();
    await page.close();
  }

  const { code, signal } = await closed;
  const openingMarker = sent.startsWith(opening);
  const closingMarker = sent.endsWith(closing);
  const expected = opening + text.replaceAll('\n', '\r') + closing;
  const valid = prompt && bracketed && sent === expected && writtenBytes === Buffer.byteLength(sent)
    && diagnostics === `wrote ${writtenBytes} bytes\n`
    && !exitedBeforeObservation && code === 0 && relayError === null;
  const ranLaterLine = valid ? after.split(/\r?\n|\r/).some(line => line.trim() === 'PWNED') : null;
  return {
    label, attempt, prompt, bracketed, openingMarker, closingMarker, sent,
    relay: { writtenBytes, exitedBeforeObservation, code, signal, error: relayError, diagnostics },
    valid, ranLaterLine, output: after,
  };
}

async function bashTrials(browser) {
  const cases = [
    ['plain', 'echo one\necho PW""NED\n'],
    ['Ctrl+C', 'echo one\x03\necho PW""NED\n'],
  ];
  const bash = execFileSync('/bin/bash', ['--version'], { encoding: 'utf8' }).split('\n')[0];
  console.log(JSON.stringify({ xtermjs: version, chromium: browser.version(), bash }));
  const runs = 5;
  for (const [label, text] of cases) {
    let valid = 0;
    let ranLaterLine = 0;
    for (let attempt = 1; attempt <= runs; attempt++) {
      const result = await bashTrial(browser, label, text, attempt);
      console.log(JSON.stringify(result));
      if (result.valid) valid++;
      if (result.ranLaterLine) ranLaterLine++;
    }
    console.log(JSON.stringify({ label, valid, invalid: runs - valid, ranLaterLine }));
    if (valid !== runs) {
      console.error(`${label}: inconclusive, expected ${runs} valid attempts and zero invalid attempts`);
      process.exitCode = 1;
    }
  }
}

async function plainCheck(browser) {
  const page = await browser.newPage();
  await page.setContent('<div id="terminal"></div>');
  await page.addStyleTag({ path: resolve(xterm, 'css/xterm.css') });
  await page.addScriptTag({ path: resolve(xterm, 'lib/xterm.js') });

  console.log('xterm.js %s, Chromium %s', version, browser.version());
  for (const bracketed of [false, true]) {
    const sent = await page.evaluate(async (enableBracketing) => {
      const terminal = new Terminal({ cols: 80, rows: 24 });
      terminal.open(document.getElementById('terminal'));
      if (enableBracketing) {
        await new Promise((done) => terminal.write('\x1b[?2004h', done));
      }

      const data = [];
      terminal.onData((chunk) => data.push(chunk));
      const clipboardData = new DataTransfer();
      clipboardData.setData('text/plain', 'alpha\nbeta\n');
      terminal.textarea.dispatchEvent(new ClipboardEvent('paste', {
        clipboardData,
        bubbles: true,
        cancelable: true,
      }));
      terminal.dispose();
      return data.join('');
    }, bracketed);

    const expected = bracketed ? '\x1b[200~alpha\rbeta\r\x1b[201~' : 'alpha\rbeta\r';
    assert.equal(sent, expected);
    console.log('  bracketed=%s: %s', bracketed, JSON.stringify(sent));
  }
}

const browser = await chromium.launch({ executablePath: chromiumPath });
try {
  if (shellHome) {
    await bashTrials(browser);
  } else {
    await plainCheck(browser);
  }
} finally {
  await browser.close();
}
