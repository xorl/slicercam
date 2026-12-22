#!/usr/bin/env python3
"""Writes THIRD_PARTY_NOTICES.txt: every third-party component that ships inside SlicerCam, with its
license and the license text it comes with. (Adapted from MakerMon's generator.)

    python scripts/third-party-notices.py

Run it after changing dependencies (Cargo.lock) or the bundled ffmpeg.

- Rust: the crates compiled into the app for the platforms we release (macOS arm64, Windows x64), from
  `cargo metadata`. Build scripts, dev-dependencies and proc-macros (compile-time only) aren't in the app,
  so they're left out. License texts are read from each crate's own source package.
- FFmpeg: the bundled executable (scripts/ffmpeg.env), with scripts/licenses/LGPL-2.1.txt.
- Fonts: the ones in assets/fonts that SlicerCam builds in (FONTS below), with their license files.
- Credits for work SlicerCam builds on without bundling it: scripts/licenses/credits.txt (edit by hand).

    python scripts/third-party-notices.py --check

--check writes nothing (with --allow-stale, an out-of-date file is only a warning). It fails (exit 1) if the file is out of date, if a component's license isn't on the
ALLOWED list (licenses an MIT OR Apache-2.0 program can ship statically linked), or if a license text is missing. CI runs it.

A crate offering a choice (MIT OR Apache-2.0) is listed under the first license here it offers, in the
order of PREFER below. Identical license texts are printed once, with every component that uses them.
"""

import glob
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "THIRD_PARTY_NOTICES.txt")
TARGETS = ["aarch64-apple-darwin", "x86_64-pc-windows-msvc"]
PREFER = ["MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "ISC", "Zlib", "Unlicense", "Unicode-3.0", "BSL-1.0", "MPL-2.0", "LGPL-2.1-or-later"]
# Licenses whose code may be compiled into SlicerCam (MIT OR Apache-2.0, statically linked). No GPL or LGPL:
# ffmpeg, the one LGPL component, runs as a separate program. A new dependency under anything else fails
# --check: decide whether it's acceptable before adding it here.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib", "Unlicense", "CC0-1.0",
    "Unicode-3.0", "Unicode-DFS-2016", "BSL-1.0", "MPL-2.0", "MPL-2.0+", "OFL-1.1", "Ubuntu-font-1.0", "bzip2-1.0.6",
}
LICENSE_NAME = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$", re.I)
CARGO = os.environ.get("CARGO", "cargo")
WIDTH = 78


# Fonts built into the app: label, license, source, license file.
FONTS = [
    ("Saira 1.101 (Regular, SemiBold)", "OFL-1.1", "https://github.com/Omnibus-Type/Saira", "assets/fonts/OFL.txt"),
]


def run(cmd, cwd=ROOT):
    return subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read()
    # A git symlink (SolidCraft's crates link to ../../LICENSE) checked out on Windows without symlink support is
    # a small file holding the target path: follow it, so the output matches Linux and macOS.
    target = os.path.normpath(os.path.join(os.path.dirname(path), text.strip()))
    if len(text) < 256 and "\n" not in text.strip() and text.strip() and os.path.isfile(target):
        return read(target)
    return text.replace("\r\n", "\n").strip("\n") + "\n"


def allowed(expr):
    """Whether an SPDX expression can be satisfied with ALLOWED licenses: any option of an OR, every part of
    an AND. Exceptions (WITH LLVM-exception) only add permissions, so the base license decides."""
    tokens = re.findall(r"\(|\)|[^\s()/]+", (expr or "").replace("/", " OR "))
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def factor():
        nonlocal pos
        tok = peek()
        if tok is None or tok in ("AND", "OR", "WITH", ")"):
            return False
        pos += 1
        if tok == "(":
            ok = either()
            if peek() != ")":
                return False
            pos += 1
        else:
            ok = tok in ALLOWED
        if peek() == "WITH":
            pos += 2
        return ok

    def both():
        nonlocal pos
        ok = factor()
        while peek() == "AND":
            pos += 1
            ok = factor() and ok
        return ok

    def either():
        nonlocal pos
        ok = both()
        while peek() == "OR":
            pos += 1
            ok = both() or ok
        return ok

    ok = bool(tokens) and either()
    return ok and pos == len(tokens)


# ---------- Rust ----------

def rust_packages():
    """Crates linked into the app for any release target: {id: package}."""
    keep = {}
    for target in TARGETS:
        meta = json.loads(run([CARGO, "metadata", "--format-version", "1", "--locked", "--filter-platform", target]))
        pkgs = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        root = meta["resolve"]["root"]
        todo, seen = [root], {root}
        while todo:
            for dep in nodes[todo.pop()]["deps"]:
                if not any(k["kind"] is None for k in dep["dep_kinds"]) or dep["pkg"] in seen:
                    continue  # build-dependency or dev-dependency only
                p = pkgs[dep["pkg"]]
                libs = [t for t in p["targets"] if not set(t["kind"]) & {"test", "bench", "example", "bin", "custom-build"}]
                if libs and all("proc-macro" in t["kind"] for t in libs):
                    continue  # runs inside the compiler, not part of the app
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
        keep.update({i: pkgs[i] for i in seen if i != root})
    return keep.values()


