"""Exercise the built popup and dashboard in an isolated Chromium profile."""
import argparse
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "substrate/localnet"))
from wallet_fork_browser import Page, browser_pages, until
from websockets.sync.client import connect


def scan(page, library):
    # Scan the rendered canvas with an independent decoder, without passing it the expected string.
    frame = page.js("""(() => {
      const c = document.querySelector('#fork-receive-qr');
      const pixels = c.getContext('2d').getImageData(0,0,c.width,c.height).data;
      const grey = Uint8Array.from({length:c.width*c.height}, (_,i) => pixels[i*4]);
      return {width:c.width,height:c.height,data:btoa(Array.from(grey,x=>String.fromCharCode(x)).join(''))};
    })()""")
    decoder = """const z=require(process.argv[1]), frame=JSON.parse(require('node:fs').readFileSync(0));
    const image=new z.RGBLuminanceSource(Uint8ClampedArray.from(Buffer.from(frame.data,'base64')),frame.width,frame.height);
    const canvas=new z.BinaryBitmap(new z.HybridBinarizer(image));
    // The input is a rendered, axis-aligned QR; this mode skips camera perspective detection.
    const hints=new Map([[z.DecodeHintType.PURE_BARCODE,true]]);
    process.stdout.write(new z.QRCodeReader().decode(canvas,hints).getText());"""
    return subprocess.check_output(["node", "-e", decoder, str(library.resolve())],
                                   input=json.dumps(frame), text=True)


def verify(args):
    with tempfile.TemporaryDirectory(prefix="silt-wallet-views-") as tmp:
        folder = Path(tmp)
        with browser_pages(args.chromium, folder, [args.extension.resolve()]) as (dashboard,):
            endpoint = "http://127.0.0.1:" + (folder/"profile/DevToolsActivePort").read_text().splitlines()[0]
            with urlopen(endpoint + "/json/list", timeout=5) as response:
                tabs = json.load(response)
            # browser_pages previously opened the dashboard by pressing Expand on this popup.
            target = next(t for t in tabs if t["url"].endswith("/popup.html"))
            with connect(target["webSocketDebuggerUrl"], max_size=16*1024*1024) as socket:
                popup = Page(socket)
                popup.command("Emulation.setDeviceMetricsOverride", width=392, height=600,
                              deviceScaleFactor=1, mobile=False)
                popup.click("#fork-more")
                popup.click("#fork-navigation .drawer-links button:last-child")
                assert popup.visible("#network-form")
                assert not popup.visible("#fork-navigation")
                popup.click("nav [data-view=wallet]")

                password = secrets.token_urlsafe(24)
                dashboard.new_entry("create")
                dashboard.fill("#new-password", password)
                dashboard.fill("#new-confirm", password)
                dashboard.click("#create-form button")
                pq = until(dashboard.profile, "new account")
                assert pq["scheme"] == "ml-dsa-65" and pq["linked"] is None
                dashboard.expect("#full-address", pq["address"])
                dashboard.new_entry("bittensor")
                dashboard.fill("#sr-phrase", "bottom drive obey lake curtain smoke basket hold race lonely fit walk")
                dashboard.fill("#sr-path", "//" + secrets.token_hex(12))
                dashboard.fill("#sr-password", password)
                dashboard.fill("#sr-confirm", password)
                dashboard.click("#bittensor-form button")
                linked = until(lambda: (p if (p := dashboard.profile()) and p["linked"] else None), "linked account")
                assert linked["scheme"] == "sr25519" and linked["linked"] != linked["address"]
                popup.expect("#full-address", linked["address"])
                popup.click("#fork-receive")
                popup.expect("#fork-receive-address", linked["address"])
                if args.zxing:
                    assert scan(popup, args.zxing) == linked["address"]
                dashboard.click('#fork-sidebar button[title="' + pq["address"] + '"]')
                popup.expect("#full-address", pq["address"])
                until(lambda: not popup.visible("#fork-receive-sheet"), "old receiving address dismissed")
                dashboard.new_entry("watch")
                dashboard.fill("#watch-address", secrets.token_hex(32))
                dashboard.click("#watch-form button")
                until(lambda: dashboard.visible('#fork-sidebar [aria-label="Watched accounts"] button'),
                      "watch account listed")
                assert dashboard.js('document.querySelectorAll(\'#fork-sidebar [aria-label="Signing accounts"] button\').length') == 2
                assert dashboard.js('document.querySelectorAll("#fork-sidebar button[aria-pressed=true]").length') == 1
                assert not popup.js('document.documentElement.scrollWidth>innerWidth')
                popup.click("#fork-more")
                popup.click("#fork-navigation .drawer-links button:first-child")
                assert popup.visible("#fork-accounts")
                return {
                    "popup_and_full_page": True, "popup_width": 392, "signing_accounts": 2,
                    "watch_accounts": 1, "default": pq["scheme"], "opt_in": linked["scheme"],
                    "receive_uses_silt_address": True, "independently_decoded_qr": bool(args.zxing),
                    "account_switch_dismissed_old_receive": True,
                }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chromium", type=Path, required=True)
    parser.add_argument("--extension", type=Path, default=ROOT / "dist/silt-talisman-wallet")
    parser.add_argument("--zxing", type=Path, help="optional local @zxing/library directory to scan the QR pixels")
    print(json.dumps(verify(parser.parse_args()), indent=2))
