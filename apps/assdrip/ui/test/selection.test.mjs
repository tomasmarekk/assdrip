import test from "node:test";
import assert from "node:assert/strict";
import {
  countLabel,
  visibleSelection,
  exportLayers,
} from "../src/selection.ts";

test("skip hidden unweighted originals and incomplete combinations by default", () => {
  const pieces = [
    { visible: false, weighted: false },
    { visible: true, weighted: true },
    { visible: true, weighted: true },
  ];
  const outfits = [
    { name: "All", layers: [0, 1, 2] },
    { name: "Worn", layers: [1, 2] },
  ];
  const s = { pieces, outfits };
  const visible = exportLayers(s);
  assert.equal(visible.visibleOnly, true);
  assert.deepEqual(visible.layers, pieces.slice(1));
  assert.deepEqual(visible.outfits, [outfits[1]]);
  assert.equal(exportLayers(s, false).layers.length, 3);
  pieces[0].weighted = true;
  assert.equal(exportLayers(s).visibleOnly, false);
  assert.equal(exportLayers(s, true).visibleOnly, true);
  pieces.forEach((p) => (p.visible = false));
  assert.equal(exportLayers(s, true).canChoose, false);
  assert.equal(exportLayers(s, true).visibleOnly, false);
});

const item = (path, kind = "MetaHumanWardrobeItem") => ({
  path,
  name: path.split("/").at(-1),
  kind,
});
const a = item("/Game/A/WI_Vest"),
  b = item("/Game/B/WI_Vest");
const shirt = item("/Game/Other/Shirt", "SkeletalMesh");
const cloth = item("/Game/A/CA_Vest", "ChaosClothAsset");

test("selecting a filtered group retains the first wearer and other folders", () => {
  const bodies = [
    item("/Game/MH_A", "MetaHumanCharacter"),
    item("/Game/MH_B", "MetaHumanCharacter"),
  ];
  const selection = visibleSelection(
    [bodies[0]],
    [bodies[1].path],
    ["MetaHumanCharacter"],
  );
  assert.equal(selection.all, false);
  assert.deepEqual(selection.toggle(), [bodies[1].path, bodies[0].path]);
});

test("clearing visible wardrobe items retains other tabs and individually selected source meshes", () => {
  const types = ["MetaHumanWardrobeItem"];
  const initial = [shirt.path, b.path, cloth.path];
  const group = visibleSelection([a, b, cloth], initial, types);
  assert.equal(group.count, 2);
  assert.deepEqual(group.toggle(), [...initial, a.path]);
  const filtered = visibleSelection([a], group.toggle(), types);
  assert.equal(filtered.all, true);
  assert.deepEqual(filtered.toggle(), initial);
  assert.deepEqual(visibleSelection([], initial, types).toggle(), initial);
});

test("import summaries distinguish one character and one garment", () => {
  assert.equal(countLabel(1, "character"), "1 character");
  assert.equal(countLabel(1, "garment"), "1 garment");
  assert.equal(countLabel(0, "garment"), "0 garments");
  assert.equal(countLabel(15, "wardrobe item"), "15 wardrobe items");
});
