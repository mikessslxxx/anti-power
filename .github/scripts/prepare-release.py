"""Keep the installer names stable and publish each updater signature in latest.json"""

import json
import os
import shutil
from pathlib import Path

tag = os.environ["RELEASE_TAG"]
base = f"https://github.com/{os.environ['GITHUB_REPOSITORY']}/releases/download/{tag}"
output = Path("release-files")
output.mkdir(exist_ok=True)
platforms = {}


def prepare(name, pattern, suffix, *targets):
    (source,) = (Path("artifacts") / name).rglob(pattern)
    filename = name + suffix
    shutil.copyfile(source, output / filename)
    if targets:
        signature = Path(f"{source}.sig").read_text().strip()
        if not signature:
            raise ValueError(f"Missing signature for {filename}")
        for target in targets:
            platforms[target] = {"url": f"{base}/{filename}", "signature": signature}


prepare("anti-power-windows", "*-setup.exe", ".exe", "windows-x86_64")
prepare("anti-power-linux", "*.AppImage", ".AppImage", "linux-x86_64")
prepare("anti-power-macos-universal", "*.dmg", ".dmg")
prepare("anti-power-macos-universal", "*.app.tar.gz", ".app.tar.gz", "darwin-aarch64", "darwin-x86_64")
manifest = {"version": tag.removeprefix("v"), "platforms": platforms}
(output / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n")