def choose(expr):
    """The licenses that apply: one of an OR choice, all of an AND (or anything with parentheses)."""
    expr = (expr or "").strip()
    if not expr:
        return []
    if "AND" in expr or "(" in expr or "WITH" in expr:
        return [expr]
    options = [o.strip() for o in re.split(r"\s+OR\s+|/", expr)]
    return [min(options, key=lambda o: PREFER.index(o) if o in PREFER else len(PREFER))]


# Crates that compile C code of their own into the app, whose license their crate license doesn't cover:
# crate name -> that code's license files, inside the crate. hidapi builds the C HIDAPI library on macOS
# (BSD-style, one of the three licenses it offers).
BUNDLED_C = {"hidapi": ["etc/hidapi/LICENSE-bsd.txt"]}


def license_files(folder, wanted, declared_file=None):
    """The crate's license files for the chosen license (and NOTICE files, which Apache-2.0 requires kept)."""
    if declared_file:
        return [os.path.join(folder, declared_file)]
    names = sorted(n for n in os.listdir(folder) if LICENSE_NAME.match(n) and os.path.isfile(os.path.join(folder, n)))
    notices = [n for n in names if n.lower().startswith("notice")]
    names = [n for n in names if n not in notices]
    tags = {"MIT": ["mit"], "Apache-2.0": ["apache"], "BSD-3-Clause": ["bsd"], "BSD-2-Clause": ["bsd"], "Zlib": ["zlib"], "ISC": ["isc"], "Unlicense": ["unlicense"], "MPL-2.0": ["mpl"], "BSL-1.0": ["boost", "bsl"]}
    picked = names
    if len(names) > 1 and wanted in tags:
        match = [n for n in names if any(t in n.lower() for t in tags[wanted])]
        picked = match or [n for n in names if not any(t in n.lower() for ts in tags.values() for t in ts)] or names
    found = [os.path.join(folder, n) for n in picked + notices]
    if not found:
        # e.g. epaint_default_fonts keeps the licenses of the fonts it bundles next to them
        for sub in ("fonts", "licenses", "LICENSES"):
            d = os.path.join(folder, sub)
            if os.path.isdir(d):
                found += sorted(os.path.join(d, n) for n in os.listdir(d) if n.lower().endswith((".txt", ".md")))
    return found


# ---------- output ----------

