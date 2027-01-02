#!/usr/bin/env python3
"""Writes the list of parts made by others, with their licences, that each app shows under アカウント.
Run it after changing what the apps are built from: ./licenses/collect.py
For Android's own libraries it needs them to have been fetched once: cd android && ./gradlew assembleDebug"""
import json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
MIT = """MIT License

{who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""
# What the Android app takes from Google, JetBrains and Square. All of these are under Apache 2.0.
# Google Play services and Firebase's closed parts come under Google's own terms, which ask for no notice.
APACHE = ("androidx.", "com.google.android.datatransport", "com.google.dagger", "com.google.errorprone", "com.google.firebase", "com.google.guava",
          "com.google.j2objc", "com.google.zxing", "com.squareup.", "jakarta.inject", "javax.inject", "org.jetbrains", "org.jspecify")
OTHER = {"io.github.webrtc-sdk": "WebRTC", "com.google.android.gms": None, "com.google.android.libraries.identity.googleid": None}


def read(path):
    with open(path, encoding="utf-8", errors="replace") as file:
        return file.read().strip()


def crates(folder, targets):
    """What ends up in the library: not what only builds or tests it."""
    found = {}
    for target in targets:
        meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], cwd=os.path.join(ROOT, folder), check=True, capture_output=True).stdout)
        packages = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        waiting, seen = [meta["resolve"]["root"]], set()
        while waiting:
            node = waiting.pop()
            if node in seen:
                continue
            seen.add(node)
            waiting += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
        found.update({i: packages[i] for i in seen if packages[i]["source"]})
    return sorted(found.values(), key=lambda p: (p["name"], p["version"]))


def texts(package):
    """Where there is a choice, MIT: it is the shortest."""
    folder, kind = os.path.dirname(package["manifest_path"]), package["license"] or ""
    files = sorted(f for f in os.listdir(folder) if re.match(r"(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)", f, re.I) and os.path.isfile(os.path.join(folder, f)))
    if re.search(r" OR |/", kind) and " AND " not in kind and "MIT" in kind:
        files = [f for f in files if "MIT" in f.upper()] or files
    if files:
        return [read(os.path.join(folder, f)) for f in files]
    if "MPL-2.0" in kind:
        return [f"The source of these parts: {package['repository']}\n\n" + read(os.path.join(HERE, "texts/MPL-2.0.txt"))]
    if kind == "MIT" or " OR " in kind and "MIT" in kind:
        return [MIT.format(who="Copyright (c) " + (", ".join(re.sub(r"\s*<.*?>", "", a) for a in package["authors"]) or f"the authors of {package['name']}"))]
    if "Apache-2.0" in kind:
        return [read(os.path.join(HERE, "texts/Apache-2.0.txt"))]
    sys.exit(f"{package['name']} has no licence text, only: {kind}")


def android():
    """Groups of the libraries in the release build."""
    shown = subprocess.run(["./gradlew", "-q", ":app:dependencies", "--configuration", "releaseRuntimeClasspath"], cwd=os.path.join(ROOT, "android"), check=True, capture_output=True, text=True).stdout
    groups = sorted(set(re.findall(r"--- ([a-z][\w.-]+):[\w.-]+:", shown)))
    strange = [g for g in groups if not g.startswith(APACHE) and g not in OTHER and g not in KNOWN]
    if strange:
        sys.exit(f"look up the licences of these first: {strange}")
    return [g for g in groups if g.startswith(APACHE)]


# In the list of the build, but only notes for the compiler: nothing of them is in the app.
KNOWN = ("com.google.auto.value", "com.google.code.findbugs", "org.checkerframework")


def write(path, parts):
    kept = {}
    for name, text in parts:
        names, _ = kept.setdefault(" ".join(text.split()), ([], text))
        if name not in names:
            names.append(name)
    all = sorted(({"names": names, "text": text} for names, text in kept.values()), key=lambda p: p["names"][0].lower())
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as file:
        json.dump(all, file, ensure_ascii=False, indent=0)
        file.write("\n")
    print(os.path.relpath(path, ROOT), len(all), "texts", os.path.getsize(path) // 1024, "KB")


calls = [(f[:-4], read(os.path.join(HERE, "webrtc", f))) for f in sorted(os.listdir(os.path.join(HERE, "webrtc")))]
of = lambda packages: [(p["name"], t) for p in packages for t in texts(p)]
write(os.path.join(ROOT, "apple/Musubi/licenses.json"), calls + of(crates("vault", ["aarch64-apple-ios", "aarch64-apple-darwin"])))
write(os.path.join(ROOT, "android/app/src/main/assets/licenses.json"),
      calls + [("M PLUS Rounded 1c", read(os.path.join(HERE, "texts/OFL-1.1-rounded.txt")))] + [(g, read(os.path.join(HERE, "texts/Apache-2.0.txt"))) for g in android()] + of(crates("android/native", ["aarch64-linux-android"])))
