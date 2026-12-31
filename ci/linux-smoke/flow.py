#!/usr/bin/env python3
"""Smoke of an installed release on Linux, on testnet: the .deb and the AppImage, as a user gets them.

  flow.py --deb FILE --appimage FILE --out DIR --version X.Y.Z[-rc.N] [--only REGEX]
  flow.py --appimage OLD --update-to NEW --update-file FILE [--candidates] --out DIR --version X.Y.Z[-rc.N]

Drives the released app through WebKitWebDriver, the driver WebKitGTK itself comes with: no debug build. Needs
Ubuntu 24.04 with what setup.sh installs, and a user who may use sudo to install the .deb. Python's standard library only.

.deb:      install, first start, create a wallet, About, Lock and unlock, the update check, quit, remove.
AppImage:  first start, restore the throwaway phrase of ci/rc-smoke/testnet-restore.json, sync, Receive, a small send to
           the wallet's own address, Activity, the update check, a payment as Send offers it (from Shielded), quit,
           start again.
--update-to: only that the installed OLD AppImage is offered NEW, installs it (the very file FILE), restarts into it and
           still opens its wallet. --candidates turns on release candidates first.

Writes DIR/steps.tsv, summary.md, a screenshot after each step and the app's logs. Recovery phrases are never captured.
A step that needs a failed one is skipped; the exit code is 1 when a step failed or was skipped for that.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ELEMENT = "element-6066-11e4-a52e-4f735466cecf"
HERE = pathlib.Path(__file__).resolve().parent
PASS = f"qa {os.environ.get('GITHUB_RUN_ID', 'local')} pass!"


class Failed(Exception):
    pass


class TimedOut(Failed):
    pass


def until(what, seconds, probe, every=0.3):
    """The first true answer of `probe` within `seconds`."""
    end = time.monotonic() + seconds
    while True:
        answer = probe()
        if answer:
            return answer
        if time.monotonic() > end:
            raise TimedOut(f"timed out after {seconds} s: {what}")
        time.sleep(every)


class App:
    """One installed copy on a desktop of its own: display, session bus, window manager and keyring."""

    def __init__(self, name, display, binary, out):
        self.name, self.binary, self.out = name, binary, out
        self.appimage = pathlib.Path(binary).name.endswith(".AppImage")
        self.port, self.session, self.shots = 4800 + display, None, 0
        self.home = pathlib.Path(tempfile.mkdtemp(prefix=f"dw-{name}-"))
        self.data = self.home / "data"
        self.data.mkdir(mode=0o700, parents=True)
        run = self.home / "run"
        run.mkdir(mode=0o700)
        self.log = open(out / f"app-{name}.log", "ab")
        self.env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "XDG_DATA_HOME", "XDG_CONFIG_HOME")
                    and not k.startswith(("GITHUB_", "ACTIONS_", "RUNNER_"))}
        self.env.update(DISPLAY=f":{display}", LANG="en_US.UTF-8", GDK_BACKEND="x11", XDG_CURRENT_DESKTOP="GNOME",
                        XDG_RUNTIME_DIR=str(run), HOME=str(self.home), DW_LOG="info", TAURI_AUTOMATION="true",
                        TAURI_WEBVIEW_AUTOMATION="true", GIO_USE_NETWORK_MONITOR="netlink")
        self.spawn(["Xvfb", f":{display}", "-screen", "0", "1360x900x24", "-nolisten", "tcp"])
        until("the display", 20, lambda: self.run(["xdpyinfo"]).returncode == 0)
        bus = self.run(["dbus-launch", "--sh-syntax"]).stdout
        self.env["DBUS_SESSION_BUS_ADDRESS"] = re.search(r"ADDRESS='([^']+)'", bus).group(1)
        self.spawn(["openbox"])
        self.run(["gnome-keyring-daemon", "--unlock", "--components=secrets"], input="\n")
        self.driver = None

    def driver_ready(self):
        try:
            return self.call("GET", "/status")
        except (OSError, Failed):
            return None

    def spawn(self, command):
        return subprocess.Popen(command, env=self.env, stdout=self.log, stderr=self.log, start_new_session=True)

    def run(self, command, **kwargs):
        return subprocess.run(command, env=self.env, capture_output=True, text=True, check=False, **kwargs)

    # --- WebDriver
    def call(self, method, path, body=None, seconds=120):
        data = None if method == "GET" else json.dumps(body or {}).encode()
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", method=method, data=data,
                                         headers={"content-type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=seconds) as answer:
                return json.load(answer)["value"]
        except urllib.error.HTTPError as error:
            value = json.load(error).get("value") or {}
            raise Failed(f"{path.rsplit('/', 1)[-1]}: {value.get('error')}: {str(value.get('message'))[:200]}") from None

    def start(self):
        # A driver has one session, and an app that ended by itself does not end it.
        if self.driver:
            self.driver.kill()
            self.driver.wait()
        self.driver = self.spawn(["WebKitWebDriver", f"--port={self.port}"])
        until("WebKitWebDriver", 20, self.driver_ready)
        # xdotool's Ctrl can stay down after Ctrl+Q, and the next start would quit at once.
        self.run(["xdotool", "keyup", "q", "keyup", "Control_L", "keyup", "ctrl"])
        options = {"binary": self.binary, "args": ["--network", "testnet", "--datadir", str(self.data), "--theme", "light"]}
        value = self.call("POST", "/session", {"capabilities": {"alwaysMatch": {"webkitgtk:browserOptions": options}}}, 180)
        self.session = f"/session/{value['sessionId']}"
        self.call("POST", f"{self.session}/timeouts", {"script": 60000})

    def js(self, code, *args):
        return self.call("POST", f"{self.session}/execute/sync", {"script": code, "args": list(args)})

    @staticmethod
    def css(what):
        return what if re.search(r"[\[.#: >]", what) else f'[data-testid="{what}"]'

    def has(self, what):
        return self.js("const e=document.querySelector(arguments[0]);if(!e)return false;const r=e.getBoundingClientRect();"
                       "return r.width>1&&r.height>1&&!e.closest('[inert]')", self.css(what))

    def wait(self, what, seconds=30):
        until(f"{what} on the screen", seconds, lambda: self.has(what))

    def gone(self, what, seconds=30):
        until(f"{what} gone", seconds, lambda: not self.has(what))

    def text(self, what="body"):
        return self.js("return document.querySelector(arguments[0])?.innerText??''", what if what == "body" else self.css(what))

    def element(self, what):
        return self.call("POST", f"{self.session}/element", {"using": "css selector", "value": self.css(what)})[ELEMENT]

    def click(self, what, seconds=20):
        self.wait(what, seconds)
        # Buttons that send money arm themselves after a moment.
        until(f"{what} enabled", seconds, lambda: self.js(
            "const e=document.querySelector(arguments[0]);return e&&!e.disabled&&!e.hasAttribute('data-arming')"
            "&&e.getAttribute('aria-disabled')!='true'", self.css(what)))
        self.call("POST", f"{self.session}/element/{self.element(what)}/click")
        time.sleep(0.3)

    def click_text(self, scope, text):
        """The control in `scope` with exactly this text, by a mark: its own test id may repeat. The text can be a word of a
        recovery phrase, so no message has it."""
        until(f"the control of {scope} with the wanted text", 15, lambda: self.js(
            "document.querySelectorAll('[data-qa]').forEach(e=>e.removeAttribute('data-qa'));"
            "const e=[...document.querySelectorAll(arguments[0])].find(e=>e.innerText.trim()==arguments[1]&&!e.disabled);"
            "if(!e)return false;e.setAttribute('data-qa','1');return true", scope, text))
        self.click("[data-qa]")

    def type(self, what, text, check=True):
        self.wait(what)
        # A field in a dialog or on the lock screen takes no focus until that has opened.
        until(f"{what} to take the focus", 20, lambda: self.js(
            "const e=document.querySelector(arguments[0]);if(!e||e.disabled)return false;e.focus();"
            "return document.activeElement===e", self.css(what)))
        self.call("POST", f"{self.session}/element/{self.element(what)}/value", {"text": text})
        length = self.js("return document.querySelector(arguments[0])?.value?.length", self.css(what))
        if check and length is not None and length != len(text):
            raise Failed(f"{what} took {length} of {len(text)} characters")

    # --- the process
    def pid(self):
        for entry in pathlib.Path("/proc").iterdir():
            if entry.name.isdigit():
                try:
                    if (entry / "comm").read_text().strip() == "dashpay-desktop" \
                            and f"DISPLAY={self.env['DISPLAY']}\0" in (entry / "environ").read_text() \
                            and (entry / "stat").read_text().rsplit(")", 1)[1].split()[0] != "Z":
                        return int(entry.name)
                except OSError:
                    continue
        return None

    def webkit_coredumps(self):
        """Returns WebKit helper coredumps already recorded by systemd-coredump."""
        if not shutil.which("coredumpctl"):
            raise Failed("coredumpctl is required for the AppImage quit check")
        result = self.run(["coredumpctl", "--no-pager", "--no-legend", "--json=short", "list"])
        if result.returncode != 0:
            if "no coredumps found" in result.stderr.lower():
                return set()
            raise Failed(f"coredumpctl failed: {result.stderr.strip()[-300:]}")
        try:
            payload = json.loads(result.stdout or "[]")
        except json.JSONDecodeError as error:
            raise Failed(f"coredumpctl returned invalid JSON: {error}") from None
        records = payload if isinstance(payload, list) else [payload]
        dumps = set()
        for record in records:
            if not isinstance(record, dict):
                continue
            executable = os.path.basename(str(record.get("exe", "")))
            if executable in {"WebKitWebProcess", "WebKitNetworkProcess"}:
                dumps.add((executable, record.get("pid"), record.get("time")))
        return dumps

    def assert_no_new_webkit_coredumps(self, before):
        deadline = time.monotonic() + 5
        while True:
            new = self.webkit_coredumps() - before
            if new:
                raise Failed(f"new WebKit helper coredump after AppImage quit: {sorted(new)!r}")
            if time.monotonic() >= deadline:
                return
            time.sleep(0.2)

    def quit(self, seconds=90):
        """Ctrl+Q, as a user does it. Returns how long the process took to end."""
        if not self.pid():
            raise Failed("the app was not running any more")
        begin = time.monotonic()
        webkit_dumps_before = self.webkit_coredumps() if self.appimage else set()
        said = os.path.getsize(self.log.name)
        self.run(["xdotool", "search", "--onlyvisible", "--name", "DashPay Desktop", "windowfocus", "--sync", "key", "--delay",
                  "60", "ctrl+q"], timeout=20)
        self.run(["xdotool", "keyup", "q", "keyup", "Control_L", "keyup", "ctrl"])
        until("the app to end after Ctrl+Q", seconds, lambda: not self.pid())
        with open(self.log.name, "rb") as log:
            log.seek(said)
            crash = re.search(rb"[^\n]*(panicked at|Segmentation fault|SIGSEGV|SIGABRT)[^\n]*", log.read())
        if crash:
            raise Failed(f"the app crashed after Ctrl+Q: {crash.group(0).decode(errors='replace')[:300]}")
        elapsed = time.monotonic() - begin
        if self.appimage:
            self.assert_no_new_webkit_coredumps(webkit_dumps_before)
        self.session = None
        return elapsed

    def shot(self, step):
        self.shots += 1
        self.run(["import", "-window", "root", str(self.out / f"{self.name}-{self.shots:02}-{step}.png")])


def age(version):
    """1.0.1-rc.2 as (1, 0, 1, 2), and 1.0.1 after all of its candidates."""
    numbers, _, candidate = version.partition("-rc.")
    return (*map(int, numbers.split(".")), int(candidate) if candidate else float("inf"))


class Flow:
    def __init__(self, args):
        self.args, self.out, self.results = args, args.out, {}
        self.fixture = json.loads((HERE.parent / "rc-smoke" / "testnet-restore.json").read_text())

    def step(self, name, needs, app, body, shot=True, secret=False):
        """Runs `body` unless a step it needs did not pass. What it returns is the step's detail. While a step is `secret`, a
        recovery phrase can be on the screen: its failure leaves no picture, and only a text of ours."""
        if self.args.only and not re.fullmatch(self.args.only, name):
            return
        missing = [n for n in needs if self.results.get(n, ("",))[0] != "PASS"]
        begin = time.monotonic()
        if missing:
            result, detail = "SKIP", f"needs {', '.join(missing)}"
        else:
            try:
                result, detail = "PASS", body() or ""
            except Exception as error:  # noqa: BLE001 - every kind of failure is a failed step
                result, detail = "FAIL", f"{type(error).__name__}: {error}" if not isinstance(error, Failed) else str(error)
                if secret and not isinstance(error, TimedOut):
                    detail = f"{type(error).__name__}, while a recovery phrase could be on the screen"
            if shot and app() and (result == "PASS" or not secret):
                app().shot(name)
        detail = re.sub(r"\s+", " ", detail).replace("|", "/")
        for word in (self.fixture["phrase"], PASS):
            detail = detail.replace(word, "…")
        self.results[name] = (result, round(time.monotonic() - begin), detail)
        print(f"{result} {name} ({self.results[name][1]} s) {detail}", flush=True)
        with open(self.out / "steps.tsv", "a", encoding="utf-8") as table:
            table.write(f"{name}\t{result}\t{self.results[name][1]}\t{detail}\n")

    # --- steps both copies share
    def first_start(self, app):
        begin = time.monotonic()
        app.start()
        # A notice can come first; what is behind it is inert.
        until("the first screen", 90, lambda: app.has("pre-release-dismiss") or app.has("onboarding-create"))
        took = time.monotonic() - begin
        if app.has("pre-release-dismiss"):
            app.click("pre-release-dismiss")
        app.wait("onboarding-create", 60)
        return f"first screen after {took:.0f} s"

    def passphrase(self, app):
        app.wait("onboarding-passphrase-new", 60)
        app.type("onboarding-passphrase-new", PASS)
        app.type("onboarding-passphrase-repeat", PASS)
        app.click("onboarding-passphrase-submit")

    def create(self, app):
        app.click("onboarding-create")
        self.passphrase(app)
        app.wait("onboarding-phrase-words", 60)
        words = app.js("return [...document.querySelectorAll('[data-testid=\"onboarding-phrase-words\"] .phrase-word')]"
                       ".map(e=>e.textContent.trim())")
        app.click("onboarding-written-down")
        app.click("onboarding-phrase-continue")
        app.wait("onboarding-verifyPhrase")
        for label in app.js("return [...document.querySelectorAll('[data-testid=\"verify-slot\"] .verify-slot-label')]"
                            ".map(e=>e.textContent)"):
            app.click_text('[data-testid="verify-chip"]:not([disabled])', words[int(re.sub(r"\D", "", label)) - 1])
        app.wait("onboarding-done", 60)
        app.click("onboarding-open")
        app.wait("hero-amount", 60)
        return f"a new wallet of {len(words)} words, checked, and Home"

    def about(self, app, version=None):
        version = version or self.args.version
        app.click("sidebar-settings")
        app.click_text("[role=tab]", "About")
        app.wait("settings-about-version")
        shown = app.text("settings-about-version")
        if version not in shown.split():
            raise Failed(f"About shows {shown!r}, not {version}")
        return f"About shows {version}"

    def program(self):
        """A copy of the AppImage as a user keeps it: the update replaces the file."""
        copy = pathlib.Path(tempfile.mkdtemp(prefix="dw-program-")) / self.args.appimage.name
        shutil.copy(self.args.appimage, copy)
        copy.chmod(0o755)
        return copy

    def unlock(self, app):
        app.wait("lock-field", 60)
        app.type("lock-field", PASS)
        app.click("lock-submit")
        app.wait("hero-amount", 60)

    # --- the .deb
    def deb(self):
        app = None

        def install():
            done = subprocess.run(["sudo", "apt-get", "install", "-y", "-qq", str(self.args.deb)], capture_output=True, text=True, check=False)
            if done.returncode:
                raise Failed(done.stderr[-400:])
            version = subprocess.check_output(["dpkg-query", "-W", "-f=${Version}", "dashpay-desktop"], text=True)
            return f"package version {version}"

        def start():
            nonlocal app
            app = App("deb", 1, "/usr/bin/dashpay-desktop", self.out)
            return self.first_start(app)

        def lock():
            app.click("toolbar-lock")
            app.wait("lock-field")
            if app.has("hero-amount"):
                raise Failed("the balance shows on the lock screen")
            app.type("lock-field", "not the passphrase")
            app.click("lock-submit")
            app.wait("lock-error")
            app.type("lock-field", "\ue009a\ue009\ue003", check=False)  # Ctrl+A, Backspace
            self.unlock(app)
            return "a wrong passphrase is refused, the right one opens Home"

        def updates():
            app.wait("settings-updates")
            if not app.has("settings-updates-unavailable-packageManager"):
                raise Failed(f"a .deb should say that it was installed from a package: {app.text('settings-updates')!r}")
            return "says that new versions come as a new package"

        def leave():
            return f"ended {app.quit():.1f} s after Ctrl+Q"

        def remove():
            subprocess.run(["sudo", "apt-get", "remove", "-y", "-qq", "dashpay-desktop"], capture_output=True, check=True)
            if shutil.which("dashpay-desktop"):
                raise Failed("the program is still there")
            if not (app.data / "testnet").exists():
                raise Failed("the wallet's folder is gone")
            return "the program is gone, the wallet's folder stays"

        self.step("deb-install", [], lambda: None, install)
        self.step("deb-first-start", ["deb-install"], lambda: app, start)
        self.step("deb-create", ["deb-first-start"], lambda: app, lambda: self.create(app), secret=True)
        self.step("deb-lock", ["deb-create"], lambda: app, lock)
        self.step("deb-about", ["deb-create"], lambda: app, lambda: self.about(app))
        self.step("deb-updates", ["deb-about"], lambda: app, updates)
        self.step("deb-quit", ["deb-first-start"], lambda: app, leave, shot=False)
        self.step("deb-remove", ["deb-quit", "deb-create"], lambda: app, remove, shot=False)

    # --- the AppImage
    def appimage(self):
        app = None
        address = txid = ""

        def start():
            nonlocal app
            app = App("appimage", 2, str(self.program()), self.out)
            return self.first_start(app)

        def restore():
            app.click("onboarding-restore")
            app.type("restore-input", self.fixture["phrase"])
            app.wait("restore-valid", 20)
            app.click("restore-advanced")
            app.js("document.querySelector('[data-testid=\"restore-scan-height\"]').click()")
            app.type("restore-height", str(self.fixture["scanHeight"]))
            app.click("restore-finish")
            self.passphrase(app)
            app.wait("onboarding-done", 60)
            app.click("onboarding-open")
            app.wait("hero-amount", 60)
            return f"the fixture's phrase from height {self.fixture['scanHeight']}, and Home"

        def balance():
            return app.js("return document.querySelector('[data-testid=\"hero-amount\"] .amount')?.title||''")

        def sync():
            begin = time.monotonic()
            until("a synced wallet with a balance", self.args.sync_seconds, lambda: re.search(r"[1-9]", balance())
                  and re.search(r"up to date|synced", app.text("status-state"), re.I), every=2)
            return f"{balance()} after {time.monotonic() - begin:.0f} s"

        def receive():
            nonlocal address
            app.click("sidebar-receive")
            app.wait("receive-address")
            address = re.sub(r"\s", "", app.text("receive-address"))
            if not re.fullmatch(r"y[1-9A-HJ-NP-Za-km-z]{33}", address):
                raise Failed(f"no testnet address: {address!r}")
            return f"testnet address {address}"

        def confirm(seconds):
            """Send in the window "Confirm payment", to its end. Returns the transaction ID it shows."""
            go = "pay-confirm-send" if app.has("pay-confirm-send") else "pay-confirm-accept"
            asked = app.has("pay-confirm-passphrase")
            if not asked:
                app.click(go, 60)
                until("the payment on its way, or the passphrase asked", seconds,
                      lambda: app.has("pay-result") or app.has("pay-confirm-passphrase"))
                asked = not app.has("pay-result")
            if asked:
                app.type("pay-confirm-passphrase", PASS)
                app.click(go, 60)
                app.wait("pay-result", seconds)
            until("the payment's result", seconds, lambda: not app.has("pay-sending"))
            result = app.text("pay-result")
            if "Payment sent" not in result:
                raise Failed(result[:300])
            sent = app.js("return document.querySelector('[data-testid=\"pay-result-txid\"] .identifier')?.title||''")
            if not re.fullmatch(r"[0-9a-f]{64}", sent):
                raise Failed(f"Payment sent, but with no transaction ID: {sent!r}")
            app.click("pay-result-close")
            return sent

        def send():
            nonlocal txid
            app.click("sidebar-pay")
            time.sleep(0.6)
            if app.has("pay-tabs-address"):
                app.click("pay-tabs-address")
            app.type("pay-address", address)
            app.type("pay-amount", "0.001")
            # Send pays from Shielded first where there is some (#3120); this step tests the Dash wallet's payment.
            app.click("pay-from-core")
            until("the Dash wallet chosen under From", 20, lambda: app.js(
                "return document.querySelector('[data-testid=\"pay-from-core\"] input')?.checked===true"))
            app.click("pay-continue", 120)
            app.wait("pay-confirm", 60)
            txid = confirm(120)
            return f"0.001 tDASH to the wallet's own address {address}: Payment sent"

        def activity():
            """This run's own payment, by its transaction ID: the fixture has payments of other runs today too."""
            row = f'[data-txid="{txid}"]'
            app.click("sidebar-activity")
            until(f"the payment {txid} in Activity", 60, lambda: app.has(row), every=1)
            said = " ".join(app.text(row).split())
            if "Sent to yourself" not in said:
                raise Failed(f"Activity lists the payment {txid} as {said!r}")
            return f"lists this run's payment {txid}: {said}"

        def send_shielded():
            """As a user who leaves From alone: Send picks Shielded, which moves to the Dash wallet and pays from there."""
            if age(self.args.version) < age("1.0.3-rc.2"):
                return "this version doesn't pick Shielded by itself: nothing sent"
            app.click("sidebar-pay")
            time.sleep(0.6)
            if app.has("pay-tabs-address"):
                app.click("pay-tabs-address")
            app.type("pay-address", address)
            app.type("pay-amount", "0.001")
            # What Shielded holds, read off its tile: "0.19 of 0.49 tDASH" while a part of it waits, or "0.49 tDASH".
            # It grows while Shielded is still read, so too little is said only after a while.
            held = ""

            def enough():
                nonlocal held
                held = app.text("pay-from-shielded-balance").strip()
                return re.match(r"\d[\d.]* ", held) and float(held.split()[0]) >= 0.005

            try:
                until("enough Shielded balance", 300, enough)
            except TimedOut:
                raise Failed(f"too little Shielded balance in the test wallet after 300 s: {held or 'none shown'}; nothing sent") from None
            app.click("pay-continue", 120)
            until("a confirmation", 60, lambda: app.has("pay-route-confirm") or app.has("pay-confirm"))
            if not app.has("pay-route-confirm"):
                # Shielded can refuse to pay the address directly, for example with too many notes. It then pays through this window.
                paid_from = app.js("return [...document.querySelectorAll('[data-testid^=\"pay-confirm-from-\"]')].map(e=>e.innerText.trim())")
                if paid_from != ["Shielded balance"]:
                    raise Failed(f"Send offered {' and '.join(paid_from) or 'the Dash wallet'}, not Shielded, which holds {held}; nothing sent")
                begin = time.monotonic()
                sent = confirm(900)
                return (f"0.001 tDASH from Shielded balance to the wallet's own address, through the Dash wallet's window: "
                        f"{sent} sent after {time.monotonic() - begin:.0f} s; Shielded held {held}")
            source = app.text("pay-route-confirm-from").strip()
            if source != "Shielded balance":
                raise Failed(f"the confirmation says From {source!r}; nothing sent")
            fee = app.text("pay-route-fee").strip()
            begin = time.monotonic()
            app.click("pay-route-go", 60)

            def state():
                return app.js("return document.querySelector('[data-testid=\"pay-route-progress\"]')?.dataset.state||''")

            def said():
                return next((app.text(w).strip() for w in ("pay-route-refused", "pay-route-progress") if app.has(w)), "nothing on the screen")

            until("the payment on its way, or the passphrase asked", 60,
                  lambda: state() or app.has("grant-sheet-field") or app.has("pay-route-refused"))
            if app.has("grant-sheet-field"):
                app.type("grant-sheet-field", PASS)
                app.click("grant-sheet-submit")
            shown = []

            def over():
                now = " / ".join(said().split("\n"))
                if not shown or shown[-1] != now:
                    shown.append(now)
                    print(f"  after {time.monotonic() - begin:.0f} s the app shows: {now}", flush=True)
                # A stopped payment may still go on by itself; not one marked failed, or whose second move was refused.
                return (state() == "sent" or app.has("pay-route-refused") or "The payment was not sent." in now
                        or app.has('[data-testid="pay-route-progress"].result-failed'))

            try:
                until("the payment's result", 900, over, every=2)
            except TimedOut as e:
                raise Failed(f"{e}; the app says: {said()[:300]}") from None
            if state() != "sent":
                raise Failed(said()[:300])
            took = time.monotonic() - begin
            app.click("pay-route-done")
            app.gone("pay-route-progress")
            return f"0.001 tDASH from Shielded balance to the wallet's own address, fee {fee}: sent after {took:.0f} s; Shielded held {held}"

        def updates():
            self.about(app)
            if "-rc." in self.args.version:
                self.candidates_on(app)  # a candidate has no other feed
            app.click("settings-updates-check", 30)
            until("an answer of the update check", 60, lambda: re.search(r"is up to date\.|is available\.|update server|No update information",
                                                                         app.text("settings-updates")))
            answer = app.text("settings-updates")
            if "No update information" in answer:
                if self.args.no_feed and "-rc." not in self.args.version:
                    return "says that nothing is published, and there is no stable update to find"
                raise Failed(answer)
            if "update server" in answer:
                raise Failed(answer)
            found = re.search(r"DashPay Desktop (\S+) is available", answer)
            if found and age(found.group(1)) <= age(self.args.version):
                raise Failed(f"{self.args.version} is offered {found.group(1)}, which is not newer")
            return f"finds {found.group(1)}" if found else "says that it is up to date"

        def again():
            took = app.quit()
            app.start()
            self.unlock(app)
            return f"ended {took:.1f} s after Ctrl+Q, and the passphrase opens the wallet again"

        def leave():
            locked = app.has("hero-amount")
            if locked:
                app.click("toolbar-lock")
                app.wait("lock-field")
            took = app.quit()
            return f"{'locked and ' if locked else ''}ended {took:.1f} s after Ctrl+Q"

        self.step("appimage-first-start", [], lambda: app, start)
        self.step("appimage-restore", ["appimage-first-start"], lambda: app, restore, secret=True)
        self.step("appimage-sync", ["appimage-restore"], lambda: app, sync)
        self.step("appimage-receive", ["appimage-restore"], lambda: app, receive)
        self.step("appimage-send", ["appimage-sync", "appimage-receive"], lambda: app, send)
        self.step("appimage-activity", ["appimage-send"], lambda: app, activity)
        self.step("appimage-updates", ["appimage-restore"], lambda: app, updates)
        self.step("appimage-send-shielded", ["appimage-sync", "appimage-receive"], lambda: app, send_shielded)
        self.step("appimage-restart", ["appimage-restore"], lambda: app, again)
        self.step("appimage-quit", ["appimage-first-start"], lambda: app, leave, shot=False)

    # --- the update of an older AppImage
    def update(self):
        app = None
        new = self.args.update_to

        def start():
            nonlocal app
            app = App("update", 3, str(self.program()), self.out)
            return self.first_start(app)

        def offer():
            self.about(app)
            if self.args.candidates:
                self.candidates_on(app)
            # Latest can take a moment to reach every server of GitHub's.
            until(f"the offer of {new}", 300, lambda: self.checked(app, new), every=10)
            return f"{self.args.version} is offered {new}"

        def install():
            app.click("settings-updates-install", 30)
            until("the download and installation", 900, lambda: app.has("settings-updates-restart")
                  or re.search(r"could(n't| not) |did not pass|on offer changed", app.text("settings-updates")), every=1)
            if not app.has("settings-updates-restart"):
                raise Failed(app.text("settings-updates"))
            if self.args.update_file and pathlib.Path(app.binary).read_bytes() != self.args.update_file.read_bytes():
                raise Failed("the installed file is not the published one")
            return "installed exactly the published file" if self.args.update_file else "installed"

        def restart():
            old = app.pid()
            try:
                app.click("settings-updates-restart")
            except (Failed, OSError):
                pass  # the app ends before the driver has its answer
            fresh = until("the app to come back by itself", 90, lambda: app.pid() not in (None, old) and app.pid())
            time.sleep(5)
            if app.pid() != fresh:
                raise Failed("the app did not stay open after the restart")
            # The one that came back is not the driver's: quit it, and start it again to look inside.
            app.quit()
            app.start()
            self.unlock(app)
            return f"restarted by itself; {self.about(app, new)}, and the passphrase opens the wallet of {self.args.version}"

        def leave():
            return f"ended {app.quit():.1f} s after Ctrl+Q"

        self.step("update-first-start", [], lambda: app, start)
        self.step("update-create", ["update-first-start"], lambda: app, lambda: self.create(app), secret=True)
        self.step("update-offer", ["update-create"], lambda: app, offer)
        self.step("update-install", ["update-offer"], lambda: app, install)
        self.step("update-restart", ["update-install"], lambda: app, restart)
        self.step("update-quit", ["update-restart"], lambda: app, leave, shot=False)

    @staticmethod
    def candidates_on(app):
        app.js("const e=document.querySelector('[data-testid=\"settings-updates-candidates\"]');"
               "if(e.getAttribute('aria-checked')!='true'&&!e.checked)e.click()")
        time.sleep(1)

    @staticmethod
    def checked(app, new):
        app.click("settings-updates-check", 60)
        until("an answer of the update check", 60, lambda: re.search(r"is up to date\.|is available\.|update server|No update",
                                                                     app.text("settings-updates")))
        return f"DashPay Desktop {new} is available" in app.text("settings-updates")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--deb", type=pathlib.Path)
    parser.add_argument("--appimage", type=pathlib.Path, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--only", default="", help="regex of step names to run, their prerequisites included")
    parser.add_argument("--update-to", default="")
    parser.add_argument("--update-file", type=pathlib.Path)
    parser.add_argument("--candidates", action="store_true")
    parser.add_argument("--no-feed", action="store_true", help="there is no stable update to find (ci/github/stable-feed.sh)")
    parser.add_argument("--sync-seconds", type=int, default=1200)
    args = parser.parse_args()
    os.umask(0o077)  # the app refuses a data folder that others can read
    if not args.update_to and not args.deb:
        parser.error("--deb is required, unless --update-to is given")
    args.appimage, args.out = args.appimage.resolve(), args.out.resolve()
    args.deb = args.deb and args.deb.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    flow = Flow(args)
    if args.update_to:
        flow.update()
    else:
        flow.deb()
        flow.appimage()
    lines = ["| Step | Result | Seconds | Detail |", "|---|---|---|---|"]
    lines += [f"| {name} | {result} | {seconds} | {detail} |" for name, (result, seconds, detail) in flow.results.items()]
    (args.out / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    sys.exit(0 if flow.results and all(r[0] == "PASS" for r in flow.results.values()) else 1)


if __name__ == "__main__":
    main()
