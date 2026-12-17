"""Run Cargo with the DLSS 4.5 M preset requested through dlss_wgpu 4's NGX helper.
The SDK, Cargo registry and global driver settings remain unchanged.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def stage(sdk, overlay):
    inc = overlay / "include"
    inc.mkdir(parents=True, exist_ok=True)
    platform = "Windows_x86_64" if os.name == "nt" else "Linux_x86_64"
    libs = Path("lib") / platform
    if os.name == "nt":
        libs /= "x64"
    (overlay / libs).mkdir(parents=True, exist_ok=True)
    for lib in (sdk / libs).glob("*nvsdk_ngx*"):
        if lib.is_file():
            shutil.copy2(lib, overlay / libs)
    for name in ("nvsdk_ngx_helpers.h", "nvsdk_ngx_helpers_dlssd.h",
                 "nvsdk_ngx_helpers_vk.h", "nvsdk_ngx_helpers_dlssd_vk.h"):
        original = (sdk / "include" / name).resolve(strict=True)
        text = f'#include "{original.as_posix()}"\n'
        if name == "nvsdk_ngx_helpers_vk.h":
            text += (ROOT / "tools" / "preset_m.h").read_text(encoding="utf-8")
        path = inc / name
        if not path.exists() or path.read_text(encoding="utf-8") != text:
            path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    sdk = Path(os.environ["DLSS_SDK"]).resolve(strict=True)
    overlay = ROOT / "target" / "ngx-preset-m"
    stage(sdk, overlay)
    env = dict(os.environ, DLSS_SDK=str(overlay), BVE_DLSS_PRESET="M")
    # Bindgen tracks changes to this variable. Changing SDK roots alone would
    # otherwise reuse the previous static wrapper when switching builds.
    env["BINDGEN_EXTRA_CLANG_ARGS"] = env.get("BINDGEN_EXTRA_CLANG_ARGS", "") + " -DBVE_PRESET_M"
    raise SystemExit(subprocess.call(["cargo", *sys.argv[1:]], cwd=ROOT, env=env))
