"""Drive the real unpacked wallet UI in a throwaway Chromium profile using DevTools."""
import base64
from contextlib import ExitStack, contextmanager
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
from urllib.parse import quote
from urllib.request import Request, urlopen

from websockets.sync.client import connect


def until(read, label, seconds=40):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = read()
        if value:
            return value
        time.sleep(0.2)
    raise TimeoutError(f"Timed out waiting for {label}")


def extension_id(directory, manifest):
    identity = base64.b64decode(manifest["key"]) if "key" in manifest else os.fsencode(directory)
    return "".join(chr(97 + int(c, 16)) for c in hashlib.sha256(identity).hexdigest()[:32])


class Page:
    def __init__(self, websocket):
        self.socket = websocket

    def command(self, method, **params):
        self.socket.send(json.dumps({"id": 1, "method": method, "params": params}))
        while True:
            message = json.loads(self.socket.recv(timeout=45))
            if message.get("id") == 1:
                if "error" in message:
                    raise RuntimeError(message["error"])
                return message["result"]

    def js(self, expression):
        result = self.command("Runtime.evaluate", expression=expression, returnByValue=True,
                              awaitPromise=True, userGesture=True)
        if "exceptionDetails" in result:
            raise RuntimeError(result["exceptionDetails"].get("exception", {}).get("description",
                                                                                   "browser error"))
        return result["result"].get("value")

    @staticmethod
    def element(selector):
        return "document.querySelector(" + json.dumps(selector) + ")"

    def visible(self, selector):
        return self.js(f"!!{self.element(selector)}?.getClientRects().length")

    def click(self, selector):
        ref = self.element(selector)
        until(lambda: self.js(f"!!{ref}?.getClientRects().length && !{ref}.disabled"), selector)
        self.js(f"{ref}.click()")

    def fill(self, selector, value):
        ref = self.element(selector)
        self.js(f'{ref}.value={json.dumps(value)};{ref}.dispatchEvent(new Event("input",{{bubbles:true}}))')

    def text(self, selector):
        return self.js(f"{self.element(selector)}?.textContent?.trim()")

    def expect(self, selector, value):
        until(lambda: self.text(selector) == value, selector)

    def file(self, selector, path):
        document = self.command("DOM.getDocument")["root"]["nodeId"]
        field = self.command("DOM.querySelector", nodeId=document, selector=selector)["nodeId"]
        self.command("DOM.setFileInputFiles", nodeId=field, files=[str(path)])

    def arm_receipts(self):
        # Read-only observer. The UI handles the actual review, signing and submission.
        self.js("""window.auditPending = {};
          chrome.storage.onChanged.addListener(changes => {
            for (const [key, change] of Object.entries(changes)) {
              if (key.startsWith('pending:') && change.newValue?.extrinsic)
                window.auditPending[key] = change.newValue;
            }
          })""")

    def profile(self):
        return self.js("""(async () => {
          const {activeAccount} = await chrome.storage.local.get('activeAccount');
          if (!activeAccount) return null;
          const key = 'account:'+activeAccount, p = (await chrome.storage.local.get(key))[key];
          return {account:p.account,address:p.address,linked:p.bittensorAddress || null,
                  scheme:p.vault?.scheme || 'ml-dsa-65'};
        })()""")

    def new_entry(self, operation):
        if self.visible("#account-open"):
            self.click("#account-open")
            self.click(f'[data-account="{operation}"]')
        else:
            self.click("#" + operation + "-open")

    def connect_node(self, chain):
        self.click("#net-open")
        self.fill("#endpoint", chain.endpoint)
        self.fill("#genesis", chain.genesis)
        self.click("#connect")
        self.expect("#pinned", chain.genesis)
        self.click('nav [data-view="wallet"]')

    def backup(self, folder, password, scheme):
        self.new_entry("create" if scheme == "ml-dsa-65" else "bittensor")
        if scheme == "ml-dsa-65":
            self.fill("#new-password", password)
            self.fill("#new-confirm", password)
            self.click("#create-form button")
        else:
            # Public Substrate development phrase. Unique derivation path for this run.
            self.fill("#sr-phrase", "bottom drive obey lake curtain smoke basket hold race lonely fit walk")
            self.fill("#sr-path", "//" + folder.name)
            self.fill("#sr-password", password)
            self.fill("#sr-confirm", password)
            self.click("#bittensor-form button")
        profile = until(lambda: (p if (p := self.profile()) and p["scheme"] == scheme else None), scheme)
        self.click("#account-open")
        self.click("#backup")
        filename = folder / ("silt-wallet-" + profile["account"][:8] + ".json")
        until(filename.exists, "encrypted backup download")
        self.click('#accounts [data-view="wallet"]')
        return profile, filename

    def restore(self, path, password, expected):
        self.new_entry("import")
        self.file("#wallet-file", path)
        self.fill("#import-password", password)
        self.click("#import-form button")
        until(lambda: self.profile() == expected, "restored public identity")
        self.expect("#full-address", expected["address"])
        self.expect("#linked-address", expected["linked"] or "")
        self.click("#fork-receive")
        self.expect("#fork-receive-address", expected["address"])
        self.js("document.querySelector('#fork-receive-address').closest('dialog').close()")


