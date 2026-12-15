// Drive the page a `zellij web` build serves, in headless Chromium, and paste into it with a
// synthetic `paste` ClipboardEvent on xterm.js's textarea, as Ctrl+V would.
// Needs PLAYWRIGHT_CORE (the playwright-core package directory) and CHROME_PATH (a Chromium or
// chrome-headless-shell binary). argv[2] is a JSON plan: base, token, session, ready_text, and
// early (clipboard text to paste in the terminal WebSocket's open event, before any render).
// Protocol: one JSON line when the page is ready (bracketed paste on and ready_text shown); then,
// for each stdin line {"paste": text}, one JSON line after the paste has settled; {"end": true}
// closes the browser. Every WebSocket.send of the page is recorded, so what the page sent is known.
import { createRequire } from 'module';
import readline from 'readline';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_CORE);
const plan = JSON.parse(process.argv[2]);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const say = obj => process.stdout.write(JSON.stringify(obj) + '\n');

const hook = (plan) => {
  const hex = u8 => Array.from(u8, b => b.toString(16).padStart(2, '0')).join('');
  window.__wslog = [];
  window.__events = [];
  const Orig = window.WebSocket;
  const origSend = Orig.prototype.send;
  Orig.prototype.send = function (data) {
    let h = '';
    if (typeof data === 'string') h = hex(new TextEncoder().encode(data));
    else if (data instanceof ArrayBuffer) h = hex(new Uint8Array(data));
    else if (ArrayBuffer.isView(data)) h = hex(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
    if (String(this.url).includes('/ws/terminal')) window.__wslog.push(h);
    return origSend.call(this, data);
  };
  window.__doPaste = (text) => {
    const r = { bpm: window.term ? window.term.modes.bracketedPasteMode : null,
                wsState: window.__termWs ? window.__termWs.readyState : null };
    try {
      window.term.focus();
      const dt = new DataTransfer();
      dt.setData('text/plain', text);
      window.term.textarea.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true, composed: true }));
    } catch (e) { r.error = String(e); }
    return r;
  };
  window.WebSocket = class extends Orig {
    constructor(url, protocols) {
      super(url, protocols);
      if (String(url).includes('/ws/terminal')) {
        window.__termWs = this;
        this.addEventListener('open', () => {
          window.__events.push('open');
          if (plan.early !== null && plan.early !== undefined) window.__early = window.__doPaste(plan.early);
        });
        this.addEventListener('message', () => {
          if (!window.__firstMsg) { window.__firstMsg = true; window.__events.push('first message'); }
        });
      }
    }
  };
};

const shows = (text) => {
  if (!(window.term && window.term.modes.bracketedPasteMode)) return false;
  const b = window.term.buffer.active;
  for (let i = 0; i < b.length; i++) { const l = b.getLine(i); if (l && l.translateToString(true).includes(text)) return true; }
  return false;
};

const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH });
try {
  const result = {};
  try {
    const context = await browser.newContext({ viewport: { width: 1200, height: 800 } });
    const login = await context.request.post(plan.base + '/command/login', { data: { auth_token: plan.token, remember_me: false } });
    result.loginStatus = login.status();
    const app = await (await context.request.get(plan.base + '/assets/app.js')).text();
    result.appJs = { framedPaste: app.includes('function framedPaste'), termPaste: app.includes('term.paste(text)') };
    var page = await context.newPage();
    await page.addInitScript(hook, plan);
    await page.goto(plan.base + '/' + plan.session);
    const deadline = Date.now() + 20000;
    result.ready = false;
    while (Date.now() < deadline && !(result.ready = await page.evaluate(shows, plan.ready_text))) await sleep(25);
    await sleep(300);
    Object.assign(result, await page.evaluate(() => ({ early: window.__early || null, events: window.__events, sent: window.__wslog.slice() })));
  } catch (e) {
    result.exception = String(e && e.stack || e).slice(0, 600);
  }
  say(result);
  for await (const line of readline.createInterface({ input: process.stdin })) {
    const command = JSON.parse(line);
    if (command.end) break;
    const mark = await page.evaluate(() => window.__wslog.length);
    const paste = await page.evaluate(text => window.__doPaste(text), command.paste);
    await sleep(command.settle_ms ?? 1000);
    const sent = await page.evaluate(mark => window.__wslog.slice(mark), mark);
    say({ paste, sent });
  }
} finally {
  await browser.close();
}
