#!/usr/bin/env python3
"""Offline tools for common + one quality tier, using only the Python standard library."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import stat
import sys
import tempfile
import zipfile


TIERS = ("2x", "4x", "8x")
GROUPS = ("common", *TIERS)
COMMON = {"bg", "font", "script", "script_cn", "se", "voice", "bgm", "movie", "movie_2x"}
TREES = {d: "common" for d in COMMON}
TREES.update({p + "_" + t: t for t in TIERS for p in ("bg", "sprite", "bg_cn")})
CHUNK = 1024 * 1024
PART_LIMIT = 1900 * CHUNK
INDEX = "win-packs.json"
SOURCE = re.compile(r"(data-v[0-9]+(?:\.[0-9]+){2})\.part([0-9]{3})\.zip")
HEX = re.compile(r"[0-9a-f]{64}")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for data in iter(lambda: f.read(CHUNK), b""):
            h.update(data)
    return h.hexdigest()


def trusted_parts(folder, checksums):
    """Canonical release filenames may have browser '(1)' suffixes on disk."""
    expected = {}
    for line in checksums.read_text(encoding="utf-8-sig").splitlines():
        if not line.strip():
            continue
        h, name = line.split(maxsplit=1)
        name = name.lstrip("*")
        m = SOURCE.fullmatch(name)
        require(m and HEX.fullmatch(h.lower()), "invalid upstream SHA256SUMS row")
        require(name not in expected, "duplicate checksum for " + name)
        expected[name] = h.lower()
    require(expected, "upstream SHA256SUMS is empty")
    tags = {SOURCE.fullmatch(n)[1] for n in expected}
    nums = sorted(int(SOURCE.fullmatch(n)[2]) for n in expected)
    require(len(tags) == 1 and nums == list(range(1, len(nums) + 1)), "incomplete/inconsistent part sequence")
    local = {}
    for p in folder.iterdir():
        name = re.sub(r" \(\d+\)(?=\.zip$)", "", p.name)
        if name in expected:
            require(name not in local, "ambiguous (duplicate) download: " + name)
            local[name] = p
    require(expected.keys() == local.keys(), "missing originals: " + ", ".join(sorted(expected.keys() - local.keys())))
    return tags.pop(), [(local[n], expected[n]) for n in sorted(expected)]


def checked_parts(parts):
    for path, expected in parts:
        require(digest(path) == expected, "SHA256 mismatch: " + path.name)
        yield path


def member(info, convert):
    if info.is_dir():
        return None  # directory records are never extracted
    parts = info.orig_filename.split("/")
    require(len(parts) == 3 and parts[0] == "data" and parts[1] in TREES, "unexpected ZIP member: " + repr(info.orig_filename))
    _, tree, name = parts
    require(not info.flag_bits & 1 and not stat.S_ISLNK(info.external_attr >> 16), "encrypted file or symlink")
    for comp in parts:
        require(comp and not any(c in '<>:"/\\|?*' or ord(c) < 32 for c in comp)
                and not comp.endswith((".", " ")) and not PureWindowsPath(comp).is_reserved(),
                "unsafe Windows filename: " + repr(comp))
    # Upstream's resolver checks t0010~lc / t0100~lc for lowercase requests.
    if convert and tree in {"bg_" + t for t in TIERS} and name in {
            "t0010.tga", "t0100.tga", "t0010.webp", "t0100.webp"}:
        stem, ext = name.split(".")
        name = stem + "~lc." + ext
    return TREES[tree], "data/" + tree + "/" + name


def unique(seen, name):
    folded = name.casefold()
    require(folded not in seen, "duplicate or case-colliding file: " + name)
    seen.add(folded)


class Writer:
    """Bound final size incl. UTF-8 names, local headers, central directory, EOCD."""
    def __init__(self, folder, tag, group, limit):
        self.folder, self.tag, self.group, self.limit = folder, tag, group, limit
        self.z = None
        self.parts = []

    def write(self, name, size, stream):
        cost = size + 30 + 46 + 2 * len(name.encode("utf-8"))  # ZIP_STORED, seekable, no extra fields
        require(cost + 22 <= self.limit, "member larger than part limit: " + name)
        if self.z and (self.est + cost > self.limit or self.count >= 65000):
            self.finish()
        if not self.z:
            self.path = self.folder / f"{self.tag}-win-{self.group}.part{len(self.parts)+1:03d}.zip"
            self.z = zipfile.ZipFile(self.path, "x", compression=zipfile.ZIP_STORED, allowZip64=False)
            self.est, self.count, self.raw = 22, 0, 0
        info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
        info.create_system, info.external_attr, info.file_size = 3, 0o100644 << 16, size
        with self.z.open(info, "w") as dst:
            shutil.copyfileobj(stream, dst, CHUNK)
        self.est += cost
        self.count += 1
        self.raw += size

    def finish(self):
        if not self.z:
            return
        self.z.close()
        self.z = None
        size = self.path.stat().st_size
        require(size <= self.limit, "internal error: oversized output")
        self.parts.append(dict(file=self.path.name, sha256=digest(self.path), size=size,
                               unpacked=self.raw, files=self.count))
        print(f"Packed {self.path.name} ({size:,} bytes)", flush=True)


@contextlib.contextmanager
def fresh_tree(output):
    """Stage alongside destination; a failure never touches installed games/saves."""
    require(not output.exists() and not output.is_symlink(), f"destination already exists: {output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".wa2-stage-") as tmp:
        staging = Path(tmp) / output.name
        staging.mkdir()
        yield staging
        require(not output.exists() and not output.is_symlink(), "destination created during import")
        staging.rename(output)


def build(source, checksums, output, limit=PART_LIMIT):
    require(0 < limit < 2**31, "part size must be less than 2 GiB")
    tag, parts = trusted_parts(source, checksums)
    with fresh_tree(output) as stage:
        seen, trees = set(), set()
        writers = {g: Writer(stage, tag, g, limit) for g in GROUPS}
        try:
            for path in checked_parts(parts):
                with zipfile.ZipFile(path) as z:
                    for i in z.infolist():
                        item = member(i, True)
                        if not item:
                            continue
                        group, name = item
                        unique(seen, name)
                        trees.add(name.split("/")[1])
                        with z.open(i) as f:
                            writers[group].write(name, i.file_size, f)
            require(trees == TREES.keys(), "source release missing required asset trees")
            for w in writers.values():
                w.finish()
        finally:
            for w in writers.values():
                if w.z:
                    w.z.close()
        index = dict(format=1, upstream=tag, groups={g: writers[g].parts for g in GROUPS})
        (stage / INDEX).write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")
        for tier in TIERS:
            (stage / ("download-" + tier + ".txt")).write_text(
                "\n".join([INDEX] + [p["file"] for g in ("common", tier) for p in index["groups"][g]]) + "\n", encoding="utf-8")
    return index


def selection(source, tier):
    index = json.loads((source / INDEX).read_text(encoding="utf-8"))
    require(index.get("format") == 1 and tier in TIERS, "unsupported pack format/tier")
    tag = index.get("upstream", "")
    require(re.fullmatch(r"data-v\d+\.\d+\.\d+", tag), "invalid upstream version")
    result = []
    for g in ("common", tier):
        rows = index["groups"][g]
        require(isinstance(rows, list) and 0 < len(rows) <= 999, "invalid part list: " + g)
        for n, p in enumerate(rows, 1):
            require(p["file"] == f"{tag}-win-{g}.part{n:03d}.zip" and HEX.fullmatch(p["sha256"]),
                    "invalid part name or SHA256")
            require(0 < p["size"] < 2**31 and 0 < p["unpacked"] <= p["size"] and p["files"] > 0,
                    "invalid size/count in index")
            path = source / p["file"]
            require(path.stat().st_size == p["size"], "missing/truncated: " + str(path))
            result.append((g, path, p))
    return result


def _extract(data, archives, tier, original):
    trees, seen = set(), set()
    for path, group, expected in archives:
        count = total = 0
        with zipfile.ZipFile(path) as z:
            for i in z.infolist():
                item = member(i, original)
                if not item:
                    continue
                g, name = item
                if not original:
                    require(g == group and i.compress_type == zipfile.ZIP_STORED, "unexpected group/method in " + name)
                if g not in ("common", tier):
                    continue
                unique(seen, name)
                _, tree, filename = name.split("/")
                trees.add(tree)
                folder = data / tree
                folder.mkdir(exist_ok=True)
                with z.open(i) as f, (folder / filename).open("xb") as dest:
                    shutil.copyfileobj(f, dest, CHUNK)
                count += 1
                total += i.file_size
        if expected:
            require((count, total) == (expected["files"], expected["unpacked"]), "pack index metadata mismatch")
    require(trees == {d for d, g in TREES.items() if g in ("common", tier)}, "missing required asset trees")


def install(source, tier, output):
    rows = selection(source, tier)
    with fresh_tree(output / "data") as stage:
        free = shutil.disk_usage(stage).free
        require(sum(p["unpacked"] for g, path, p in rows) < free, "not enough disk space")
        def archives():
            for g, path, p in rows:
                require(digest(path) == p["sha256"], "SHA256 mismatch: " + str(path))
                yield path, g, p
        _extract(stage, archives(), tier, False)


def import_original(source, checksums, tier, output):
    _, parts = trusted_parts(source, checksums)
    with fresh_tree(output / "data") as stage:
        _extract(stage, ((p, None, None) for p in checked_parts(parts)), tier, True)


def edition(source, tier, output):
    """Convenience folder per tier, with NTFS hard links so common packs cost space once."""
    rows = selection(source, tier)
    with fresh_tree(output) as stage:
        shutil.copyfile(source / INDEX, stage / INDEX)
        for g, path, p in rows:
            require(digest(path) == p["sha256"], "SHA256 mismatch: " + str(path))
            os.link(path, stage / path.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest="cmd", required=True)
    for name in ("build", "install", "import", "edition"):
        p = subs.add_parser(name)
        p.add_argument("--source", type=Path, required=True)
        p.add_argument("--output", type=Path, required=True, help="new packs/edition directory or app directory without data/")
        if name in ("build", "import"):
            p.add_argument("--checksums", type=Path, required=True, help="trusted upstream SHA256SUMS")
        if name != "build":
            p.add_argument("--tier", choices=TIERS, required=True)
    args = parser.parse_args()
    try:
        if args.cmd == "build":
            build(args.source, args.checksums, args.output)
        elif args.cmd == "import":
            import_original(args.source, args.checksums, args.tier, args.output)
        elif args.cmd == "install":
            install(args.source, args.tier, args.output)
        else:
            edition(args.source, args.tier, args.output)
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile, zipfile.LargeZipFile) as exc:
        parser.exit(1, f"Asset preparation failed: {exc}\n")


if __name__ == "__main__":
    main()