def main(check=False, allow_stale=False):
    components = []  # [label, license used, source, [license texts], kind, declared license expression]
    fallback = {}  # SPDX id -> a standard text, for packages that ship none
    missing = []

    for p in sorted(rust_packages(), key=lambda p: (p["name"], p["version"])):
        folder = os.path.dirname(p["manifest_path"])
        lic = choose(p.get("license"))
        files = license_files(folder, lic[0] if lic else "", p.get("license_file"))
        texts = [read(f) for f in files]
        for extra in BUNDLED_C.get(p["name"], []):
            path = os.path.join(folder, *extra.split("/"))
            if os.path.isfile(path):
                texts.append(f"(The C library this crate builds into the app, under its BSD-style license:)\n\n" + read(path))
        if len(lic) == 1 and len(files) == 1:
            fallback.setdefault(lic[0], texts[0])
        components.append([f"{p['name']} {p['version']}", " / ".join(lic) or p.get("license") or "unknown", p.get("repository") or f"https://crates.io/crates/{p['name']}", texts, "Rust crate", p.get("license") or ""])

    crates = len(components)
    for label, lic, source, text in FONTS:
        components.append([label, lic, source, [read(os.path.join(ROOT, *text.split("/")))], "font", lic])

    for c in components:
        # a license choice the crate ships no file for (epaint_default_fonts has only its fonts' licenses)
        if c[3] and c[1].startswith("(MIT OR Apache-2.0) AND") and "MIT" in fallback and not any("Permission is hereby granted" in t or "Apache License" in t for t in c[3]):
            c[3] = [f"(For the MIT OR Apache-2.0 part, which has no license file in this package, the MIT text:)\n\n" + fallback["MIT"]] + c[3]
        if not c[3]:
            if c[1] in fallback:  # e.g. the cranelift and wasmtime crates other than the main ones ship no LICENSE
                c[3] = [f"(This package doesn't include a license file; the {c[1]} text it is licensed under:)\n\n" + fallback[c[1]]]
            else:
                missing.append(c[0])

    ffmpeg = dict(re.findall(r"^(\w+)=(.*)$", read(os.path.join(ROOT, "scripts", "ffmpeg.env")), re.M))
    lgpl = read(os.path.join(ROOT, "scripts", "licenses", "LGPL-2.1.txt"))
    credits = read(os.path.join(ROOT, "scripts", "licenses", "credits.txt"))

    # Group identical texts.
    groups = {}
    for c in components:
        key = "\n\n".join(c[3]) if c[3] else ""
        groups.setdefault(key, []).append(c)

    bar = "=" * WIDTH
    rule = "-" * WIDTH
    out = [
        "SlicerCam third-party notices",
        bar,
        "",
        "SlicerCam is licensed under the MIT License or the Apache License 2.0, at",
        "your option (LICENSE-MIT, LICENSE-APACHE). The installers also contain the",
        "third-party software listed below, each under its own license. Those",
        "licenses all allow it to be distributed as part of SlicerCam; where a",
        "component offers a choice of licenses, the one used here is named.",
        "",
        "Contents: 1. FFmpeg  2. Credits  3. Components ("
        f"{crates} Rust crates, {len(components) - crates} font{'s' if len(components) - crates != 1 else ''})  4. License texts",
        "",
        "Generated by scripts/third-party-notices.py from Cargo.lock.",
        "Report anything missing or wrong as a GitHub issue.",
        "",
        bar,
        "1. FFmpeg",
        bar,
        "",
        f"FFmpeg {ffmpeg.get('FFMPEG_VERSION', '?')}, https://ffmpeg.org/",
        "Copyright (c) 2000-2026 the FFmpeg developers.",
        "License: GNU Lesser General Public License v2.1 or later (LGPL-2.1-or-later).",
        "",
        "SlicerCam includes an unmodified FFmpeg executable (ffmpeg / ffmpeg.exe, next",
        "to the SlicerCam program) to decode camera streams. SlicerCam runs it as a",
        "separate program and does not link to it. It is built without GPL or",
        "non-free components, from the official source release:",
        f"  https://ffmpeg.org/releases/ffmpeg-{ffmpeg.get('FFMPEG_VERSION', '')}.tar.xz",
        f"  SHA-256 {ffmpeg.get('FFMPEG_SHA256', '')}",
        "The exact build options are in scripts/build-ffmpeg.sh in SlicerCam's source.",
        "You may replace the executable with your own build of FFmpeg.",
        "",
        rule,
        lgpl.rstrip("\n"),
        "",
        bar,
        "2. Credits (work SlicerCam builds on, not bundled code)",
        bar,
        "",
        credits.rstrip(chr(10)),
        "",
        bar,
        "3. Components",
        bar,
        "",
        "name version | license used | source | license text (section 4)",
        "",
    ]
    order = sorted(groups.items(), key=lambda g: (-len(g[1]), g[1][0][1], g[1][0][0]))
    number = {id(c): i + 1 for i, (_, cs) in enumerate(order) for c in cs}
    for c in sorted(components, key=lambda c: c[0].lower()):
        out.append(f"{c[0]} ({c[4]}) | {c[1]} | {c[2]} | [{number[id(c)]}]")
    out += ["", bar, "4. License texts", bar]
    for i, (text, cs) in enumerate(order, 1):
        out += ["", rule, f"[{i}] {cs[0][1]}, used by:"]
        names = ", ".join(c[0] for c in sorted(cs, key=lambda c: c[0].lower()))
        line = ""
        for word in names.split(" "):
            if len(line) + len(word) + 1 > WIDTH:
                out.append(line)
                line = word
            else:
                line = f"{line} {word}".strip()
        out += [line, rule, ""]
        out.append(text.rstrip("\n") if text else "(no license text found; see the source link)")
    out.append("")

    text = "\n".join(out)
    if not check:
        with open(OUT, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print(f"wrote {os.path.relpath(OUT, ROOT)}: {len(components)} components, {len(groups)} distinct license texts")
        if missing:
            print("no license text found for:", ", ".join(missing), file=sys.stderr)
        return 0
    problems = [f"{c[0]} ({c[4]}): license {c[5] or 'not declared'} is not on the allowed list" for c in components if not allowed(c[5])]
    problems += [f"{m}: no license text found" for m in missing]
    current = read(OUT) if os.path.exists(OUT) else ""
    if current.rstrip("\n") != text.rstrip("\n"):
        stale = "THIRD_PARTY_NOTICES.txt is out of date: run python scripts/third-party-notices.py and commit it"
        import difflib
        diff = list(difflib.unified_diff(current.splitlines(), text.splitlines(), "THIRD_PARTY_NOTICES.txt", "generated", n=1, lineterm=""))
        print("\n".join(diff[:60]), file=sys.stderr)
        if allow_stale:  # Dependabot can't regenerate it; the weekly deps workflow will
            print(f"::warning::{stale}" if os.environ.get("GITHUB_ACTIONS") else f"warning: {stale}", file=sys.stderr)
        else:
            problems.append(stale)
    for p in problems:
        print(f"::error::{p}" if os.environ.get("GITHUB_ACTIONS") else f"error: {p}", file=sys.stderr)
    if not problems:
        print(f"ok: {len(components)} components, all licenses allowed, notices up to date")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(check="--check" in sys.argv[1:], allow_stale="--allow-stale" in sys.argv[1:]))
