# Building AssDrip on Windows

The desktop requires the [Microsoft Visual C++ v14 Redistributable for x64](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170) at least as recent as the MSVC tools used to build it. The installer does not download or install system packages. The ZIP has the same prerequisite.

Use Windows 11 x64, PowerShell 7.2+, x64 Visual Studio C++ Build Tools, a Windows SDK with `mt.exe`, LLVM with `clang` and `lld-link`, rustup, and Node.js 22.12+ with npm. WebView2 and a DX12 GPU are required for the respective editors. The build was exercised with LLVM 23.1.7. Run the following in the repository root. The installer uses a fresh directory, checks the release archive's SHA-256 before extraction and leaves your global PATH alone.

```powershell
rustup toolchain install 1.97.0 --profile minimal --component rustfmt,clippy --target x86_64-pc-windows-msvc
$bin = Join-Path $env:LOCALAPPDATA 'Blood/toolchains/v0.0.23/bin'
if (!(Test-Path -LiteralPath "$bin/blood.exe")) {
    $bin = ./.github/scripts/Install-Blood.ps1 -Destination (Split-Path -Parent $bin)
}
$env:PATH = "$bin;$env:PATH"
$env:BLOOD_CPU = 'generic'
blood --version
./packaging/Build-Desktop.ps1
$desktop = './target/x86_64-pc-windows-msvc/release/assdrip.exe'
& $desktop --inspect-mesh tests/fixtures/import/panel.glb | Out-Host
& $desktop
```

The script builds the Blood kernel as a Windows DLL, compiles the Cargo workspace as a static library, links the Blood entry point, embeds the manifest, version and icon, then exercises the GLB importer. Keep `ad_core.dll` from that build beside `assdrip.exe`. Both files are under `target/x86_64-pc-windows-msvc/release`. A standalone `blood build` uses the native libraries staged in `target/link` and skips resource and distribution steps. Rebuild through the script after changing the kernel or the host.

To keep a separate Cargo output directory, pass it explicitly. The desktop script uses its `-TargetDir` parameter, with `target` at the repository root as the default. Keep the executable and all of its sibling artifacts together. This example builds and packages the desktop from a separate Cargo output directory.

```powershell
$dir = Join-Path $PWD 'target/alternate'
./packaging/Build-Desktop.ps1 -TargetDir $dir
$binary = Join-Path $dir 'x86_64-pc-windows-msvc/release/assdrip.exe'
./packaging/Build-Installer.ps1 -Executable $binary
```

The desktop script and Cargo build pin both Blood components to the generic x64 target. Set `BLOOD_CPU=generic` for direct compiler invocations as shown above. The default x86-64-v3 target requires AVX2.

Use `packaging/Build-Desktop.ps1` for the runnable desktop. It builds the Rust workspace with `--no-default-features` and verifies that `ad-geometry` and `ad-motion` omit the standalone `inspection` feature. A normal Cargo library build retains those public convenience APIs and their recovery paths. The workspace tests exercise them. Running Cargo alone does not link the Blood entry point.

Each release directory also contains its own generated `ad_core.h`, `ad_core.lib`, Rust library selection and `desktop-artifacts.json`. Keep these development files for comparisons and packaging. Distribute the verified ZIP or installer. The packaging script checks the exact input executable and DLL against the build that passed the smoke test before it signs any staged copies. It also checks the dependency manifests and lockfiles for Blood, Rust and Studio against that build. Rebuild if they differ or if the manifest predates those checks.

When changing the kernel ABI, review the generated C header and its corresponding Rust declarations. The Cargo build script runs `tests/Test-KernelABI.ps1` before making the DLL available to the linker, including for direct `cargo test` and `cargo check` runs. It needs `pwsh` 7.2 or newer on PATH. The desktop script checks the selected build artifacts again. When a Rust record and its Blood equivalent have different names, document the pairing in the verifier’s alias table if the name and size cannot be matched uniquely. Keep the scalar `ad_kernel_abi(uint64_t revision)` handshake stable. Set `KERNEL_ABI` in `core/abi.blood` and `native/rust/crates/ad-domain/src/kernel.rs` to the first 16 hexadecimal digits of the reviewed header's SHA-256 digest and rebuild. Run the pair test with the pinned Blood compiler on PATH. It compiles an intentionally incompatible DLL in a temporary directory.

