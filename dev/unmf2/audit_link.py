"""Offline audit of the normal app graphs. No alternate manifests or services."""
from pathlib import Path
import re
import subprocess
import tomllib

projects = Path(__file__).resolve().parents[3]
digest = "3e932c66692b7b3c21d61023db10113d0b2702fcc0da44fb268f2b124d2cb2c5"
expected = {
    "un-motion-frame": [
        "2.0.0",
        "46c6c5fda929caf18e9e31751aabf5bdee5f94de99af48c33beabc222e902307"
    ],
    "un-link-session": [
        "0.1.0",
        "ac876bb4df4bf6763bf66dd5e03a42bd3170b2fffb542cd6b972618063c96f43"
    ],
    "un-motion-frame-zenoh": [
        "2.0.0",
        "36462d56d03e297ed825bd2fe8f47f635fb08fb93076545f13687c663bec9d09"
    ],
    "un-motion-frame-link": [
        "0.1.0",
        "eff395de88cf88f197d465f1b243ea8902f459596f6618ff6549d1c53ec8db08"
    ]
}
targets = [
    ("un-avatar", "un-avatar", "una-link", "un-avatar-render-wgpu"),
    ("un-motion", "un-motion", "unm-link", "un-motion-capturer"),
    ("un-connect", "un-connect", "unc-link", "virtual-avatar-connect"),
    ("un-virtual-eye-tracker/apps/native", "unvet-native", "unvet-link", "unvet-native"),
    ("un-virtual-eye-tracker", "unvet-desktop", "unvet-link", "unvet-input-unmf-z"),
]


def audit(repo, app, adapter, engine):
    cwd = projects / repo
    packages = tomllib.loads((cwd / "Cargo.lock").read_text(encoding="utf8"))["package"]
    for p in packages:
        if p["name"] == "zenoh" or p["name"].startswith("zenoh-"):
            raise ValueError((repo, p["name"]))
    link, = [p for p in packages if p["name"] == "un-link"]
    if link.get("checksum") != digest or link["version"] != "1.0.1":
        raise ValueError((repo, "unexpected UNLink package"))
    cmd = ["cargo", "tree", "--locked", "--offline", "-e", "normal", "--prefix", "none",
           "--format", "{p}", "-p", engine]
    if app != engine:
        cmd.extend(["-p", app])
    lines = subprocess.check_output(cmd, cwd=cwd, encoding="utf8").splitlines()
    names = {line.split()[0] for line in lines if line.strip()}
    root = projects / repo.split("/")[0]
    for line in lines:
        local = re.search(r" \(([^)]+)\)", line)
        if local:
            path = Path(local[1])
            if path.is_absolute() and not path.resolve().is_relative_to(root.resolve()):
                raise ValueError((repo, "external path dependency", path))
    for name, (version, checksum) in expected.items():
        chosen = [pkg for pkg in packages if pkg["name"] == name and pkg["version"] == version]
        if len(chosen) != 1 or chosen[0].get("source") != "registry+https://github.com/rust-lang/crates.io-index" or chosen[0].get("checksum") != checksum:
            raise ValueError((repo, "unexpected registry package", name))
        if not any(line.split()[:2] == [name,"v" + version] for line in lines):
            raise ValueError((repo, "expected dependency absent", name))
    missing = {"un-link", "un-link-session", "un-motion-frame-link", adapter} - names
    if missing:
        raise ValueError((app, engine, missing))
    print(f"{repo}: {engine} -> {adapter}, UNLink 1.0.1 verified")


if __name__ == "__main__":
    for target in targets:
        audit(*target)
