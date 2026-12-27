# How the desktop fits together

The [Blood entry point](../src/main.blood) parses the command line and passes an operation plan to [the Windows host](../native/rust/apps/assdrip/src/desktop.rs) through `ad_run`. The host runs Studio in Tauri and WebView2 or the single-garment editor in eframe and wgpu. It owns live documents, undo buffers, background jobs and native handles. Some authoring algorithms also run in Rust.

The host calls [ad_core](../core/package.blood) through [typed adapters](../native/rust/crates/ad-domain/src/kernel.rs). The DLL has no host capabilities. Blood operates on borrowed buffers and returns decisions, counts and proposed changes. For example, [Studio](../core/studio/studio_edit.blood) decides whether to accept a layer edit or publish a preview. The host resolves layer IDs, checks the live revision and validates the returned plan before changing the document.

## Find an operation

The core is one package. Its directories follow the [Blood 0.0.23 guidance on folders and visibility](https://github.com/anomalyco/blood/blob/v0.0.23/docs/style.md#2-packages-folders-and-visibility). Files share `namespace ad_core`. A directory groups related code without changing visibility or introducing another dependency. Place `*_tests.blood` beside the implementation.

| Core directory | Start here for |
| --- | --- |
| [studio](../core/studio) | Command admission, placement, layer composition and completion |
| [documents](../core/documents) | Project transitions, wardrobe reads and writes, history, recovery and paths |
| [editor](../core/editor) | Brushes, masks, panels, fabric and handles |
| [viewport](../core/viewport) | Camera, picking, draw preparation, previews and textures |
| [interchange](../core/interchange) | Binary mesh and clip formats, OBJ, [FBX](../core/interchange/fbx) and [glTF](../core/interchange/gltf) |
| [unreal](../core/unreal) | Capture records, asset selection, publishing and result checks |
| [geometry](../core/geometry) | Topology, spatial queries, seams, solvers and coverage |
| [fitting](../core/fitting) | Fit and resize, contact, cloth, refinement and quality checks |
| [garments](../core/garments) | Sections, sleeves, dresses and pattern assembly |
| [accessories](../core/accessories) | Footwear, headwear, gloves and attachment |
| [animation](../core/animation) and [weights](../core/weights) | Poses, motion, deformation, transfer, smoothing and weight edits |

From `core`, use `blood test documents/history_tests.blood` for a focused run. Run the full [development checks](../BUILDING.md#develop) before shipping changes. Cargo watches the entire core directory and builds the DLL with the pinned compiler.

## Change the native boundary

1. Keep operations synchronous across the ABI. Pass bounded slices and explicit lengths. The host retains all owners and validates sizes, indices and revision tokens. The [stop descriptor](../core/stop.blood) borrows a flag for one call. Only [the C shim](../core/stop.c) reads it atomically.
2. Keep the export list, Blood declarations and [Rust bindings](../native/rust/crates/ad-domain/src/bindings.rs) in sync. Review the generated header and the [ABI verifier](../tests/Test-KernelABI.ps1). Follow the [build guide](../BUILDING.md) to update the [revision handshake](../core/abi.blood) when declarations change.
3. Check the trap state before consuming results. Discard incomplete output on error or cancellation. See [runtime limits and data handling](../SECURITY.md) for memory pressure, file locking and validation.
4. Build and test the executable with its matching DLL. The [pair test](../tests/Test-DesktopPair.ps1) also builds an incompatible kernel to verify refusal at startup. The revision identifies the interface. It cannot authenticate either binary.

## External services and dependencies

The [Cargo workspace](../native/rust/Cargo.toml) uses serde and jsonschema for structured data, sha2 for content digests, ufbx and gltf for format support, meshopt-pure for compressed geometry, image for textures and glam for vector math. The native graphics backends own GPU resources. [Studio](../apps/assdrip/ui/package.json) uses React, Three.js and the local UI package. Unreal Editor owns asset creation through [AssDripEditor](../unreal/AssDripEditor).

Keep the Cargo, npm and both Blood lockfiles with their manifests. Review native and build dependencies together. [Windows packaging](../packaging/README.md#offline-third-party-notices) explains how to verify the licenses, embedded fonts, toolchain notices and pinned editor plugin.