Run these checks against that release directory after a build.

```powershell
$release = './target/x86_64-pc-windows-msvc/release'
./tests/Test-KernelABI.ps1 -Header "$release/ad_core.h"
./tests/Test-DesktopPair.ps1 -Release $release
./tests/Test-DesktopNotices.ps1
./tests/Test-Studio.ps1 -Executable "$release/assdrip.exe"
```

For exact window snapshots use a logged-in Windows session with DX12 support. [Test-DesktopSnapshots.ps1](tests/Test-DesktopSnapshots.ps1) runs both trusted executables on a temporary, inactive desktop so pointer hover does not alter the PNGs. It leaves the visible desktop active. The script runs the same full-file comparisons as `Measure-Desktop.ps1 -Snapshot`.

```powershell
./tests/Test-DesktopSnapshots.ps1 -Reference $referenceExe -Candidate "$release/assdrip.exe"
```

Set `$referenceExe` to the original release executable. For optional comparisons, build a separate trusted checkout of the [Rust reference](https://github.com/tomasmarekk/assdrip/commit/b6033de93b8940b6dedc2b10eaa1d2c6a22cedc5) with `cargo build --workspace --locked --release --target x86_64-pc-windows-msvc`. From here run `./tests/Test-Equivalence.ps1 -ReferenceRoot ../reference -ReferenceTarget ../reference/target`, adjusting both paths to that checkout. The [comparison runner](tests/Test-Equivalence.ps1) checks the build pair, verifies the C declarations and runs all 18 suites including two-way project loading, DX12 readback, body preview decoding and FBX export. Supply `-Garment` and `-GroomFile` to add a local supported garment and an ADG1 groom to the public fixtures. Use `-Capture` to include a trusted version 2 body preview from an isolated UE session. The comparison runs source code from the reference, including its TypeScript decoder. Normal builds and desktop startup use only the current checkout.

On an interactive Windows desktop, set `$referenceExe` to a trusted Rust release. Compare two standalone applications or two bundles with the same editor plugin. Set `$testWardrobe` to the directory of a disposable fitted wardrobe with a body and a multi-frame motion. The directory must contain only `wardrobe.adwardrobe`, its revision directories and the optional lock.

```powershell
./tests/differential/Test-StudioControls.ps1 -Reference $referenceExe -Candidate "$release/assdrip.exe" -Wardrobe $testWardrobe -Playback
```

This comparison uses Windows UI Automation on the newly launched windows. It checks ordered roles, names, enabled states and exposed keyboard shortcuts after two consecutive matching reads. Each process receives a fresh library, a private wardrobe copy and a WebView2 profile. Playback steps forward and backward, verifies that the frame counter advances, pauses and returns to the reference pose. It activates the timeline controls without sending global keyboard or pointer input. Omit `-Playback` to check a fitted garment without a clip, including disabled playback. Omit both optional arguments for the empty Studio only. Pixel comparisons and physical input need separate tests.

The current version is a development preview. A staged wardrobe item still needs in-engine checks. The parametric path accepts one to eight fitted sizes with one LOD and a captured clip per size. Unreal transfers the weights again. Assembly qualification and independent reuse tests are in progress.

To check an exported item in UE 5.9, set `$export` to a trusted native export containing `Wardrobe.uproject`, `$ue` to the engine installation and `$scratch` to a separate existing directory. The test copies the content into a fresh project, disables AssDripEditor, uses the installed Aera preset, edits its measurements, removes and reapplies the item, and restarts the editor. It leaves the scratch project and both reports for inspection.

```powershell
./tests/Test-WardrobeReuse.ps1 -Export $export -Installation $ue -Scratch $scratch -Resize
```

`-Resize` checks the native preview's automatic size, outfit bounds, material and LOD counts. Use `-Assembly` to also require a saved and reloaded production build with a rig and high-resolution textures. The probe makes no autorigging or texture requests. If Unreal cannot build the character, the assembly test exits with an error and records the blocker. Neither probe checks rendered fit or playback.

To generate a new two-size export for this check, use the local dress test with a trusted, unpacked, unsigned portable build. Set `$bundle` to the directory containing the packaged executable and AssDripEditor, and `$dress` to the licensed GLB used for the dress regression. The test expects the specific dress geometry and the installed Jelena and Ada presets. Private models are excluded from the repository. Set `$ue` and `$scratch` as above. Use this checkout and the same pinned toolchain for both builds.

```powershell
$runner = $kernelDir = $null
cargo test --manifest-path native/rust/Cargo.toml --target-dir target --release --locked --target x86_64-pc-windows-msvc -p assdrip --no-run --message-format=json-render-diagnostics | ForEach-Object {
    $event = $_ | ConvertFrom-Json
    if ($event.reason -eq 'compiler-artifact' -and $event.target.name -eq 'assdrip' -and $event.profile.test -and $event.executable) { $runner = $event.executable }
    if ($event.reason -eq 'build-script-executed' -and $event.package_id -match 'ad-domain') { $kernelDir = $event.out_dir }
}
if ($LASTEXITCODE -or !$runner -or !$kernelDir) { throw 'No matching test build' }
$qa = New-Item -ItemType Directory -Path (Join-Path $scratch ('Runner_' + [guid]::NewGuid().ToString('N')))
Copy-Item -LiteralPath $runner -Destination "$qa/tests.exe"
Copy-Item -LiteralPath "$kernelDir/ad_core.dll" -Destination $qa.FullName
$export = ./tests/Test-FittedSizes.ps1 -Bundle $bundle -TestExecutable "$qa/tests.exe" -Installation $ue -Garment $dress -Scratch $scratch
./tests/Test-WardrobeReuse.ps1 -Export $export -Installation $ue -Scratch $scratch -Resize
```

The test checks the kernel hash, captures both profiles in a new Studio, fits the garment, applies the same fabric map to both sizes and runs the packaged exporter. It checks the source hashes, job receipt and native asset paths. A staged export still needs the checks above. Leave the paired Studio at its original path for any further captures. The standalone Wardrobe export can be copied to another project.

In the advanced single-garment editor (`assdrip.exe --home`), use **Project > Fit selected sizes** to transfer a weighted fit to compatible registered bodies. Each size keeps its own copy of the inputs, body, edits and clip. Review each size before staging the set. See [Getting started](packaging/GettingStarted.md) for the full workflow.

### Compare a private garment collection

Run the ignored `studio::corpus::garment_corpus` test once per release test executable with `--ignored --exact`. Use a separate disposable `ASSDRIP_HOME` with the same registered profile and clips for each run. Give each run a fresh `ASSDRIP_QA_REPORT` path. Keep `ASSDRIP_QA_CASES`, `ASSDRIP_QA_HASH`, `ASSDRIP_QA_DEPTH` and `ASSDRIP_QA_STRIDE` identical. The [producer](native/rust/apps/assdrip/src/studio/corpus.rs) documents the case file and optional fields. Store all private inputs and reports outside the checkout.

With Python 3.11+ and the two independent JSONL reports, run

```powershell
python -B -X utf8 tests/differential/test_compare_corpus.py
python -B -X utf8 tests/differential/compare_corpus.py $env:ASSDRIP_QA_CASES $env:ASSDRIP_QA_HASH $referenceReport $candidateReport
```

The comparator checks manifest order and length, profile, successful stages and all reported values except each record's top-level elapsed milliseconds. Exit code 0 means the reports match with zero case errors. Code 2 flags invalid inputs or a difference. Code 3 means the same cases failed in both runs. Check each test executable's own exit code as well. A matching failure still fails the garment test.

## Use the bundle

See [Getting started](packaging/GettingStarted.md) for body setup, garment import, fitting, motion and test export. The [Windows installer](packaging/README.md) includes the desktop and matching editor plugin. Unreal Engine, MetaHuman Creator Core Data, personal bodies and sample garments are separate local inputs.

Use **New character** to create a local MetaHuman from an installed preset. Choose **Unreal Engine** to browse the assets of an existing project using a data-only copy. Save layers together in a wardrobe. **Export** creates a new Unreal project with editable characters and native wardrobe items for review and migration.

## Verify the desktop UI

From `apps/assdrip/ui`, run `npm ci`, `node --test test/*.test.mjs`, `npm run build`, `node test/client-only.mjs`, `npm run test:layout` and `npm run test:studio`. The last command opens the built UI in headless Chrome with synthetic geometry and a simulated desktop bridge. Set `STUDIO_BROWSER=msedge` to use an installed Edge browser. Verify native window behavior and project data separately in the Windows executable.

The local `vendor/ui` package contains the shared TypeScript components, tokens, styles, fonts and licenses. The frontend build resolves it from the checkout.

## Build the Windows bundle

Run `./packaging/Build-Installer.ps1` after the desktop build for a ZIP and an unsigned NSIS preview using the checked-in editor binary. This requires the Git index to verify the plugin source tree. The installer builder uses its own SHA-256-checked NSIS 3.13 archive. It downloads the archive when `target/setup-tools/nsis-3.13.zip` is missing. For offline use, cache that exact archive, install the pinned toolchains and populate the locked Cargo and npm caches first. To compile the plugin locally, use an installed Unreal Engine 5.9 with its automation tools. The integration reference is UE 5.9.0 changelist 61469031.

```powershell
./packaging/Build-Bundle.ps1 -Engine 'D:\Epic Games\UE_5.9\Engine'
```

The script compiles AssDripEditor from this checkout through Unreal Automation Tool, builds the desktop, checks the plugin version and module ID, then verifies all required files before and after ZIP extraction. Each invocation returns a fresh archive under `target/bundles`. Only explicitly selected runtime files enter the archive. Keep development logs, source projects and engine assets private. The manifest checks local file integrity. Release signing and distribution review are separate steps.

After extracting, these commands verify a copy and set up a new local project with the bundled plugin. The second command requires an unused destination.

```powershell
./assdrip.exe --check-bundle | Out-Host
./assdrip.exe --new-ue-project 'D:\Epic Games\UE_5.9' 'D:\Projects\WardrobeStudio' | Out-Host
```

## Develop

Build the desktop once before running the root package checks. The two Blood packages each have a toolchain pin and a lockfile. Tests of the DLL use the host from the same checkout.

```powershell
Push-Location core
blood check
blood lint
blood test
../tests/Test-BloodNative.ps1 -Mode release
blood test --engine native --guard --skip-tag vm
blood test --engine vm --skip-tag native
blood test interchange/binary_tests.blood --engine vm --tag vm --fuzz 1024
blood test viewport/appearance_tests.blood --engine vm --tag vm --fuzz 1024
Pop-Location
blood check
blood lint
blood test
blood build
Push-Location native/rust
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --target x86_64-pc-windows-msvc
Pop-Location
./.github/scripts/Test-Bridge.ps1
```

The [native test runner](tests/Test-BloodNative.ps1) runs `blood test --engine native --release --skip-tag vm` by domain. On Windows, Blood 0.0.23 can fail to launch a large test executable with an I/O error. The runner compares the full test list with the combined groups, including duplicate names. If a new folder contains tests, include it in a group. Use `-Mode guard` to run the same groups with guard checks.

The separate `Test-Bridge.ps1` developer check needs Python 3 on PATH as `python` to compile the bridge scripts. The desktop build and runtime do not require a separate Python installation. The editor uses the Python runtime supplied with Unreal Engine.

The Cargo build installs the pinned frontend dependencies with npm ci when needed and builds the UI into the desktop executable. Use the bundle command above for distribution. Synthetic interoperability and mesh samples are in `tests/fixtures`. Git preserves the exact bytes referenced by their manifests. Tests marked as requiring private garments, installed editor data or hardware are run separately.
