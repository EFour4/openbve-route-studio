"""Package a native release build, then verify the extracted application."""

import hashlib
import json
import platform
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path


def mac_bundle(stage, binary, version):
    bundle = stage / "openBVE Route Studio.app"
    contents = bundle / "Contents"
    executable = contents / "MacOS" / binary.name
    executable.parent.mkdir(parents=True)
    shutil.copyfile(binary, executable)
    executable.chmod(0o755)
    info = contents / "Info.plist"
    info.write_bytes(plistlib.dumps({
        "CFBundleName": bundle.stem,
        "CFBundleIdentifier": "io.github.efour4.openbve-route-studio",
        "CFBundleExecutable": binary.name,
        "CFBundlePackageType": "APPL",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
    }))
    subprocess.run(["plutil", "-lint", info], check=True)
    # Local ad hoc signature only. No Developer ID or notarization credentials.
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", bundle], check=True)
    return executable


def package(target, binary, version, output):
    stem = f"openBVE-Route-Studio-v{version}-{target}"
    output.mkdir(parents=True, exist_ok=True)
    archive = output / (stem + (".tar.gz" if sys.platform == "linux" else ".zip"))
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp) / stem
        stage.mkdir()
        for name in ("LICENSE-MIT", "LICENSE-APACHE"):
            shutil.copyfile(name, stage / name)
        # Keep current screenshots local. Point historical images and source
        # references to the matching tag rather than shipping old galleries.
        (stage / "docs").mkdir()
        for screenshot in Path("docs").glob("m5-*.png"):
            shutil.copyfile(screenshot, stage / screenshot)
        repo = "https://github.com/EFour4/openbve-route-studio"
        for name in ("README.md", "README.zh-Hant.md"):
            text = Path(name).read_text(encoding="utf-8")
            text = re.sub(r"\]\((docs/(?!m5-)|crates/|\.github/)",
                          rf"]({repo}/blob/v{version}/\1", text)
            (stage / name).write_text(text, encoding="utf-8")
        if sys.platform == "darwin":
            executable = mac_bundle(stage, binary, version)
        else:
            executable = stage / binary.name
            shutil.copy(binary, executable)

        check = Path(temp) / "extracted"
        check.mkdir()
        if sys.platform == "darwin":
            subprocess.run(["ditto", "-c", "-k", "--keepParent", stage, archive], check=True)
            subprocess.run(["ditto", "-x", "-k", archive, check], check=True)
            subprocess.run(["codesign", "--verify", "--strict", check / stem / "openBVE Route Studio.app"], check=True)
        elif sys.platform == "linux":
            subprocess.run(["tar", "-czf", archive, "-C", temp, stem], check=True)
            subprocess.run(["tar", "-xzf", archive, "-C", check], check=True)
        else:
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as packed:
                for file in sorted(stage.rglob("*")):
                    if file.is_file():
                        packed.write(file, file.relative_to(temp))
            with zipfile.ZipFile(archive) as packed:
                packed.extractall(check)

        installed = check / executable.relative_to(temp)
        help_text = subprocess.check_output([installed, "--help"], cwd=check, timeout=30)
        if b"USAGE:" not in help_text or b"--mcp" not in help_text:
            raise SystemExit("Unexpected bve-editor --help output")
        print(f"Verified {installed.name} --help on {target}")

    checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
    line = f"{checksum}  {archive.name}\n"
    archive.with_name(archive.name + ".sha256").write_bytes(line.encode("ascii"))
    print(line, end="")


def main(target):
    system = {"win32": "windows", "linux": "linux", "darwin": "macos"}[sys.platform]
    arch = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64"}[platform.machine().lower()]
    if target != f"{system}-{arch}":
        raise SystemExit(f"Expected {target}, running on {system}-{arch}")
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
    ]))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "bve-editor")
    binary = "bve-editor.exe" if sys.platform == "win32" else "bve-editor"
    package(target, Path(metadata["target_directory"]) / "release" / binary, version, Path("target/dist"))


if __name__ == "__main__":
    main(sys.argv[1])
