# AssDrip

AssDrip is a native Windows x64 garment authoring tool for MetaHuman Creator. The main editor uses Rust, Tauri, React, the bundled @assdrip/ui TypeScript library and a WebGL2 GPU viewport in WebView2. AssDripEditor runs inside the local Unreal Editor for Full Body and motion capture and for building native test wardrobe items.

The current version is a development preview. A staged wardrobe item still needs in-engine checks. The parametric path accepts one to eight fitted sizes with one LOD and a captured clip per size. Unreal transfers the weights again. Assembly qualification and independent reuse tests are in progress.

In the advanced single-garment editor (`assdrip.exe --home`), use **Project > Fit selected sizes** to transfer a weighted fit to compatible registered bodies. Each size keeps its own copy of the inputs, body, edits and clip. Review each size before staging the set. See [Getting started](packaging/GettingStarted.md) for the full workflow.

## Use the bundle

See [Getting started](packaging/GettingStarted.md) for body setup, garment import, fitting, motion and test export. The desktop and the matching editor plugin ship in the same Windows ZIP. Keep the extracted folder together. Unreal Engine, MetaHuman Creator Core Data, personal bodies and sample garments are separate local inputs.

Use **New character** to create a local MetaHuman from an installed preset. Choose **Unreal Engine** to browse the assets of an existing project using a data-only copy. Save layers together in a wardrobe. **Export** creates a new Unreal project with editable characters and native wardrobe items for review and migration.

## Verify the desktop UI

From `apps/assdrip/ui`, run `npm ci`, `node --test test/*.test.mjs`, `npm run build` and `npm run test:studio`. The last command opens the built UI in headless Chrome with synthetic geometry and a simulated desktop bridge. Set `STUDIO_BROWSER=msedge` to use an installed Edge browser. Verify native window behavior and project data separately in the Windows executable.

The local `vendor/ui` package contains the shared TypeScript components, tokens, styles, fonts and licenses. The frontend build resolves it from the checkout.

## Build the Windows bundle

Use a Windows x64 shell with PowerShell 7.2 or newer, Node.js 22.12 or newer with npm, Rust 1.97 or newer with the MSVC toolchain, Visual Studio C++ Build Tools, a Windows SDK and an installed Unreal Engine 5.9 with its automation tools. The integration reference is UE 5.9.0 changelist 61469031.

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

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --target x86_64-pc-windows-msvc
```

The Cargo build installs the pinned frontend dependencies with npm ci when needed and builds the UI into the desktop executable. Use the bundle command above for distribution. Synthetic interoperability and mesh samples are in `tests/fixtures`. Git preserves the exact bytes referenced by their manifests. Tests marked as requiring private garments, installed editor data or hardware are run separately.
