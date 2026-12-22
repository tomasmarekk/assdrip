# Windows release

The public ZIP contains the desktop, the precompiled Win64 editor plugin, a bundle manifest, the quick start and licenses. Customers extract the folder and launch the app. The editor must match the engine version, changelist and module build ID in `bundle.json`.

## Refresh the editor build

Use a Windows build machine with the supported Unreal Engine, its C++ toolchain and the desktop build prerequisites. Stage any changes under `unreal/AssDripEditor` first. From the repository root run

```powershell
./packaging/Build-Bundle.ps1 -Engine 'C:\Program Files\Epic Games\UE_5.9\Engine' -RefreshPrebuilt
```

This runs Unreal Automation Tool in a new directory, checks the extracted bundle and refreshes the two release inputs in `packaging/prebuilt`. Review and commit both with the corresponding editor sources. The archive contains only files from `plugin-files.txt`. The manifest pins its SHA-256 and the Git tree of those editor sources. Desktop-only changes reuse this build.

## Verify and publish

Run **Release** on **main** with **verify_only** selected to build and test an artifact without publishing. For a new desktop version, leave it unchecked to publish after CI passes. The Windows job runs `Build-Release.ps1`, checks the pin and editor metadata, then runs the extracted app with `--check-bundle` and an import fixture. Hosted runners do not launch Unreal. Test the downloaded ZIP with the matching editor on an isolated project before promoting a new plugin build.
