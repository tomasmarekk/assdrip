# AssDrip for Windows

Use Windows 11 x64 with DirectX 12, WebView2 and the latest [Microsoft Visual C++ v14 Redistributable (x64)](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist). Both downloads require this runtime. If Setup stops at the runtime check or Windows reports a missing `VCRUNTIME140.dll` or `VCRUNTIME140_1.dll`, run [Microsoft’s x64 installer](https://aka.ms/vc14/vc_redist.x64.exe). Choose **Install** or **Repair**, then try again. Avoid downloading individual DLLs.

Choose one AssDrip download.

- **Portable ZIP** – Extract the entire folder and run `assdrip.exe`. Keep the plugin and other files beside it.
- **Setup EXE** – Run the wizard, then open **AssDrip** from Start. Setup installs for the current Windows user. Close AssDrip before updating. To remove an installation, open **Settings > Apps > Installed apps**. Remove the older MSI edition there before installing the EXE edition.

## Use Unreal Engine

Both downloads include the precompiled AssDripEditor plugin. AssDrip sets up the plugin in its own authoring workspace. You don't need Visual Studio, a build script or a manual plugin installation in your game project.

For native MetaHuman workflows, install Unreal Engine with MetaHuman Creator Core Data. Use the exact engine version and changelist listed in `bundle.json`. If your editor build differs, select a matching installation or download the AssDrip bundle for that build. To check the extracted files in PowerShell, run `.\assdrip.exe --check-bundle | Out-Host`. Keep `| Out-Host` at the end of other command-line examples in PowerShell to wait for the desktop process and display its output.

## Start a wardrobe

1. Launch `assdrip.exe` on Windows with WebView2. Click **New character** and choose **Create from Unreal presets**. Pick a locally installed character and enter a name. The editor fills in the preset’s measurements. Adjust height, chest, waist, hip, shoulder width or inseam with the sliders. Open **More measurements** for the other controls. Drag to turn the body and scroll to zoom. The six main sliders give an immediate estimate while Unreal calculates the final shape and related measurements. Reset individual targets to let Unreal choose them again. AssDrip uses the installed editor in a new private workspace. It creates a Full Body capture, a skin preview and a walk clip when available. Starting Unreal and compiling shaders can take several minutes.
2. You can also choose **Unreal Engine** and **Open Unreal project** or drop a `.uproject` into AssDrip. The content browser scans package files from a data-only copy. It does not launch your game, enable plugins there or edit its Content folder. For a character-specific animation, first select **Use clip** under **Motion**. Click **Import** on a saved MetaHuman under **Characters**. Use **Import project** to load all listed MetaHuman Characters and Wardrobe Items, or select a subset across tabs. The first imported body opens with the items. The others are available in the character list. On projects with no Creator assets, choose **Use body** beside a compatible Skeletal Mesh under **Meshes**. The native capture expects a +Y-facing mesh with a game-local skeleton, editable LOD0, skin weights and MetaHuman limb names. Enable **Use the editor’s FBX exporter for the body** for another rig. With an unmatched or older editor this path is automatic. It reads a single skeletal mesh with UVs, its full reference skeleton and optionally a saved Animation Sequence on that same skeleton. A reference is labeled **FBX reference** in My characters. Reference bodies support fitting, motion preview and skeletal mesh export. Keep enough free space for the copied packages and Unreal cache.
3. Choose **Add garment** or drop an OBJ, glTF, GLB or unskinned FBX onto the viewport. Under **Unreal Engine**, you can also check existing wardrobe items or meshes and choose **Add to wardrobe**. The importer looks for one original garment mesh per item and skips duplicate sources in the same selection. For multiple source sizes, choose a mesh directly. This path reads LOD0 geometry, UV0 and simple constant colors. Complex materials use a neutral preview where needed. For skeletal garments AssDrip reads an editor FBX, creates a static editing source and keeps skin weights if the names, parent bones and bind transforms of the affected bones match the selected body. Review the import summary before transferring weights.
4. Choose **Auto fit** to start with the suggested garment type and body area. Check the selection before **Position & fit**. Choose **Self-position** to line up the source yourself. Move with the arrows (**W**), rotate with the rings (**E**) and resize with the scale handles (**R**). Check the preview and press **Fit & wear**. For a shirt or jacket, **Straighten front** aligns the placket while keeping the arms in place.
   - Choose **Footwear** for shoes and boots. Check the wearer's side. A file with both shoes stays on one layer. For a single shoe you can mirror it to the other foot to create a second editable layer.
   - For jewellery or a prop, choose **Accessories** and check **Attach to**. Select the joint that should carry the piece. Adjust the placement if needed and choose **Attach & wear**. The piece moves rigidly with that joint.
   - For **Gloves**, check the side, thumb and cuff. If Studio cannot identify the fingers reliably it keeps the glove attached to the hand. Inspect a clip with finger motion.
   - For automatic weight transfer, Studio can sample up to 300 mm from the body on disconnected panels with no reliable nearby weights. Inspect the result in motion. Choose a manual search distance to set a strict limit.
   - A single shoe follows the heel, bends at the ball of the foot and follows the lower leg at the ankle. A **Hat** follows the head joint. Check position and scale before fitting.
   - Choose **Tie** and keep the tie above the shirt in the stack. The collar option reduces outward pressure on the neck band while the hanging blade follows the front of the shirt. Inspect the neck from the back and sides. The result depends on the cut of both pieces.
5. Open the motion library to switch clips. For a character linked to a managed Unreal project copy, **MetaHuman motions** reads the installed body and locomotion sequences. **Project motions** lists animation sequences from that copy's Game content. Select the compatible ones and choose **Import selected**. The first import can take several minutes. Other animations can be added with **Open motion.json**. Play the clip with Space or the playback button. Use the timeline to inspect individual frames. **Scan motion** reports contacts on the sampled frames. **Home** frames the body and **F** frames the selected layer. To try the same fitted layers on another compatible body, save first and choose the body in the left panel. Keep both wardrobes by saving the resized one to a new folder.
6. Press Ctrl+S and choose a new folder. Reopen `wardrobe.adwardrobe` inside that folder. Keep the revision directories with the file. Each save includes the original meshes, body and current motion if present. Studio 0.2.15 also embeds available face, body and mask preview images in the new revision (wardrobe format 3). Open these wardrobes in Studio 0.2.15 or later. Older wardrobes remain readable. The native authoring project stays in the local library. New installations use `%USERPROFILE%\.assdrip`. Studio also reads existing libraries in `%LOCALAPPDATA%\AssDrip` and keeps them in place. Use an absolute `ASSDRIP_HOME` to choose another local library before starting the application. Keep the paired studio in place.

If Studio offers a working copy, read the proposed changes before continuing. On a rigged model the static copy can lose its original weights and animation. Check the base pose and any missing detail. The source file stays intact.

For a large collection, position each piece first. **Transfer missing weights** uses an 85 mm search distance for every unweighted layer. If one transfer fails, none of the new weights are applied. Previously weighted pieces stay unchanged. Adjust individual layers in the Inspector if a piece needs a different range.

## Character appearance and asset previews

When you browse a project with the matching UE 5.9 adapter, Studio shows the saved Content Browser thumbnails for characters, wardrobe items and meshes. For meshes and grooms without usable images it tries to draw the source geometry. Entries without an image use a type icon. Animation rows stay compact.

Import an editable **MetaHuman Character** to bring its skin and bound grooms into the viewport. The button next to body visibility toggles hair, eyebrows, eyelashes and facial hair for fitting. The sampled strands move with the head. They are preview data and are saved with the wardrobe. They do not become part of your garment or its export. The preview uses Creator materials with studio lighting. Material overrides in game Blueprints, strand simulation and hair dye effects can look different in Unreal. A standalone skeletal mesh supplies a reference body without Creator appearance.

Older saved wardrobes keep the preview they were saved with. Open the character menu and choose **Use library appearance** to update skin and hair without changing the outfit or its motion. This option is available for a legacy preview when the library holds a new capture of that exact profile. Otherwise import the editable character again and select it from **My characters**. Keep the original wardrobe until you have checked the fit and saved a new copy.

## Large imports

Add a static GLB or glTF as usual. Studio reads Meshopt compression and quantized attributes locally. Older specular/glossiness materials use an approximation based on their diffuse color and gloss. Review highlights before exporting.

For a dense GLB or glTF, **Full detail** keeps the original triangle count and textures within the supported limits. Plan for more memory and longer fitting and export times. **Working copy** targets 50,000, 150,000 or 250,000 triangles, preserving open boundaries and using UVs and normals to guide simplification. Complex seams may leave more faces. Oversized decoded texture sets require a working copy with smaller textures. Cancel to prepare another source file. Both choices leave the original file untouched. To change the resolution later, add the source again.

Inspect the result, especially trim, thin straps and printed designs. Save the wardrobe to keep this version. Reopening or exporting uses that same copy. For sources above two million triangles or positions, separate parts first.

## Garment direction

In **Fit to character**, use **Garment direction** to turn a top, jacket, vest, skirt or trousers before the fit. **Auto** checks for sideways trouser legs and keeps the original direction for the other styles. If the back pockets face forward, choose **180°**. The two quarter turns handle side views. The source file stays unchanged. Use the handles in the next step for small adjustments.

## Trouser fit

In **Fit to character**, choose **Pants**. **Preserve trouser rise** uses the join between the legs and the width of the seat to help keep back pockets and labels in proportion. The waistband can move up slightly. Turn this off to keep the top of the selected area as the waistband height. For an older working copy that has already lost detail, import the original again as a new layer.

## Reuse a garment

Select a visible layer. Open **My garments** with **G**, choose **Save copy**, enter a name and category, then press **Save to library**. The local library stores a separate copy with the original mesh and materials, plus the fit, weights and cloth selections for weighted garments. The project file and other layers stay unchanged. Each saved fit includes its reference body, so allow space for that data on this PC.

Search by name or character and filter by category. The heart adds a favorite. Archive hides a card on this device. Choose **Archive** and click **Restore** to show it again. Archiving keeps the files on disk.

Click **Wear** to add a separate outer layer. On a different Full Body character **Fit & wear** reshapes a saved fit when the surface topology and skeleton order match. Review areas around the shoulders, hips and trim on your target character in motion. For a different cut or an incompatible character use the sliders on the card to start again from the original mesh. Unweighted meshes open in guided setup. Press **G** again to return to the inspector.

## Garment materials

In **Review mesh** or the inspector's **Materials** panel, select a material. Click a swatch, open the color picker or paste a six-digit sRGB hex code. **Texture tint** multiplies the existing colors, so white keeps the source texture. On a solid material this controls the base color. Lower **Roughness** for sharper reflections. **Metallic** controls the metal response. With a packed ORM texture both sliders multiply their own channel.

Check the result in the viewport. In setup choose **Choose area** to keep the changes. In the inspector click **Apply materials** before switching layers, saving or exporting. **Discard** cancels the preview. **Original** restores just the selected material to the imported values. Applying several slot edits creates one undo step. The imported textures stay unchanged.

Saved wardrobes and library entries with material edits require Studio 0.2.41 or later (wardrobe format 5). A reset to all original values removes that requirement on the next save. For a multi-size export use matching settings on every size. The FBX folder contains the factors in `meshes.json` for importers with limited material support.

## Body visibility

Select a visible fitted layer and choose **Auto visibility** under **Body visibility**. With a motion loaded, Studio checks which skin stays under the garment in Reference and every frame of the selected clip. It checks up to 35 mm outward, skips free fabric and leaves a margin at openings. This uses bone motion. It cannot predict every cloth pose or see through lace. Check openings and transparent materials before accepting.

Mint marks skin to hide. Drag **Restore** to keep more skin or **Hide** to mask it. Hold Shift to reverse the stroke and Alt to orbit. Ctrl+Z and Ctrl+Shift+Z undo and redo strokes. Choose **Preview with garment**, then **Apply mask**. For manual editing use **Paint mask** or **Edit mask**. To remove an existing mask, clear it and confirm **Remove mask**.

The mask stays with the layer when saved. Hiding that layer turns its mask off. The exporter combines masks from the included layers. Recheck coverage after changing the body, motion or fit. Reposition clears the mask along with the fit. A mask changes skin visibility only. Motion diagnostics still check the entire body.

## Brush edits

The brush starts with the selected garment and the body so you can reach every fold. **Show other layers** brings back the surrounding garments in their individual fits. Layer spacing returns on exit.

**Undo** and **Redo** in the brush panel are local to the current session. **Discard** restores the garment and the previous history. **Done** groups all changes into one step for the main Undo and Redo controls. Finish or discard before switching layers.

Click the brush beside **Inspector** to work on the visible surface of the selected garment in Reference. Use **F** to frame the garment and Alt + drag to orbit. Move pulls a patch along the view plane. Inflate and Deflate use millimetres along the surface normal. Smooth evens out the shape. Freeze protects points from further strokes and shows them in cyan. Unfreeze removes that protection.

**Surface** follows connected fabric. Choose **Through layers** to reach separate pieces of trim and folds within the brush on the selected garment. **Connected part** selects an entire connected piece at the first click, regardless of radius. Check the highlighted points and count before applying, including any hidden folds. Hold Shift when starting a stroke to switch between Inflate and Deflate, Freeze and Unfreeze, Add and Subtract, or Pin and Loosen. Esc cancels the stroke.

Use **Scan motion** on a weighted garment with a clip. **Deepest** locates the largest measured penetration. **Most crossings** locates the most intersecting triangle pairs, which can be a different frame. Drag the slider below the graph to inspect any frame. The yellow ring marks one finding. Red faces show crossings through the body, even when hidden. **Stretch** marks an edge and **Folds** marks one intersecting pair in the garment. **Find in reference** shows the same area on the editable shape. **Sculpt here** starts the Move brush there. Hide the body if it blocks your stroke, then show it again and repeat the scan to check the result. Marks clear on timeline changes or edits.

After weight transfer, open **Weights**. Click the garment with **Inspect** to see how much each bone influences that point. Choose a bone to set, add or subtract weights. The color scale runs from blue at zero influence to red at full influence. Blend smooths all influences in the patch. Release to apply one stroke. Esc cancels an active stroke. Ctrl+Z and Ctrl+Shift+Z undo and redo. Replay the motion and scan again after editing.

Under **Fabric**, select **Strap** and click at the buckle or just below it. On a small loop or buckle, **Strap under trim** highlights the longer cord underneath. The buckle stays attached. Check that the highlight reaches the end. For two matching cords, choose **Pair** and point just below one buckle. Check both highlights, then click once to release both sides. Shift-click to pin both, or undo the pair with Ctrl+Z. If the cords overlap, differ in shape or share geometry with the garment, switch to **Strap** for individual picks or paint the area manually.

Choose **Hemline** to release all panels below the click, including the back. Green shows the release area. To move a strap attachment lower, click further down the cord. Blue in the hover preview shows what will be pinned again. Shift-click to pin. Use **Loosen** and **Pin** for local changes. In the saved map, blue stays anchored and red allows up to 105 mm of swing around the supported shape in Studio. **Loosen hem** fades in movement across the bottom 43% of the garment, skipping frozen points and areas weighted primarily to arm bones. Save the wardrobe to preserve the map.

Studio previews flex with approximate body contact. With spacing enabled, painted fabric also checks visible layers underneath it, using moving cross sections around the hips and nearby surface samples elsewhere. Scrub or play the clip to inspect fast turns, cuffs and long triangles. The painted range limits how far contact can move a point. Pinned points stay attached to the rig. The desktop layer contact calculation is preview-only. Validate the Chaos Cloth setup separately in Unreal. A wide, loose hem weighted across both thighs follows the hips. The knees push it out from inside and the hands press it in from outside. Drag the timeline to preview the drape at one pose or press **Play** to include momentum. Pause on a moving frame and click **Fabric** on the timeline to see **Bones**. Click again to restore the fabric at the same instant. This works during playback too. The switch leaves your movement map and exports unchanged. **Scan motion** and FBX use bone motion only.

For unpainted fitted clothing, toggle **Preview contact correction** to compare the preview with the underlying bone motion. The correction can still leave intersections or introduce new ones in tight folds. Inspect the motion scan and the exported garment separately.

For a painted layer, use **Fabric response · Studio preview** to start with Cotton, Silk, Wool or Denim. Raise **Damping** if the garment swings too long, raise **Stiffness** to hold the fitted shape, or lower **Inertia** if the fabric trails the body too far. Play the same turn again to compare settings. The wardrobe saves these preview controls per layer. Custom response settings require wardrobe format 8. Keep a separate save if you need to open the wardrobe in an older build.

**Reduce clipping** attempts a local change to the reference shape while retaining the weights. Studio checks the result against the full body on each frame of the selected clip. Check seams and nearby layers, try other clips and use Ctrl+Z if the new shape is unsuitable.

Native UE 5.9 export uses the shared movement map to build an editable Chaos Cloth graph, simulation surface and physics asset. Use the same map for all source sizes and leave a pinned edge on each moving section. A wardrobe with no movement map keeps the original skinned export path.

Open the exported `CA_` cloth asset in Unreal to inspect **Drape**, **MaxDistance** and the collision shapes in the associated `PH_` physics asset. For overlapping layers, the exporter can connect a floating panel to a nearby anchored panel using the experimental **PanelSeams** spring node. These outfits allow up to 35 cm of travel in Chaos Cloth. Independently anchored cords normally keep the 10.5 cm limit. Check the overlap at the widest step. For long hems, check both calves and knees from the front and side. Export again to a new folder to apply an updated graph to a saved project.

The Studio preview and Unreal use different solvers. In UE 5.9 the MetaHuman Creator preview strips the simulation mesh when the character has no Face DNA. Check the shape in Creator, then play motion on a rigged character to check collision and drape after resizing.

## Skeletal meshes for a shared rig

Choose **Export** and **Skeletal meshes (.fbx)** to use your current fit and painted weights in projects without a matching Creator build. Select a new folder. Every garment, including hidden layers, gets its own binary FBX in centimetres, with reference bones, weights, normals, UVs and material slots. Keep any PNG files alongside the meshes. No motion clip is needed.

In the Content Browser, import as Skeletal Mesh and select a compatible skeleton with the same bone names, hierarchy and bind pose. If necessary, create a new skeleton with the first piece and select it for subsequent pieces. Check bone influence limits, normals, textures and material settings in the target engine. Refer to `meshes.json` for colors, texture names and roughness. These are fitted meshes for one reference body. For a character and resizable Wardrobe Items use **MetaHuman wardrobe**.

## Layer spacing

The first garment in **Layers** sits on the outside. New imports appear first. Drag anywhere on a card to reorder it, including during setup. The eye controls visibility. Use the trash button and confirm to remove the item from this wardrobe. The original source file stays on disk. Select a fitted piece and open **Layer spacing** in its inspector. Release a slider to recalculate. The previous spacing stays visible during a settings change. **Spacing off · Preview** shows the individual fits for comparison.

- **Fabric thickness** sets the space a piece occupies. Two garments at 3 mm aim for a 3 mm gap. A 3 mm shirt under a 9 mm coat aims for 6 mm.
- **Push outer layers away** makes room for this piece inside a jacket or coat. **Tuck inner layers in** eases fabric underneath toward the body first. Frozen points stay fixed. A tight fit against the skin may leave little room for a tuck.
- **Flexibility** controls how much this piece can expand or compress when another pushes it. At 0% that direction is locked. To keep an accessory in place and prevent it moving any other garment, uncheck **Include in spacing**.
- **Reset** restores the original settings. Ctrl+Z undoes one change. Check for overlaps at openings and during motion. The combined Wardrobe Item uses spacing even when preview is off. Individual items retain their own fit. Custom spacing settings are saved with the garment and require Studio 0.2.43 or later.

## Save outfits

Use the eye icons to choose what the character wears. **Show only** isolates one garment. The arrows beside it change layer order. With two or more visible garments, open **Outfits**, enter a name and choose **Save combination**. Click **Wear** to recall the selection. The outfit refers to the current garments, so edits carry through to every combination. Removing a garment keeps every outfit that still has at least two distinct pieces. If the remaining selection matches an existing outfit, Studio keeps that outfit’s original name. Review the affected names before confirming. Wardrobes with outfits but no embedded preview use format 2, readable since Studio 0.2.7.

Use **Change body** to try the wardrobe on another imported body or a new preset. **Save & continue** keeps the original fit. Save the new version in a different folder. **New character** starts with an empty wardrobe.

## Export and reuse

1. Click **Export**. Choose an outfit to wear on open and optionally choose a second MetaHuman preset. Create a new project folder outside your game. Every garment becomes a separate native Wardrobe Item. One item is selected at a time in the Creator Outfits slot. When two or more pieces are visible, **Visible layers together** creates one additional outfit from the visible pieces and makes it the initial selection. Choose a single item or None instead to skip the combined version. A combined outfit must fit within 32 material slots. Hidden layers are included. Building a new character and its wardrobe requires the matching bundled plugin and the original local studio.
2. Open the new `Wardrobe.uproject` and review the characters under **AssDrip / Characters**. Open a character in MetaHuman Creator and switch outfits. The asset list is in `wardrobe.json`. The output contains native packages and requires no AssDrip plugin.
3. In Unreal's Content Browser, select the character or the individual WI_ assets and use **Asset Actions > Migrate**. Review dependencies and destination conflicts before choosing your game's Content directory. Review the appearance and movement on each wearer. Unreal transfers native weights during the build. The desktop preview and the final assembly can differ. The app does not request cloud rigging or high-resolution downloads.
4. Project discovery and the registry reader target Unreal Engine 5. Native Creator capture, wardrobe generation and the supplied editor plugin have been tested with UE 5.9.0 CL 61469031 only. When the bundled editor can open an older version, the app reads a private copy with that editor. Earlier engine builds can use the built-in Python exporter for a reference mesh and sequence. Availability depends on the engine’s Python plugin, FBX exporters and the source assets. Both FBX import paths were checked on 5.9.0. Other editor versions have not been tested. Do not copy native packages back to an older engine.

If you imported several MetaHuman Characters together, select any additional wearers in **Export**. All selected characters share the same native Wardrobe Items. Each is an independent copy. The source project stays unchanged. Use **Change body** to preview a fit before exporting.

The **Outfit worn on open** list includes your saved combinations. Each one is exported as its own Wardrobe Item alongside the separate pieces. When a saved outfit is already visible, Studio reuses it. For an unsaved combination, choose **Visible layers together** to include it in this export.

Use **Show Wardrobe.uproject in Explorer** to locate the exported project. For the editor tools, choose **Unreal Engine** and **Show in Explorer** under your character’s authoring project. Open the highlighted project to access **Tools > AssDrip**. This private working copy contains the editor plugin. Close its editor before building another wardrobe.

### Continue editing on a teammate's computer

1. Choose **Export > MetaHuman wardrobe** and select **Include editable AssDrip files**. This option includes the garment sources and edits, captured body, active motion and available preview images. Use it only with people allowed to work with those files. Leave it off for a regular Unreal export.
2. Share the complete exported folder. The game assets are in Content. The editable wardrobe is in `Editable/wardrobe.adwardrobe`. Keep `Editable/Source` with it. This separate copy of the main character includes its referenced Unreal assets and the custom Animation Sequence selected at import, if used. It preserves any original palette without adding duplicates of your newly built items on each export. Additional sizes are in `Editable/Size02` and so on. The folder contains no AssDrip plugin or private project configuration.
3. On the other machine, use **Open** in AssDrip to choose the editable wardrobe. Work on the fit, play the embedded clip and adjust layers without running Unreal. **Save a copy** keeps your edits separate from the shared original.
4. To build new native Wardrobe Items for the main character, choose **Export > MetaHuman wardrobe > Connect from Wardrobe.uproject** and select the accompanying project. AssDrip creates a local authoring project with its own bundled plugin. It checks the first exported character's captured mesh, skeleton, engine build and motion against your editable copy. If they match, it keeps your edited fit and weights. Save the new connection in a separate folder. Reconnection requires an exact match to Walk or the custom animation selected at import. You can still edit, preview and export skeletal meshes.
5. The corresponding commands are `assdrip.exe --export-team <wardrobe.adwardrobe> <new-collection-folder> [--visible]` and `assdrip.exe --connect-wardrobe <engine-folder> <wardrobe.adwardrobe> <Wardrobe.uproject> <new-local-folder>`.

For glTF materials marked BLEND or MASK, inspect the solid preview first. If you want this appearance, check **Use the opaque preview for this export**. Unreal receives opaque RGB textures. Transparent areas and cutouts may fill in. This choice applies to every affected garment in the collection, including hidden layers, and leaves the source files untouched. For the command line, explicitly put `--opaque` directly after the destination folder and before `--visible` or any size or preset options. Without this choice, native export stops on materials that require conversion.

### Share finished wardrobe items with other characters

1. Choose **Unreal Engine** and open the project containing the characters who should receive the items. Wait for the content scan. Choose **Share existing wardrobe with characters**.
2. Select the characters. Click **Choose wardrobe**. Select existing Wardrobe Items from the same project, or use **Choose another project** to open a teammate's exported `Wardrobe.uproject`.
3. Choose an outfit to wear on open or keep the current selection. Click **Save new Unreal project** and choose a new folder outside the two source projects. Conflicting package paths with different data stop the transfer.
4. Open the saved project in the indicated editor version. Review each copy under **AssDrip / Characters** in MetaHuman Creator. The original Wardrobe Items and their dependencies travel with the copies. This operation does not require the editable meshes, a new weight transfer or the AssDrip plugin in either input project.

The same operation is available to local scripts. `assdrip.exe --share-wardrobe <engine-folder> <characters.uproject> <outfits.uproject> <new-folder>` assigns all native Wardrobe Items in the second project to copies of all MetaHuman Characters from the first. An optional final argument selects a default outfit by full package path such as `/Game/Clothes/WI_Jacket`. The editor must support the MetaHuman wardrobe API and both projects. Check the version before migrating assets.

### Multiple fits for one item

One source fit is enough to make a parametric item. To supply additional fits, save your original wardrobe. Use **Change body** with another compatible character from the same project import, inspect the fit, make corrections and save in a new folder. Keep layer names, order, original mesh files, materials and any body masks consistent. Use the same visible layers if you want to combine them. Each size needs its own compatible motion clip.

Reopen the original wardrobe. In **Export** choose **Add saved size** and select the other `wardrobe.adwardrobe`. You can add up to seven more fits. Every garment still produces a single Wardrobe Item. **Other characters in this import** controls who receives the collection in the new Unreal project. Additional wearers do not require individual source sizes.

## Advanced single-garment tools

Use `assdrip.exe --home` to access the single-garment editor for the manual workflows below, including sculpting, mask editing and multi-size staging. Its commands and controls differ from the main wardrobe editor.

### Set up an authoring project

1. Start `assdrip.exe` and choose **Project → New Unreal project**. Pick the UE installation and a location for a new project folder. AssDrip checks the files and creates a project with its own plugin and MetaHuman rendering settings.
2. Open the new `.uproject` in the matching Unreal Editor. Wait for shader compilation and the Content Browser scan to finish. Run **Tools > AssDrip > Check project settings**.
3. Choose a character in **Tools > AssDrip > Body Presets**. To capture your own character, first put a copy in this project, save it and close the character editor. Select its MetaHuman Character asset in the Content Browser and use **Capture selected MetaHuman**.
4. Optionally select a compatible Anim Sequence in the Content Browser and choose **Tools > AssDrip > Capture animation for last body** in the same editor session. Repeat this for each body before capturing the next one.
5. In AssDrip, choose **Import bodies and clips** on the welcome screen or drag the `.uproject` into the app. Check the bodies you want, then choose **Import selected**. Select a body again when adding new clips. Open the copy under **Body Presets**. Keep the UE working assets and `Saved/AssDrip` together in the original authoring project for export.

You can also open a single `profile.json` with **Add preset** or **Import My MetaHuman** and attach its `motion.json` separately. Use this method for individual captures from earlier plugin versions.

### Make a test wardrobe item

1. Use **Import garment** to open an unskinned GLB, glTF, OBJ or FBX. Confirm the units, face direction and material report. Use the placement controls in the reference pose.
   - For an unfitted garment and a body, choose **Align by points**. Alternate between matching locations on the two surfaces. Each side keeps its own camera. Pick three or more pairs spread across the garment, for example both shoulders and the middle of the hem. Use **Preview alignment** to review each error in mm. Choose **Edit pairs** to change the matches or **Accept** to update the entire garment in one Undo step. The saved placement includes translation, rotation and uniform scale. Adjust individual dimensions separately.
   - Use Q for selection, W to move, E to rotate and R for uniform scale. In Move or Rotate, choose World or Local axes. Drag the colored handles, hold Alt while dragging to orbit, or enter exact values in Placement. Esc cancels an active drag. Each finished gesture is one Undo step. Placement changes clear a previous fit and its weights. Undo restores them.
   - Choose **Inspect mesh** in Reference to check self-crossings, coplanar overlaps, boundaries, UV0 and winding. Click a group to focus on its first finding and use Next or Prev. Each group retains up to 1024 locations. Boundary loops often represent valid openings. For consistent orientation, preview the proposed reversals in violet and choose **Save corrected copy**. This creates a separate project, preserving the original files and all openings. For open surfaces check the outside direction by eye. A consistent winding alone cannot identify it.
   - Open **View & inspection** to adjust body opacity, lighting, wireframe and normals. Choose a section plane and enter its world position in mm. Flip keeps the other side. The cut also limits picking and sculpting. Set body opacity to zero to pick through the body. Shift-click a garment part in orbit mode, choose **Isolate** to hide the other parts and press F to frame your selection. Home frames everything. **Reset inspection** clears the section, isolation, normal display and light and opacity adjustments. These display changes do not modify the saved mesh.
   - If the garment and body poses differ, enable **Match pose** first. Rotate local joints, mirror pairs and optionally save a profile-specific `.adpose`. Position the fabric over the posed body. Use **Return cloth to bind**, compare **Before**, then accept or discard the proposal. Check for new self-intersections before accepting. Accepted cloth uses provisional weights. Reshape and transfer again in the reference pose. Re-enable Match pose on the weighted mesh to inspect it.
2. Run fit, inspect the residuals and accept or discard the proposal. Fit reports the before and after triangle crossings, vertex depth and minimum surface distance. Fit and clip refinement shorten local steps if new pairs of cloth triangles would intersect in the reference pose. Existing overlaps and unresolved contact with the body can remain. Review the final result with **Inspect mesh**. Transfer the weights and inspect the result. Unconnected panels can need explicit lining links. Attach the captured clip and inspect the garment in motion. Save your project.
   - **Local fit** limits corrections to a selected part, the connected island at the picked vertex, or a body region. For a sleeve, pick its surface, choose its island and select `upperarm_l` or `upperarm_r` under **Limit by body region**. Click **Fit region**. A point qualifies if the closest unambiguous body location gets at least half its weight from the named bone and its descendants. Existing weights, frozen points and shared part boundaries stay fixed. Reported contacts still cover the whole garment. Check both the crossing count and depth before accepting, especially near the boundary.
   - **Fit settings** starts both sliders at 50%. Increase **Shape retention** to keep changes closer to contacts. Increase **Smoothing** to spread corrections across more of the surface. For difficult regions the solver retries with symmetric successive over-relaxation (SSOR). The retry keeps the same target, controls and accuracy. If both attempts fail, try 85% retention with 50% smoothing, then check the remaining contacts. The project keeps both settings.
   - In **Reference** open **Sculpt & paint**. Pick a part, adjust the radius in millimetres and drag on visible fabric. Move pulls a patch with the cursor. Inflate and Deflate follow surface normals. Smooth relaxes uneven patches. Freeze protects a region in blue. Thaw removes protection. Use Mirror X for symmetrical shapes.
   - **Review weight transfer** shows where the preview weights came from. Blue marks body samples or rigid assignments. Teal marks interpolation or projection from a linked panel. Orange marks points where more than 2% was removed at the influence limit, before applying manual locks. Use **Worst**, **Next** and **Prev** to visit flagged points. The report belongs to this transfer and clears after edits or reopening.
   - After weight transfer, select **Weights** and search for a bone. Blue means zero influence, green means half and orange means full influence. **Set**, **Add** and **Subtract** paint the selected influence. **Smooth** blends all unlocked influences toward neighboring vertices along the active part. Drag on the garment or apply the tool to the selected vertex. Lock an influence to preserve it on the next transfer. Esc cancels the stroke. Undo restores one stroke at a time.
   - Choose **Scan motion**. The orange graph tracks the deepest reliable local sample in each frame. Teal shows the number of crossing triangle pairs. Select **Worst** to jump to a finding, then **Locate in bind** to edit the same vertex in the reference pose. Red marks garment triangles crossing the body. **Next face** cycles through them. **X-ray face centers** shows red dots through other surfaces, up to 2048 markers. In bind, red refers to the selected motion frame. Hide Full Body to see obscured crossings. Home frames the whole scene. Repeat the scan to compare revisions. The check covers discrete LOD 0 samples. Open edges and locally ambiguous depths can leave unknowns.
   - **Peak stretch** finds the garment edge with the largest length ratio across the entire clip. **Most self-intersections** finds the sample with the most overlapping or crossing pairs of garment triangles. It highlights one example in orange and teal. Use **Locate in bind** to examine the same geometry in the reference pose. A clip can have no body contacts and still contain folded or overstretched fabric.
   - To correct weight changes over a whole part, return to **Reference** and open **Smooth skin weights**. Select a part in Placement or keep Entire garment. With a linked clip, **Only motion issues** limits smoothing to self-intersections and edges stretched beyond 1.5 times their length in the reference pose. Influence fades to zero after six mesh edges and respects frozen vertices, weight locks and the selected part boundary. The app scans the complete clip before and after the edit. The proposal must reduce the total number of self-intersections or peak stretch without increasing either metric, the total number of body crossings, peak depth or unknown samples. Uncheck the option to smooth the selection without a clip check. Review the result with **Scan motion**. One Undo reverses all passes.
   - To fix a contact in motion, pause on the affected frame and select **Edit paused pose**. Use **Sculpt pose** with Move, Inflate, Deflate or Smooth. The app maps the stroke back to the reference shape and checks it by replaying the frame. Weights stay fixed. All clips will see the change. Undo and Redo work between compatible weighted edits. Moving to another frame exits pose editing.
   - To try a correction over the linked clip, return to **Reference** and choose **Refine from** followed by the clip name. This runs up to three smoothing passes over the reference and the full LBS clip. A final local pass can slide a trapped point along the reference surface when a moving limb pushes the cloth in the opposite direction. The proposal reports body crossings, garment self-intersections, peak sampled depth, ambiguous samples and peak edge stretch. An increase in the total number of garment self-intersections over the clip rejects a pass. Inspect individual frames for local changes. Compare **Before** and choose **Accept** or **Discard**. Inspect other motions and the final Unreal result separately.
   - **Scale by axis** adjusts a panel or garment along its local axes. Use Y for length before rotation.
   - Optional **Body mask** opens a 1024 × 1024 UV editor. Paint black only under fabric. White keeps the skin visible. Toggle **Preview mask** to compare in motion. Hiding the garment reveals the original body. Preview keeps border triangles conservatively. Export always includes a nonempty mask, even with preview off. Use Clear to remove it. Only binary 8-bit grayscale PNGs are supported. New captures include the separate Body needed to check the UVs against Full Body. Recapture older profiles if the UV check fails.
   - To carry the fit across matching bodies, use **Project → Fit selected sizes**. Register each target and its own clip with the same clip name as the source. Check the transfer range first. Select up to seven additional profiles with matching surface indices, UVs and working skeleton. Choose a parent folder for a new set of independent projects. The original stays open. Read `Fit.txt`, open the numbered projects and review their motion individually. The run preserves frozen points, locks and lining links, clears temporary matching poses and recomputes weights. A disconnected island fully weighted to one bone moves as a rigid unit.
3. In **Project**, enter a short garment name. For a single source, keep the current project as size 01. For a generated set open its `Size01/project.assdrip` and choose **Load size set** with `sizes.adsizes`. The app checks every member’s identity when staging. To combine manually fitted projects, use **Add saved size** with up to seven more projects and their own matching clips. Each must use the same original garment, material files and working skeleton. Use the same mask on all sizes or leave all unmasked. The list applies to the current staging session. Use **Select test project** to select the same `.uproject`. The integration test builds LOD 0 with one cloth asset per size, one resizable outfit and one wardrobe item. Unreal calculates new weights, including rigid assignments.
4. In the paired editor choose **Tools > AssDrip > Build pending test job**. If several jobs are waiting, run the exact command from the desktop job report in the editor Python console. The output lives under `/Game/AssDrip/Builds`. In AssDrip use **Project → Open UE result** and select the reported `result.json`.
5. Check the resulting `WI_` in MetaHuman Creator on a working copy. Keep the native dependencies together, including the outfit, cloth, meshes, materials, textures and source body. The editor plugin supports authoring. The wardrobe item uses the native UE pipeline.

A **staged** result still needs fit, material, motion, resizing, assembly and independent reuse checks. The desktop LBS preview can differ from the final engine result. This preview build has not passed release qualification.

## Mesh processing

AssDrip uses meshopt-pure 1.3.0 for compressed meshes and lighter working copies.

MIT License

Copyright (c) 2016-2026 Arseny Kapoulkine (meshoptimizer, gltfpack, clusterlod)
Copyright (c) 2018-2021 Johannes Kuhlmann (cgltf)
Copyright (c) 2018-2021 Richard Knight (fast_obj)
Copyright (c) 2020 Nick Klingensmith (micro_ply)
Copyright (c) 2020-2023 Micha Mettke (sdefl)
Copyright (c) 2026 meshopt-pure contributors (Rust port)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
