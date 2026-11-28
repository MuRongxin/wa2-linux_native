"""Synthetic-only tests (no network or game data). Run: python -B test_asset_packs.py"""
import contextlib
import io
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
import zipfile

import asset_packs as ap


class TestPacks(unittest.TestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.w = Path(self.tmp.name)
        self.orig = self.w / "original"
        self.orig.mkdir()
        self.pack = self.w / "Packs"
        self.sums = self.w / "SHA256SUMS"
        self.arc = self.orig / "data-v1.1.0.part001 (1).zip"
        with zipfile.ZipFile(self.arc, "w") as z:
            for tree in ap.TREES:
                z.writestr(f"data/{tree}/中文样本.txt", b"a" * 70)
            for t in ap.TIERS:
                ext = "tga" if t == "2x" else "webp"
                for stem in ("T0010", "t0010", "T0100", "t0100"):
                    z.writestr(f"data/bg_{t}/{stem}.{ext}", stem.encode())
        self.update_sum()

    def update_sum(self):
        self.sums.write_text(ap.digest(self.arc) + "  data-v1.1.0.part001.zip\n", encoding="utf-8")

    def build(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return ap.build(self.orig, self.sums, self.pack, 500)

    def test_editions_independent_round_trip_and_bounds(self):
        index = self.build()
        self.assertGreater(len(index["groups"]["common"]), 1)
        self.assertTrue(all(f.stat().st_size <= 500 for f in self.pack.glob("*.zip")))
        for t in ap.TIERS:
            edition = self.w / ("portable-" + t)
            ap.edition(self.pack, t, edition)
            self.assertEqual({f.name for f in edition.iterdir()},
                             set((self.pack / f"download-{t}.txt").read_text().splitlines()))
            self.assertTrue(all("-common." in f.name or f"-{t}." in f.name for f in edition.glob("*.zip")))
            out, raw = self.w / t, self.w / ("raw" + t)
            (out / "profile").mkdir(parents=True)
            (out / "profile" / "mine.sav").write_bytes(b"keep progress")
            ap.install(edition, t, out)
            ap.import_original(self.orig, self.sums, t, raw)
            for tree, group in ap.TREES.items():
                self.assertEqual((out / "data" / tree).exists(), group in ("common", t))
            compare = lambda d: {p.relative_to(d / "data").as_posix(): p.read_bytes()
                                 for p in (d / "data").rglob("*") if p.is_file()}
            self.assertEqual(compare(out), compare(raw))
            ext = "tga" if t == "2x" else "webp"
            for stem in ("0010", "0100"):
                for n, data in (("T" + stem, "T" + stem), ("t" + stem + "~lc", "t" + stem)):
                    self.assertEqual((out / "data" / ("bg_" + t) / f"{n}.{ext}").read_bytes(), data.encode())
            self.assertEqual((out / "profile" / "mine.sav").read_bytes(), b"keep progress")
            with self.assertRaisesRegex(ValueError, "already exists"):
                ap.install(edition, t, out)

    def test_checksum_before_use_and_no_partial_tree(self):
        index = self.build()
        f = self.pack / index["groups"]["8x"][-1]["file"]
        data = bytearray(f.read_bytes()); data[0] ^= 1; f.write_bytes(data)
        with self.assertRaisesRegex(ValueError, "SHA256 mismatch"):
            ap.install(self.pack, "8x", self.w / "app")
        self.assertFalse((self.w / "app/data").exists())
        with self.arc.open("ab") as out:
            out.write(b"tamper")
        with self.assertRaisesRegex(ValueError, "SHA256 mismatch"):
            ap.import_original(self.orig, self.sums, "4x", self.w / "app")
        self.assertFalse((self.w / "app/data").exists())

    def test_reject_unsafe_paths_and_index_file_names(self):
        for name in ("data/bg/../../outside", "data/font/NUL.txt", "data/bg/foo:bar",
                     "data/bg/..", "data/bg/C:\\outside", "profile/save/evil"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                ap.member(zipfile.ZipInfo(name), False)
        i = zipfile.ZipInfo("data/bg/safe"); i.external_attr = 0o120777 << 16
        with self.assertRaisesRegex(ValueError, "symlink"):
            ap.member(i, True)
        index = self.build()
        index["groups"]["common"][0]["file"] = "../outside.zip"
        (self.pack / ap.INDEX).write_text(ap.json.dumps(index))
        with self.assertRaisesRegex(ValueError, "invalid part name"):
            ap.install(self.pack, "2x", self.w / "app")

    def test_unknown_case_conflict_and_missing_part(self):
        with zipfile.ZipFile(self.arc, "a") as z:
            z.writestr("data/bg/TITLE.tga", "1")
            z.writestr("data/bg/title.tga", "2")
        self.update_sum()
        with self.assertRaisesRegex(ValueError, "case-colliding"):
            self.build()
        self.assertFalse(self.pack.exists())
        self.arc.unlink()
        with self.assertRaisesRegex(ValueError, "missing originals"):
            ap.trusted_parts(self.orig, self.sums)

    def test_explicit_size_limit(self):
        with self.assertRaisesRegex(ValueError, "larger than part limit"):
            with contextlib.redirect_stdout(io.StringIO()):
                ap.build(self.orig, self.sums, self.pack, 32)
        self.assertFalse(self.pack.exists())


if __name__ == "__main__":
    unittest.main()
