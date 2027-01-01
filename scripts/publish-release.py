"""Publish the installer that was just built, so every copy of YTMusic is offered it.

    python scripts/publish-release.py [--dry-run]

Before this: raise the version in src-tauri/tauri.conf.json and Cargo.toml, write
docs/releases/<version>.md (its first paragraph is what the app shows), run
`cargo tauri build` in src-tauri, and commit and push.

Signs the installer with ~/.ytmusic/updater.key (or YTMUSIC_UPDATER_KEY), checks
the signature against the key inside the app, then puts the installer and
latest.json on github.com/peltekovski/ytmusic-releases, where the app looks, and
tags the same version in the source repository.
Needs `gh`, logged in, and the Tauri CLI.
"""
import datetime
import json
import os
import re
import subprocess
import sys
import tempfile

import verify_update

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = "peltekovski/ytmusic-releases"
SOURCE = "peltekovski/ytmusic"


def fail(message):
    sys.exit(f"publish-release: {message}")


def run(*args):
    r = subprocess.run(args, capture_output=True, text=True, encoding="utf-8", cwd=ROOT)
    if r.returncode:
        fail(f"`{' '.join(args[:4])}` failed with exit {r.returncode}:\n{(r.stderr or r.stdout).strip()}")
    return r.stdout.strip()


def read(*path):
    with open(os.path.join(ROOT, *path), encoding="utf-8") as f:
        return f.read()


def main():
    dry = "--dry-run" in sys.argv[1:]
    version = json.loads(read("src-tauri", "tauri.conf.json"))["version"]
    cargo = re.search(r'^version = "(.+)"', read("src-tauri", "Cargo.toml"), re.M).group(1)
    if cargo != version:
        fail(f"tauri.conf.json says {version} but Cargo.toml says {cargo}; make them the same")
    tag, name = f"v{version}", f"YTMusic_{version}_x64-setup.exe"
    notes_file = os.path.join(ROOT, "docs", "releases", f"{version}.md")
    if not os.path.exists(notes_file):
        fail(f"write the release notes first, at {notes_file}")
    installer = os.path.join(ROOT, "src-tauri", "target", "release", "bundle", "nsis", name)
    if not os.path.exists(installer):
        fail(f"there is no installer at {installer}; run `cargo tauri build` in src-tauri")
    key = os.environ.get("YTMUSIC_UPDATER_KEY") or os.path.join(os.path.expanduser("~"), ".ytmusic", "updater.key")
    if not os.path.exists(key):
        fail(f"the update key isn't at {key}; set YTMUSIC_UPDATER_KEY to where it is kept")
    if not dry:
        if run("git", "status", "--porcelain"):
            fail("there are uncommitted changes; the release should match a commit")
        if run("git", "rev-parse", "HEAD") != run("gh", "api", f"repos/{SOURCE}/commits/main", "--jq", ".sha"):
            fail("this commit isn't the newest on GitHub's main; push first, so that the source matches the release")
        # An installer older than a file it is made from lacks that file's changes.
        built = os.path.getmtime(installer)
        newer = [f for f in run("git", "ls-files", "src-tauri", "ui").splitlines() if os.path.getmtime(os.path.join(ROOT, f)) > built]
        if newer:
            fail(f"{newer[0]} changed after the installer was built; build it again")

    run("cargo", "tauri", "signer", "sign", "-f", key, "-p", "", installer)
    with open(installer + ".sig", encoding="utf-8") as f:
        signature = f.read().strip()
    try:
        verify_update.verify(installer, signature)
    except ValueError as e:
        fail(f"installed copies would refuse this signature: {e}")

    latest = {
        "version": version,
        "notes": read("docs", "releases", f"{version}.md").strip(),
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": {"windows-x86_64": {"signature": signature, "url": f"https://github.com/{REPO}/releases/download/{tag}/{name}"}},
    }
    latest_file = os.path.join(tempfile.mkdtemp(prefix="ytmusic-"), "latest.json")
    with open(latest_file, "w", encoding="utf-8", newline="\n") as f:
        json.dump(latest, f, indent=2, ensure_ascii=False)
    if dry:
        print(f"dry run: {name} is signed and the signature is good; latest.json is at {latest_file}")
        return

    # A draft until both files are up, so no copy ever sees half a release.
    run("gh", "release", "create", tag, installer, latest_file, "--repo", REPO, "--draft", "--title", f"YTMusic {version}", "--notes-file", notes_file)
    stored = {a["name"]: a["size"] for a in json.loads(run("gh", "release", "view", tag, "--repo", REPO, "--json", "assets"))["assets"]}
    for path in (installer, latest_file):
        want, got = os.path.getsize(path), stored.get(os.path.basename(path))
        if want != got:
            fail(f"{os.path.basename(path)} is {want} bytes here but {got} on GitHub; delete the draft {tag} there and run this again")
    run("gh", "release", "edit", tag, "--repo", REPO, "--draft=false", "--latest")
    link = f"https://github.com/{REPO}/releases/tag/{tag}"
    notes = f"**Windows installer: [{name}]({link})**\n\nMac: build it from the source below, see [BUILDING.md](https://github.com/{SOURCE}/blob/{tag}/BUILDING.md).\n\n{latest['notes']}"
    run("gh", "release", "create", tag, "--repo", SOURCE, "--target", run("git", "rev-parse", "HEAD"), "--title", f"YTMusic {version}", "--notes", notes)
    print(f"published {link}\nsource at https://github.com/{SOURCE}/releases/tag/{tag}")


if __name__ == "__main__":
    main()
