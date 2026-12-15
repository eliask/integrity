"""Copy each fixture in a real Firefox with the extension installed, inside the test VM.

Run inside the VM by run-in-vm.sh, never on a workstation: it drives a whole browser.

For each fixture page the driver selects the marked text, presses Ctrl+C with a real X11
keystroke, then records, independently of the extension:
  - the selection, read from the page through WebDriver;
  - the clipboard, read with xclip;
  - the toolbar badge and tooltip, read from the browser window;
  - the popup's text, read from the accessibility tree, and a screenshot of the screen with
    the popup open;
  - the popup paste box's headline after a real Ctrl+V of the clipboard.
Results go to results.json next to the screenshots.
"""

from __future__ import annotations

import argparse
import base64
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ADDON_ID = "copied-text-check@integrity-engineering"
ADDON_UUID = "6b1c3c2e-5f0a-4c55-9d38-0f3c1a2b7e11"
WIDGET_ID = "copied-text-check_integrity-engineering-browser-action"
SENTINEL = "clipboard-before-copy"

SELECT_SCRIPT = """
const parts = document.body.dataset.select.split(" ");
let doc = document;
let target = null;
for (const part of parts) {
  target = doc.querySelector(part);
  if (target.localName === "iframe") {
    doc = target.contentDocument;
  }
}
const win = target.ownerDocument.defaultView;
win.focus();
if (target instanceof win.HTMLInputElement || target instanceof win.HTMLTextAreaElement) {
  target.focus();
  target.setSelectionRange(0, target.value.length);
  return { kind: target.type, selected: target.value.slice(target.selectionStart, target.selectionEnd) };
}
const selection = target.ownerDocument.getSelection();
selection.selectAllChildren(target);
return { kind: "page", selected: selection.toString() };
"""

BUTTON_SCRIPT = """
const item = document.getElementById(arguments[0]);
const button = item && (item.querySelector(".unified-extensions-item-action-button") || item);
if (!button) {
  return null;
}
const rect = button.getBoundingClientRect();
const badge = button.querySelector(".toolbarbutton-badge");
return {
  badge: badge ? badge.textContent : button.getAttribute("badge"),
  tooltip: button.getAttribute("tooltiptext") || button.getAttribute("label"),
  x: Math.round(window.mozInnerScreenX + rect.left + rect.width / 2),
  y: Math.round(window.mozInnerScreenY + rect.top + rect.height / 2),
};
"""

# Text of the open extension popup, through the accessibility tree the screen reader would use.
POPUP_TEXT_SCRIPT = """
const done = arguments[arguments.length - 1];
const service = Cc["@mozilla.org/accessibilityService;1"].getService(Ci.nsIAccessibilityService);
const browser = document.querySelector(".webextension-popup-browser");
if (!browser) {
  done(null);
  return;
}
function collect() {
  const lines = [];
  const walk = (acc) => {
    if (acc.childCount === 0) {
      if (acc.name) {
        lines.push(acc.name);
      }
      return;
    }
    for (let child = acc.firstChild; child; child = child.nextSibling) {
      walk(child);
    }
  };
  const root = service.getAccessibleFor(browser);
  if (root) {
    walk(root);
  }
  return lines;
}
let tries = 0;
const poll = () => {
  const lines = collect();
  if (lines.length > 0 || ++tries > 20) {
    done(lines);
  } else {
    setTimeout(poll, 100);
  }
};
poll();
"""


