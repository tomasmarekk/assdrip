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

## Microsoft Store distribution

For Store delivery, use **verify_only** and download the tested `windows-release` artifact. Extract the artifact wrapper and keep the inner AssDrip ZIP intact. Use the same repository revision and a Windows SDK with MakeAppx. CI builds a test package and checks its unpacked files. The test identity is for validation only.

Reserve **AssDrip** as an MSIX app in Partner Center. Copy the three values from **Product identity** exactly. From PowerShell in the repository root, run

```powershell
./packaging/Build-Store.ps1 -ReleaseZip (Read-Host 'Path to the tested AssDrip ZIP') `
    -IdentityName (Read-Host 'Package/Identity/Name') `
    -Publisher (Read-Host 'Package/Identity/Publisher including CN=') `
    -PublisherDisplayName (Read-Host 'Package/Properties/PublisherDisplayName')
```

The Store package uses desktop major plus one and a final zero to meet Store version rules. Desktop 0.2.82 maps to package 1.2.82.0. Upload the resulting `*-store-upload.msix` only to Partner Center. Microsoft signs the package for Store delivery. Keep unsigned MSIX files off public download pages. The separate GitHub ZIP does not inherit Store signing.

The app requires `runFullTrust` for the native Win32 interface, local 3D file access and launching the user's installed Unreal Editor in a separate workspace. Include these reasons and the matching UE build in the certification notes. Test installation, startup, the editor bridge and updates through a Store flight before rollout. Choose **Direct link only** for an unlisted download.