@contextmanager
def browser_pages(binary, folder, extensions):
    manifest_paths = [directory / "manifest.json" for directory in extensions]
    manifests = [json.loads(path.read_text()) for path in manifest_paths]
    ids = [extension_id(directory, manifest) for directory, manifest in zip(extensions, manifests)]
    assert len(set(ids)) == len(ids), "fork and existing wallet have the same extension ID"
    profile = folder / "profile"
    paths = ",".join(map(str, extensions))
    process = subprocess.Popen([str(binary), "--headless=new", "--disable-background-networking",
        "--disable-component-update", "--disable-sync", "--no-first-run", "--no-default-browser-check",
        "--disable-gpu", "--disable-extensions-except=" + paths, "--load-extension=" + paths,
        "--remote-debugging-address=127.0.0.1", "--remote-debugging-port=0",
        "--user-data-dir=" + str(profile), "about:blank"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        active = profile / "DevToolsActivePort"
        until(active.exists, "disposable browser startup")
        endpoint = "http://127.0.0.1:" + active.read_text().splitlines()[0]
        pages = []
        with ExitStack() as stack:
            for identity, manifest in zip(ids, manifests):
                url = f"chrome-extension://{identity}/{manifest['action']['default_popup']}"
                req = Request(endpoint + "/json/new?" + quote(url, safe=":/"), method="PUT")
                with urlopen(req, timeout=5) as tab:
                    target = json.load(tab)
                ws = stack.enter_context(connect(target["webSocketDebuggerUrl"], max_size=16*1024*1024))
                page = Page(ws)
                page.command("Browser.setDownloadBehavior", behavior="allow", downloadPath=str(folder))
                page.command("Emulation.setDeviceMetricsOverride", width=1240, height=850, deviceScaleFactor=1,
                             mobile=False)
                until(lambda: page.js('document.readyState==="complete" && !!document.querySelector("#connect")'),
                      "extension loaded")
                page.click("#expand-wallet")
                def full_page():
                    with urlopen(endpoint + "/json/list", timeout=5) as response:
                        for tab in json.load(response):
                            if tab["url"].startswith(f"chrome-extension://{identity}/") and "display=full" in tab["url"]:
                                return tab
                    return None
                target = until(full_page, "expanded browser tab")
                if "Talisman" in manifest["name"]:
                    assert "/dashboard.html?" in target["url"]
                ws = stack.enter_context(connect(target["webSocketDebuggerUrl"], max_size=16*1024*1024))
                page = Page(ws)
                page.command("Emulation.setDeviceMetricsOverride", width=1240, height=850,
                             deviceScaleFactor=1, mobile=False)
                until(lambda: page.js('document.documentElement.classList.contains("expanded")'),
                      "expanded wallet initialized")
                pages.append(page)
            yield pages
    finally:
        process.terminate()
        try:
            process.wait(timeout=12)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
