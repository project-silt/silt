"""Ethernet ingress filters for the disposable localnet's shared bridge."""
import json
import subprocess
import sys


def query(*args):
    return json.loads(subprocess.check_output(args))


def rules(device):
    return query("tc", "-s", "-j", "filter", "show", "dev", device, "ingress")


def apply(mode, address, mac, sources):
    devices = [d for d in query("ip", "-j", "addr") if d.get("address") == mac
               and any(a.get("local") == address for a in d.get("addr_info", []))]
    if len(devices) != 1:
        raise ValueError("shared interface does not match the expected Docker endpoint")
    device = devices[0]["ifname"]
    if mode == "prepare":
        if any(q["kind"] == "clsact" for q in query("tc", "-j", "qdisc", "show", "dev", device)):
            raise ValueError("a classifier is already attached to the shared interface")
        subprocess.run(["tc", "qdisc", "add", "dev", device, "clsact"], check=True)
        return {"interfaceIndex": devices[0]["ifindex"]}
    filtered = []
    for source, source_mac in sources:
        pref = str(31100 + source)
        command = ["tc", "filter", mode, "dev", device, "ingress", "pref", pref, "protocol", "all", "u32"]
        if mode == "add":
            command += ["match", "ether", "src", source_mac, "action", "drop"]
        subprocess.run(command, check=True)
        filtered.append((source, int(pref)))
    active = rules(device)
    result = {}
    for source, pref in filtered:
        matches = [a for r in active if r["pref"] == pref
                   for a in r.get("options", {}).get("actions", [])
                   if a.get("control_action", {}).get("type") == "drop"]
        if mode == "add" and len(matches) != 1:
            raise ValueError("missing cross-partition drop filter")
        if mode == "del" and any(r["pref"] == pref for r in active):
            raise ValueError("cross-partition filter is still active")
        result[str(source)] = {"priority": pref, "active": bool(matches)}
    return {"interfaceIndex": devices[0]["ifindex"], "sources": result}


if __name__ == "__main__":
    mode, address, mac, sources = sys.argv[1:]
    if mode not in ("prepare", "add", "del"):
        raise ValueError("unexpected classifier operation")
    print(json.dumps(apply(mode, address, mac, json.loads(sources))))
