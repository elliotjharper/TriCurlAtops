"""Builds the program for other people, and writes a zip and its SHA-256 to target/dist.

Run it from the root of the repository.
It stops with an error when the program would contain a path from this computer or needs a DLL that Windows does not have.
"""

import ctypes
import hashlib
import os
import pathlib
import re
import subprocess
import sys
import tomllib
import zipfile

ROOT = pathlib.Path.cwd()
DIST = ROOT / "target" / "dist"
HOME = pathlib.Path.home()
CARGO = pathlib.Path(os.environ.get("CARGO_HOME", HOME / ".cargo"))


def short(path):
    """The 8.3 form of a path, which some build scripts hand to the C compiler."""
    buffer = ctypes.create_unicode_buffer(1024)
    ctypes.windll.kernel32.GetShortPathNameW(str(path), buffer, 1024)
    return buffer.value or str(path)


def build():
    folders = {str(HOME): "home", str(CARGO): "cargo", str(ROOT): "tricurlatops"}
    # These flags replace the ones in .cargo/config.toml, so the C runtime has to be asked for again.
    # The last matching prefix wins, so the home folder comes first.
    flags = ["-Ctarget-feature=+crt-static"] + [f"--remap-path-prefix={path}={name}" for path, name in folders.items()]
    trim = " ".join(f"/d1trimfile:{form}\\" for path in (CARGO, ROOT) for form in dict.fromkeys((str(path), short(path))))
    env = os.environ | {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags), "CFLAGS": trim, "CXXFLAGS": trim}
    subprocess.run(["cargo", "build", "--release", "--locked", "--target-dir", str(DIST / "build")], check=True, env=env)
    return DIST / "build" / "release" / "tricurlatops.exe"


def check(program):
    data = program.read_bytes()
    private = {str(HOME), short(HOME), str(ROOT)}
    for path in private:
        for form in {path, path.replace("\\", "/")}:
            for encoding in ("utf8", "utf-16-le"):
                found = len(re.findall(re.escape(form.encode(encoding)), data, re.I))
                if found:
                    sys.exit(f"The program contains {form} {found} times.")
    if re.search(rb"(vcruntime|msvcp)\d+[_0-9]*\.dll", data, re.I):
        sys.exit("The program needs the Visual C++ runtime.")


def main():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf8"))["package"]["version"]
    program = build()
    check(program)
    subprocess.run([sys.executable, "tools/licences.py"], check=True)
    out = DIST / f"TriCurlAtops-{version}-windows-x64.zip"
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as files:
        files.write(program, "tricurlatops.exe")
        files.write("LICENSE", "LICENSE.txt")
        files.write("target/THIRD-PARTY-LICENCES.txt", "THIRD-PARTY-LICENCES.txt")
    digest = hashlib.sha256(out.read_bytes()).hexdigest()
    out.with_suffix(".zip.sha256").write_text(f"{digest}  {out.name}\n", "utf8", newline="\n")
    print(f"{out}\n{out.stat().st_size:,} bytes\nSHA-256 {digest}")


main()
