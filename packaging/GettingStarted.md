# AssDrip for Windows

This local preview includes the native desktop app and its matching Unreal Editor plugin. Unzip the entire folder and keep it together. Use a Windows x64 machine with DirectX 12 and a matching Unreal Engine 5.9 installation with MetaHuman Creator Core Data. Check the exact changelist in `bundle.json`. Installations on a different engine build need a matching plugin build.

## Set up an authoring project

1. Start `assdrip.exe` and choose **Project → New Unreal project**. Pick the UE installation and a location for a new project folder. AssDrip checks the files and creates a project with its own plugin and MetaHuman rendering settings.
2. Open the new `.uproject` in the matching Unreal Editor. Wait for shader compilation and the Content Browser scan to finish. Run **Tools → AssDrip → Check project settings**.
3. Choose a character in **Tools → AssDrip → Body Presets**. To capture your own character, first put a copy in this project, save it and close the character editor. Select its MetaHuman Character asset in the Content Browser and use **Capture selected MetaHuman**.
4. In AssDrip, use **Add preset** or **Import My MetaHuman** to open the reported `profile.json`. Each capture creates a separate local profile. Keep the UE working assets and `Saved/AssDrip` together in this authoring project.
5. In UE, select a compatible Anim Sequence in the Content Browser and choose **Tools → AssDrip → Capture animation for last body** in the same editor session. Keep the reported `motion.json` path for preview.

## Make a test wardrobe item

1. Use **Import garment** to open an unskinned GLB, glTF, OBJ or FBX. Confirm the units, face direction and material report. Use the placement controls in the reference pose.
   - If the garment and body poses differ, enable **Match pose** first. Rotate local joints, mirror pairs and optionally save a profile-specific `.adpose`. Position the fabric over the posed body. Use **Return cloth to bind**, compare **Before**, then accept or discard the proposal. Accepted cloth uses provisional weights. Reshape and transfer again in the reference pose. Re-enable Match pose on the weighted mesh to inspect it.
2. Run fit, inspect the residuals and accept or discard the proposal. Transfer the weights and inspect the result. Unconnected panels can need explicit lining links. Attach the captured clip and inspect the garment in motion. Save your project.
   - In **Reference** open **Sculpt & paint**. Pick a part, adjust the radius in millimetres and drag on visible fabric. Move pulls a patch with the cursor. Inflate and Deflate follow surface normals. Smooth relaxes uneven patches. Freeze protects a region in blue. Thaw removes protection. Use Mirror X for symmetrical shapes.
   - After weight transfer, select **Weights** and search for a bone. Blue means zero influence, green means half and orange means full influence. Choose a target, paint or apply it directly to the selected vertex, then lock the value to preserve it on the next transfer. Esc cancels the stroke. Undo restores one stroke at a time.
   - Choose **Scan motion**. The orange graph tracks the deepest reliable local sample in each frame. Teal shows the number of crossing triangle pairs. Select **Worst** to jump to a finding, then **Locate in bind** to edit the same vertex in the reference pose. Home frames the whole scene. Repeat the scan to compare revisions. The check covers discrete LOD 0 samples. Open edges and locally ambiguous depths can leave unknowns.
   - **Scale by axis** adjusts a panel or garment along its local axes. Use Y for length before rotation.
   - Optional **Body mask** opens a 1024 × 1024 UV editor. Paint black only under fabric. White keeps the skin visible. Toggle **Preview mask** to compare in motion. Hiding the garment reveals the original body. Preview keeps border triangles conservatively. Export always includes a nonempty mask, even with preview off. Use Clear to remove it. Only binary 8-bit grayscale PNGs are supported. New captures include the separate Body needed to check the UVs against Full Body. Recapture older profiles if the UV check fails.
3. In **Project**, enter a short garment name and use **Select test project** to select the same `.uproject`. The current integration test uses one body, one LOD and one clip. Unreal calculates new weights for the parametric item, including rigid assignments.
4. In the paired editor choose **Tools → AssDrip → Build pending test job**. If several jobs are waiting, run the exact command from the desktop job report in the editor Python console. The output lives under `/Game/AssDrip/Builds`. In AssDrip use **Project → Open UE result** and select the reported `result.json`.
5. Check the resulting `WI_` in MetaHuman Creator on a working copy. Keep the native dependencies together, including the outfit, cloth, meshes, materials, textures and source body. The editor plugin supports authoring. The wardrobe item uses the native UE pipeline.

A **staged** result still needs fit, material, motion, resizing, assembly and independent reuse checks. The desktop LBS preview can differ from the final engine result. This preview build has not passed release qualification.
