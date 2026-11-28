# Windows: download one image quality

The game data and the Windows runtime are separate. Release the runtime once.
For data, publish one **common** set and three optional **image** sets.
2x, 4x and 8x each work using **common + exactly one set**; they are not
cumulative. This repository contains tooling, not the assets or the releases.
Publishing asset files is a separate, maintainer-authorized action, not part of
the build or of opening a source PR.

## Playing, without Python

1. Extract the Windows runtime to a writable folder. Pick one quality from the
   **same data release** as the common parts. Use its `download-4x.txt`
   (or `download-2x.txt` / `download-8x.txt`) to identify which files to get.
   For example, for 4x get all `*-win-common.partNNN.zip` and all
   `*-win-4x.partNNN.zip`; ignore the 2x and 8x ZIPs.
2. Extract **every ZIP to the same runtime folder**. They are independent
   ZIPs, not pieces of one split ZIP. In Explorer's extraction dialog, set
   the destination explicitly: do not let it create one subfolder per ZIP.
   The result should be `WA2.exe` alongside `data/script/`, `data/bgm/`,
   `data/bg_4x/`, `data/bg_cn_4x/` and `data/sprite_4x/` (for example).
   The packer already handles the known case-only background filename twins.
3. Launch the Windows frontend and select the installed quality as needed.
   Downloaded ZIPs can be removed after verification; keep the actual data
   and your save/profile folder.

Common includes both movie directories (the remaster does not cover every
original variant), both script languages, audio, fonts from the data release,
and original color tables. Only background images, sprites and translated UI
art differ by tier. A text label or every movie need not be 8x even in an 8x
edition.

For a **verified** and atomic install rather than extracting in Explorer, get
the official `win-packs.json` as well and run the following from the checkout
with Python 3.9+. The EXE and user profile can exist, but `App/data` must
not exist. A failed check leaves existing files alone.

```powershell
python windows/packs/asset_packs.py install --source Downloads --tier 4x --output App
```

These scripts do **not** fetch anything or read account credentials. The
index's hashes check integrity, not publisher identity: keep the index and
runtime from trusted releases. To add another tier manually to an existing
installation of the **same** data release, extract only its image ZIPs. Do not
mix versions or point the installer at a previous data directory.

## Maintainer: make the downloadable parts locally

Use the upstream `data-v1.1.0` Release ZIPs and its trusted `SHA256SUMS`. This
is a local repack. Do not commit ZIPs or upload third-party assets without
permission. No writes to GitHub occur.

```powershell
python windows/packs/asset_packs.py build --source OriginalParts --checksums SHA256SUMS --output Packs
```

`Packs` must be new. The tool verifies all originals against SHA-256, checks
ZIP CRCs by reading all entries, rejects unknown trees, traversal and
unhandled case-fold collisions, and writes deterministic normal stored ZIPs
≤1900 MiB each. The hashes of the re-packed ZIPs are **different** from the
upstream files. Publish the single `win-packs.json`, the three
`download-*.txt` lists and the common/tier ZIPs together. The lists refer to
final asset filenames, not URLs. Player data, original folders outside the
data archives, credentials, runtime DLLs and development tools are never inputs
to pack creation.

Current data-v1.1.0: allow about 48 GiB **extra** to build all four sets (most
media are already compressed; storing them avoids time spent recompressing).
Common contributes about 9.68 GiB; the image tiers contribute about 9.52,
7.21 and 20.89 GiB respectively. Install size excluding runtime and profile
is common + the chosen tier. The 2x files are mostly TGA; 4x WebP can be
smaller on disk than 2x.

To stage three different folders for **local delivery**, without copying the
common files three times, use an NTFS volume supporting hard links. Source and
destination for these commands must be on the same volume.

```powershell
foreach ($t in "2x","4x","8x") {
    python windows/packs/asset_packs.py edition --source Packs --tier $t --output "Download-$t"
    if ($LASTEXITCODE) { break }
}
```

These folders each contain only the packs needed for that quality and its
manifest; treat the linked ZIPs as immutable. Attach the runtime separately.
On a filesystem without hard links use the per-tier download list to copy
the corresponding files instead.

Already have the original mixed 29 parts, and want to play without building
output ZIPs? Import them directly to a new data directory:

```powershell
python windows/packs/asset_packs.py import --source OriginalParts --checksums SHA256SUMS --tier 8x --output App
python -B windows/packs/test_asset_packs.py
```

For original downloads, filenames with browser suffixes such as
`data-v1.1.0.part022 (1).zip` are supported. Keep only one copy of each
numbered part in the source directory. Input archives, saves, and the
currently installed game are never overwritten.
