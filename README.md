![AssDrip – Assemble your perfect 3D outfit](.github/assets/Github.png)

[![CI](https://repo-badges.46.224.229.218.sslip.io/github/ci/tomasmarekk/assdrip.svg?workflow=ci.yml&branch=main&variant=secondary&v=ci-main)](https://github.com/tomasmarekk/assdrip/actions/workflows/ci.yml)
![Win](https://repo-badges.46.224.229.218.sslip.io/badge/Win.svg?variant=secondary&logo=ri%3ABsLaptop&valueColor=ffffff&labelTextColor=ffffff)
[![AGPL-3.0](https://repo-badges.46.224.229.218.sslip.io/badge/license-AGPL--3.0.svg?variant=secondary&logo=ri%3AFaBalanceScale&valueColor=ffffff)](LICENSE)

# AssDrip

AssDrip is a native Windows x64 garment authoring tool for MetaHuman Creator. Import an OBJ, FBX, glTF or GLB garment, place it on a body, refine the fit and weights, then check motion before staging a wardrobe item in Unreal Editor.

This development preview includes Studio for layered outfits and a single-garment editor for detailed work. Review fits in motion and check the exported result in Unreal Editor before production use. Independent reuse of an exported wardrobe item still needs full in-engine qualification.

[Getting started](packaging/GettingStarted.md) covers body setup, fitting, animation and export. See [Windows downloads and prerequisites](packaging/README.md) for Setup, the portable ZIP and offline licenses.

## Build and run

Follow [Building on Windows](BUILDING.md) to install the pinned Blood 0.0.23 compiler, LLVM, MSVC, Rust 1.97.0 and Node.js. In PowerShell 7 from the repository root, run

```powershell
./packaging/Build-Desktop.ps1
$desktop = './target/x86_64-pc-windows-msvc/release/assdrip.exe'
& $desktop --inspect-mesh tests/fixtures/import/panel.glb | Out-Host
& $desktop
```

Keep the matching `ad_core.dll` beside `assdrip.exe`. The two files come from the same build. Start Studio without arguments or run `& $desktop --home` for the single-garment editor. An Unreal installation is only needed for engine workflows.

On a new Windows machine, install the [Microsoft Visual C++ v14 Redistributable for x64](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). Both the ZIP and the installer require the runtime.

## Source guide

| Directory | Responsibility |
| --- | --- |
| [src](src) | Blood executable, command-line parsing and editor plans |
| [core](core) | Blood kernel, domain operations and their tests |
| [native/rust](native/rust) | Live documents, native services, graphics, adapters and authoring algorithms |
| [apps/assdrip/ui](apps/assdrip/ui) | TypeScript and React workspace hosted in WebView2 |
| [unreal/AssDripEditor](unreal/AssDripEditor) | Editor-only C++ and Python integration |
| [tests](tests) | Synthetic fixtures, integration tests and optional comparison tools |
| [packaging](packaging) | Windows builds, distribution and third-party notices |

See [How the desktop fits together](docs/native-boundary.md) for the kernel layout, ABI and ownership rules. Read [Security and trust boundaries](SECURITY.md) before opening external projects or distributing native code.
