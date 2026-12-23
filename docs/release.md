# Making a release

| Download | For |
|---|---|
| `backdrift-<version>-windows-x64.msi` | installing, updating and removing |
| `backdrift-<version>-windows-x64-portable.zip` | running it from any folder |
| `SHA256SUMS.txt` | checking the two above |

The set-up follows [ReasonCraft](https://github.com/Extreme-Hunt/ReasonCraft): the same installer tools, names, `release` branch and draft.

## Steps

1. On `main`: set `version` in `Cargo.toml` and `web/Cargo.toml`, run `cargo check` to update `Cargo.lock`, and write the date in `CHANGELOG.md`. A version is three numbers, such as `0.2.0`: Windows Installer knows nothing else.
2. Merge `main` into the branch `release` and push it. The workflow builds the downloads, tries them on a clean PC, and makes a draft release `v<version>`. It does not touch a version that is published already.
3. Download the files of the draft and check what GitHub cannot:
   - the installer asks for no administrator, and its last page starts Backdrift;
   - updating a running copy keeps its settings, and a wallpaper plays afterwards;
   - `gh attestation verify <file> --repo Extreme-Hunt/backdrift` accepts both files.
4. Publish the draft. GitHub then makes the tag.

For a trial, start the workflow by hand on any branch. Pull requests that change the packaging run it too. The files then stay with the run.

## On your own PC

```
packaging/install-wix.ps1 -ToolPath C:\Tools\wix    # then put that folder on PATH
cargo install cargo-about --version 0.9.3 --locked --features cli
packaging/package.ps1                               # writes to target\package
```

It also needs `windres` on PATH. WiX stays at 5.0.2, because newer versions ask for a paid agreement in some cases.

`packaging/try.ps1` installs, updates and removes Backdrift for real, so use it only on a PC for testing.

## How the installer works

- It installs for the current user. Nothing can be chosen.
- Windows cannot replace programs that are running, and only Backdrift can put the Windows slideshow back. So before an update the installer runs `backdrift setup close`, and before removing it `backdrift setup remove`, which also takes away "Start with Windows".
- Never change `UpgradeCode` or the `Guid` in `packaging/backdrift.wxs`. Windows would no longer recognise older versions.
- Settings and wallpapers stay when Backdrift is removed.

The downloads are not signed, because that needs a paid certificate. They are for x64 only; Windows on ARM may run them, but nobody has tried.
