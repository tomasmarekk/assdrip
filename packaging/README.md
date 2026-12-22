# Windows release

The portable ZIP and per-user EXE installer contain the desktop, the precompiled Win64 editor plugin, a bundle manifest, the quick start and licenses. Extract the entire ZIP and run `assdrip.exe`, or run the setup wizard and launch AssDrip from Start. The editor must match the engine version, changelist and module build ID in `bundle.json`.

## Refresh the editor build

Use a Windows build machine with the supported Unreal Engine, its C++ toolchain and the desktop build prerequisites. Stage any changes under `unreal/AssDripEditor` first. From the repository root run

```powershell
./packaging/Build-Bundle.ps1 -Engine 'C:\Program Files\Epic Games\UE_5.9\Engine' -RefreshPrebuilt
```

This runs Unreal Automation Tool in a new directory, checks the extracted bundle and refreshes the two release inputs in `packaging/prebuilt`. Review and commit both with the corresponding editor sources. The archive contains only files from `plugin-files.txt`. The manifest pins its SHA-256 and the Git tree of those editor sources. Desktop-only changes reuse this build.

## Verify and publish

Run **Release** on **main** with **verify_only** selected to test both packages without publishing. To publish a new desktop version to GitHub Releases, leave the option unchecked. The workflow uploads the tested setup EXE and portable ZIP. GitHub generates separate source archives.

The Windows job runs `Build-Installer.ps1`. It builds the portable ZIP with `Build-Release.ps1`, checks the desktop GUI subsystem, editor binaries, source pin and mesh import, then packages the extracted ZIP with a checksum-pinned NSIS compiler. The installer targets the current Windows user. The hosted runner does not launch Unreal.

On a clean Windows profile after building the release executable, run the same checks as CI. The test compares each installed file to the portable copy, verifies the Start shortcut, reinstalls to the same custom directory and checks that uninstall preserves user files.

```powershell
$build = ./packaging/Build-Installer.ps1
./.github/scripts/Test-Installer.ps1 -Installer $build.Installer -Portable $build.Portable
```

## Publisher signing

The hosted preview workflow builds unsigned installers. SmartScreen can warn about a new download. For a signed build use the Windows SDK and a publicly trusted code signing certificate available in the signing user's personal certificate store. Run on a trusted signing machine with the release executable built using the path mapping in CI.

```powershell
./packaging/Build-Installer.ps1 -SigningCertificate (Read-Host 'Code signing certificate thumbprint')
```

This signs staged copies of the desktop and editor DLL before generating the bundle manifest. It then signs the setup EXE and checks the signatures, publisher thumbprint and timestamps. A signing failure stops the build. Keep keys out of Git and do not replace signed artifacts with a separate unsigned CI build. An Authenticode signature identifies the publisher. SmartScreen reputation is determined separately by Windows.
