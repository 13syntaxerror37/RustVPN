#!/usr/bin/env python3
"""Resolve stable upstream sources before the unprivileged build."""
import argparse
import json
from pathlib import Path
import re
import sys
from urllib.request import Request, urlopen

API = "https://api.github.com/repos/"
DEFAULTS = {
    "openvpn3": "4f3bdef73245d4ee9e8216c5d65baccc9568f6ef",
    "gotatun": "v0.11.0",
    "usque": "v4.2.1",
    "usque_rev": "6aa03fc97d12848dce34eedbd187fb1077b5d1ea",
}
TAGS = re.compile(r"v[0-9]+\.[0-9]+\.[0-9]+")
SHAS = re.compile(r"[a-f0-9]{40}")


def api(path):
    request = Request(API + path, headers={"Accept": "application/vnd.github+json"})
    with urlopen(request, timeout=10) as response:
        return json.loads(response.read(262145))


def validate(values):
    for name, pattern in (("openvpn3", SHAS), ("gotatun", TAGS), ("usque", TAGS), ("usque_rev", SHAS)):
        if not isinstance(values.get(name), str) or not pattern.fullmatch(values[name]):
            raise ValueError(f"Invalid upstream {name} version or revision")
    return values


def update(selected, values):
    if "openvpn3" in selected:
        values["openvpn3"] = api("OpenVPN/openvpn3/branches/released")["commit"]["sha"]
    if "gotatun" in selected:
        values["gotatun"] = api("mullvad/gotatun/releases/latest")["tag_name"]
    if "usque" in selected:
        repo = "Diniboy1123/usque"
        tag = api(repo + "/releases/latest")["tag_name"]
        if not TAGS.fullmatch(tag):
            raise ValueError("Unexpected usque release tag")
        ref = api(f"{repo}/git/refs/tags/{tag}")["object"]
        if ref["type"] == "tag" and SHAS.fullmatch(ref["sha"]):
            ref = api(f"{repo}/git/tags/{ref['sha']}")["object"]
        if ref["type"] != "commit":
            raise ValueError("The usque release tag did not resolve to a commit")
        values.update(usque=tag, usque_rev=ref["sha"])
    return validate(values)


def write_if_changed(path, value):
    if path.is_file() and path.read_text() == value:
        return
    tmp = path.with_suffix(".tmp")
    tmp.write_text(value)
    tmp.replace(path)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--update-engine", choices=("openvpn3", "gotatun", "usque"))
    parser.add_argument("--pinned", action="store_true", help="Reuse saved or bundled pins without a release check.")
    args = parser.parse_args()
    if args.pinned and args.update_engine:
        parser.error("Choose a pinned install or an engine update.")
    directory = Path("build")
    directory.mkdir(exist_ok=True)
    path = directory / "engines.json"
    current = validate(json.loads(path.read_text())) if path.is_file() else DEFAULTS.copy()
    if not args.pinned:
        try:
            current = update([args.update_engine] if args.update_engine else list(DEFAULTS)[:3], current.copy())
        except (OSError, ValueError, KeyError, TypeError) as error:
            if args.update_engine:
                parser.exit(1, f"Could not resolve the requested engine update: {error}\n")
            print(f"Engine release check unavailable ({error}). Using the saved or bundled versions.", file=sys.stderr)
    write_if_changed(path, json.dumps(current, indent=2, sort_keys=True) + "\n")
    write_if_changed(directory / "engines.cmake", "".join(
        f'set({name} "{current[key]}" CACHE STRING "Selected upstream engine" FORCE)\n'
        for name, key in (
            ("RUSTVPN_OPENVPN3_REV", "openvpn3"), ("RUSTVPN_GOTATUN_TAG", "gotatun"),
            ("RUSTVPN_USQUE_TAG", "usque"), ("RUSTVPN_USQUE_REV", "usque_rev"),
        )
    ))


if __name__ == "__main__":
    main()
