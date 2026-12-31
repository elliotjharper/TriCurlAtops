"""Writes the licences of everything inside the program to target/THIRD-PARTY-LICENCES.txt.

Run it from the root of the repository, after `cargo fetch`.
It stops with an error when a library has a licence that it cannot give the text of.
"""

import json
import pathlib
import re
import subprocess
import sys

TARGET = "x86_64-pc-windows-msvc"
OUT = pathlib.Path("target/THIRD-PARTY-LICENCES.txt")
TEXT = re.compile(r"(licen[cs]e|copying|notice|copyright|unlicense)", re.I)

# Sources in other languages, and fonts, that a library carries in its own folders.
INSIDE = {
    "aws-lc-sys": ["aws-lc/LICENSE", "aws-lc/third_party/fiat/LICENSE"],
    "epaint_default_fonts": ["fonts/*.txt"],
    "tracing-core": ["src/spin/LICENSE"],
    "zstd-sys": ["zstd/LICENSE"],
}
# Libraries published without their licence file, and one that carries the same text.
SAME_TEXT = {"alloc-stdlib": "alloc-no-stdlib", "clipboard-win": "error-code"}

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*command):
    return subprocess.run(command, check=True, capture_output=True).stdout.decode("utf8")


def folder(package):
    return pathlib.Path(package["manifest_path"]).parent


def read(path):
    return path.read_bytes().decode("utf8", "replace").replace("\r\n", "\n").strip()


def own_texts(package):
    files = sorted(f for f in folder(package).iterdir() if TEXT.match(f.name))
    files = [g for f in files for g in (sorted(f.iterdir()) if f.is_dir() else [f])]
    choice = package["license"] or ""
    mit = [f for f in files if "mit" in f.name.lower()]
    # Where there is a choice of licences, MIT is the one taken.
    if "MIT" in choice and " AND " not in choice and mit:
        files = mit + [f for f in files if "notice" in f.name.lower()]
    for pattern in INSIDE.get(package["name"], []):
        found = sorted(folder(package).glob(pattern))
        if not found:
            sys.exit(f"{package['name']} no longer has {pattern}.")
        files += found
    return [read(f) for f in files]


def main():
    tree = run("cargo", "tree", "--locked", "-e", "normal", "--target", TARGET, "--prefix", "none", "--format", "{p}")
    used = {tuple(line.split(" (")[0].strip().split(" v", 1)) for line in tree.splitlines() if line.strip()}
    every = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET))["packages"]
    packages = [p for p in every if (p["name"], p["version"]) in used and p["source"]]
    by_name = {p["name"]: p for p in packages}
    apache = next(t for p in packages for t in own_texts({**p, "license": ""}) if re.match(r"\s*Apache License\s+Version 2\.0", t))

    groups = {}
    for package in packages:
        name, choice = package["name"], package["license"] or ""
        texts = own_texts(package)
        if name in SAME_TEXT:
            texts += own_texts(by_name[SAME_TEXT[name]])
        elif not texts or name == "epaint_default_fonts":
            if "MIT" in choice:
                people = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in package["authors"]) or f"the {name} authors"
                texts.append(f"MIT License\n\nCopyright (c) {people}\n\n{MIT}")
            elif choice == "Apache-2.0":
                texts.append(apache)
            else:
                sys.exit(f"{name} is under {choice} and has no licence file.")
        for text in texts:
            groups.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(f"{name} {package['version']}")

    rust = f"MIT License\n\nCopyright (c) The Rust Project contributors\n\n{MIT}"
    groups["rust"] = (rust, ["The Rust standard library"])
    parts = ["TriCurlAtops contains the software and fonts below. Each licence is followed by its full text."]
    for text, names in sorted(groups.values(), key=lambda g: g[1][0].lower()):
        parts.append("=" * 80 + "\n" + "\n".join(sorted(set(names))) + "\n" + "-" * 80 + "\n\n" + text)
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text("\n\n".join(parts) + "\n", encoding="utf8", newline="\n")
    print(f"{OUT}: {len(packages)} libraries, {len(groups)} licence texts")


main()