class Driver:
    def __init__(self, base: str):
        self.base = base
        self.session = None

    def call(self, method: str, path: str, body: object | None = None, timeout: float = 120) -> object:
        data = None if body is None else json.dumps(body).encode("utf-8")
        url = self.base + (f"/session/{self.session}" if self.session and path != "/session" else "") + path
        request = urllib.request.Request(url, data=data, method=method, headers={"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return json.load(response)["value"]
        except urllib.error.HTTPError as error:
            raise RuntimeError(f"{method} {path}: {error.read().decode('utf-8', 'replace')}") from None

    def start(self, binary: str, width: int, height: int) -> None:
        prefs = {
            "extensions.webextensions.uuids": json.dumps({ADDON_ID: ADDON_UUID}),
            "browser.shell.checkDefaultBrowser": False,
            "browser.startup.homepage_override.mstone": "ignore",
            "browser.aboutwelcome.enabled": False,
            "ui.systemUsesDarkTheme": 0,
            "accessibility.force_disabled": -1,
            "toolkit.cosmeticAnimations.enabled": False,
            # The VM has no desktop notification service; draw Firefox's own alert window instead.
            "alerts.useSystemBackend": False,
        }
        capabilities = {
            "browserName": "firefox",
            "moz:firefoxOptions": {"binary": binary, "prefs": prefs},
        }
        value = self.call("POST", "/session", {"capabilities": {"alwaysMatch": capabilities}})
        self.session = value["sessionId"]
        self.call("POST", "/window/rect", {"x": 0, "y": 0, "width": width, "height": height})

    def install(self, package: Path) -> None:
        addon = base64.b64encode(package.read_bytes()).decode("ascii")
        self.call("POST", "/moz/addon/install", {"addon": addon, "temporary": True})

    def context(self, name: str) -> None:
        self.call("POST", "/moz/context", {"context": name})

    def script(self, source: str, *args: object, asynchronous: bool = False) -> object:
        kind = "async" if asynchronous else "sync"
        return self.call("POST", f"/execute/{kind}", {"script": source, "args": list(args)})

    def navigate(self, url: str) -> None:
        self.call("POST", "/url", {"url": url})

    def new_tab(self) -> str:
        return self.call("POST", "/window/new", {"type": "tab"})["handle"]

    def switch(self, handle: str) -> None:
        self.call("POST", "/window", {"handle": handle})

    def close_tab(self) -> None:
        self.call("DELETE", "/window")

    def handle(self) -> str:
        return self.call("GET", "/window")

    def quit(self) -> None:
        if self.session:
            self.call("DELETE", "")
            self.session = None


def x11(*args: str, input_text: str | None = None, timeout: float = 20) -> str:
    result = subprocess.run(
        args, input=None if input_text is None else input_text.encode("utf-8"),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(f"{args[0]} failed: {result.stderr.decode('utf-8', 'replace')}")
    return result.stdout.decode("utf-8", "surrogateescape")


def set_clipboard(text: str) -> None:
    subprocess.run(["xclip", "-selection", "clipboard", "-i"], input=text.encode("utf-8"), check=True, timeout=10)


def read_clipboard() -> dict[str, object]:
    targets = subprocess.run(
        ["xclip", "-selection", "clipboard", "-o", "-t", "TARGETS"], capture_output=True, timeout=10, check=False,
    )
    text = subprocess.run(
        ["xclip", "-selection", "clipboard", "-o", "-t", "UTF8_STRING"], capture_output=True, timeout=30, check=False,
    )
    return {
        "targets": targets.stdout.decode("utf-8", "replace").split(),
        "text": text.stdout.decode("utf-8", "surrogateescape") if text.returncode == 0 else None,
    }


def firefox_window() -> str:
    return x11("xdotool", "search", "--sync", "--onlyvisible", "--class", "firefox").split()[0]


def run_fixture(driver: Driver, server: str, fixture: dict, out: Path, tag: str) -> dict[str, object]:
    record: dict[str, object] = {"page": fixture["page"]}
    driver.context("content")
    driver.navigate(f"{server}/{fixture['page']}")
    time.sleep(0.3)
    selection = driver.script(SELECT_SCRIPT)
    record["selection"] = selection

    set_clipboard(SENTINEL)
    window = firefox_window()
    x11("xdotool", "windowactivate", "--sync", window)
    x11("xdotool", "key", "--clearmodifiers", "ctrl+c")
    time.sleep(1.5)
    record["clipboard"] = read_clipboard()

    driver.context("chrome")
    button = driver.script(BUTTON_SCRIPT, WIDGET_ID)
    record["button"] = button
    if button:
        badge = out / f"{Path(fixture['page']).stem}-{tag}-badge.png"
        x11("import", "-window", "root", "-crop", f"96x40+{button['x'] - 48}+{button['y'] - 20}", str(badge))
        x11("xdotool", "mousemove", str(button["x"]), str(button["y"]), "click", "1")
        time.sleep(2.5)
        record["popup"] = driver.script(POPUP_TEXT_SCRIPT, asynchronous=True)
        shot = out / f"{Path(fixture['page']).stem}-{tag}.png"
        x11("import", "-window", "root", str(shot))
        record["screenshot"] = shot.name
        x11("xdotool", "key", "Escape")
        time.sleep(0.3)
    driver.context("content")
    record["paste_box"] = paste_box(driver)
    return record


GRANT_NOTIFICATIONS_SCRIPT = """
const done = arguments[arguments.length - 1];
const { ExtensionPermissions } = ChromeUtils.importESModule("resource://gre/modules/ExtensionPermissions.sys.mjs");
const policy = WebExtensionPolicy.getByID(arguments[0]);
ExtensionPermissions.add(arguments[0], { permissions: ["notifications"], origins: [] }, policy.extension)
  .then(() => done(true), (error) => done(String(error)));
"""


ALERTS_SCRIPT = """
return {
  alerts: [...Services.wm.getEnumerator("alert:alert")].length,
  console: Services.console.getMessageArray().map((m) => m.message).filter((m) => /notif|alert|copied-text/i.test(m)).slice(-5),
};
"""


def notification_check(driver: Driver, server: str, fixture: dict, out: Path, tag: str) -> dict[str, object]:
    """Grant the optional notifications permission, as ticking the popup's box would, and copy a loud page."""
    driver.context("chrome")
    granted = driver.script(GRANT_NOTIFICATIONS_SCRIPT, ADDON_ID, asynchronous=True)
    driver.context("content")
    driver.navigate(f"{server}/{fixture['page']}")
    time.sleep(0.3)
    driver.script(SELECT_SCRIPT)
    x11("xdotool", "windowactivate", "--sync", firefox_window())
    x11("xdotool", "key", "--clearmodifiers", "ctrl+c")
    time.sleep(1.0)
    shot = out / f"notification-{tag}.png"
    x11("import", "-window", "root", str(shot))
    driver.context("chrome")
    seen = driver.script(ALERTS_SCRIPT)
    driver.context("content")
    return {"page": "notification", "granted": granted, "seen": seen, "screenshot": shot.name}


def paste_box(driver: Driver) -> str | None:
    """Paste the clipboard into the popup's paste box, opened as a tab, and read its headline."""
    origin = driver.handle()
    driver.new_tab()
    tabs = driver.call("GET", "/window/handles")
    driver.switch(tabs[-1])
    try:
        driver.navigate(f"moz-extension://{ADDON_UUID}/src/popup.html")
        driver.script("document.getElementById('paste').focus();")
        x11("xdotool", "windowactivate", "--sync", firefox_window())
        x11("xdotool", "key", "--clearmodifiers", "ctrl+v")
        for _ in range(60):
            time.sleep(0.25)
            headline = driver.script("const h = document.querySelector('#paste-result h1'); return h ? h.textContent : null;")
            if headline:
                return headline
        return None
    finally:
        driver.close_tab()
        driver.switch(origin)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--geckodriver", default="http://127.0.0.1:4444")
    parser.add_argument("--server", default="http://127.0.0.1:8765")
    parser.add_argument("--firefox", required=True)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--fixtures", type=Path, required=True, help="fixtures.json")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--width", type=int, default=1280)
    parser.add_argument("--height", type=int, default=900)
    parser.add_argument("--only", nargs="*", help="fixture pages to run")
    args = parser.parse_args()

    fixtures = json.loads(args.fixtures.read_text(encoding="utf-8"))
    if args.only:
        fixtures = [f for f in fixtures if f["page"] in args.only]
    args.out.mkdir(parents=True, exist_ok=True)
    tag = f"{args.width}"
    driver = Driver(args.geckodriver)
    driver.start(args.firefox, args.width, args.height)
    records = []
    try:
        driver.install(args.package)
        time.sleep(1.0)
        for fixture in fixtures:
            try:
                records.append(run_fixture(driver, args.server, fixture, args.out, tag))
            except Exception as error:  # Keep going; the comparison reports the failure.
                records.append({"page": fixture["page"], "error": str(error)})
            print(f"{fixture['page']}: done", flush=True)
        states = [args.out / f"{page}-{tag}-badge.png" for page in ("plain-english", "mixed-script", "password")]
        if all(state.exists() for state in states):
            x11("convert", *map(str, states), "+append", "-scale", "200%", str(args.out / f"badge-states-{tag}.png"))
        loud = next((f for f in fixtures if f["page"] == "mixed-script.html"), None)
        if loud:
            records.append(notification_check(driver, args.server, loud, args.out, tag))
    finally:
        driver.quit()
    (args.out / f"results-{tag}.json").write_text(json.dumps(records, ensure_ascii=False, indent=1), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
