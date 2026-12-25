import test from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { splitHint } from "../src/split.ts";
import { placementMatrix, validPlacement } from "../src/placement.ts";
import {
  selectionFor,
  switchZone,
  dressHem,
  suggest,
  initialSelection,
} from "../src/zones.ts";
test("single shoe targets the wearer's foot while prebuilt pairs keep both", () => {
  assert.deepEqual([...selectionFor("Footwear", "right")], [-11, -12]);
  assert.deepEqual([...selectionFor("Footwear", "left")], [11, 12]);
  assert.equal(selectionFor("Footwear", "pair").size, 4);
  assert.deepEqual(selectionFor("Shirt", "left"), selectionFor("Shirt"));
});
test("hem follows lowest selected area and mirror is optional", () => {
  const initial = selectionFor("Dress");
  assert.equal(dressHem(initial, "Dress", false), 0.226);
  const longer = switchZone(initial, 11, true);
  assert.equal(dressHem(longer, "Dress", false), 0.052);
  assert.ok(longer.has(-11));
  assert.equal(dressHem(switchZone(longer, 11, false), "Dress", false), 0.052);
  assert.equal(dressHem(switchZone(longer, 11, true), "Dress", false), 0.226);
  assert.equal(dressHem(longer, "Dress", true), null);
  assert.equal(dressHem(longer, "Top", false), null);
  assert.equal(dressHem(new Set(), "Dress", false), null);
});
test("keep size preserves off-centre source dimensions and targets the selected side", () => {
  const geo = new T.BufferGeometry();
  geo.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      [0, 0, 0, 0, 2, 0, 0.5, 0.9, 0, -0.5, 0.9, 0],
      3,
    ),
  );
  geo.computeBoundingBox();
  const box = new T.Box3(new T.Vector3(-1, 0, -1), new T.Vector3(1, 1, 1));
  const p = suggest(geo, box, new Set([7]), true);
  assert.equal(p.scale, 1);
  assert.equal(p.translation_mm[0], 500);
  assert.equal(suggest(geo, box, new Set([-7]), false).translation_mm[0], -500);
});

import { initialStyle, patternFor } from "../src/zones.ts";
test("fit uses the chosen cut, sleeve length and trouser legs", () => {
  const arms = selectionFor("Jacket");
  assert.equal(initialStyle("wool_jacket_23"), "Jacket");
  assert.equal(initialStyle("camo jeans"), "Pants");
  assert.equal(initialStyle("a", true), "Dress");
  assert.equal(patternFor(arms, "Jacket", false).cut, "sleeves");
  assert.equal(patternFor(arms, "Jacket", true), null);
  const cropped = patternFor(switchZone(arms, 6, true), "Jacket", false);
  assert.ok(cropped.cuff > patternFor(arms, "Jacket", false).cuff);
  assert.equal(patternFor(switchZone(arms, 6, false), "Jacket", false), null);
  const pants = selectionFor("Pants");
  assert.equal(patternFor(pants, "Pants", false).cut, "legs");
  assert.equal(patternFor(pants, "Pants", false).low, 0.052);
  assert.equal(patternFor(pants, "Pants", false).matchRise, true);
  assert.equal(patternFor(pants, "Pants", false, false).matchRise, false);
  assert.equal(patternFor(pants, "Pants", true), null);
  assert.equal(patternFor(pants, "Pants", false).turns, 0);
  assert.equal(initialStyle("04_Trousers"), "Pants");
  for (const style of ["Pants", "Jacket", "Top", "Skirt"]) {
    const areas = selectionFor(style);
    assert.equal(patternFor(areas, style, false, true, 2).turns, 2);
    assert.equal(patternFor(areas, style, true, true, 2), null);
  }
  const high = patternFor(switchZone(pants, 3, true), "Pants", false);
  assert.equal(high.matchRise, false);
  assert.equal(high.high, 0.693);
  assert.equal(
    patternFor(switchZone(pants, 11, true), "Pants", false).low,
    0.075,
  );
  assert.equal(patternFor(selectionFor("Hat"), "Hat", false), null);
});

test("outfit pieces select the appropriate fitter, including side-facing formal shirts", () => {
  for (const [file, kind] of [
    ["03_Shirt", "Shirt"],
    ["02_Jacket", "Jacket"],
    ["05_Tie", "Tie"],
    ["06_Fedora", "Hat"],
    ["07_Oxford", "Footwear"],
    ["Armor_Boots", "Footwear"],
    ["Dress_Shoe_Left", "Footwear"],
    ["Armor_Glove", "Gloves"],
    ["Hood_Armor", "Hood"],
    ["Back_Pack", "Backpack"],
    ["Waistcoat", "Vest"],
    ["Denim Jeans Skirt", "Skirt"],
    ["Full_Outfit", "Full body"],
    ["Ring", "Accessories"],
    ["Diamond_Necklace", "Accessories"],
    ["Shoulder Bag", "Accessories"],
    ["04_Trousers", "Pants"],
    ["T-shirt", "Top"],
  ]) {
    assert.equal(initialStyle(file), kind);
    assert.ok(selectionFor(kind).size);
  }
  assert.equal(
    patternFor(selectionFor("Shirt"), "Shirt", false).cut,
    "sleeves",
  );
});

import { setupHint, defaultAnchor } from "../src/zones.ts";
test("clear garment names keep their cut at extreme aspect ratios and after renaming", () => {
  const tall = new T.BoxGeometry(0.35, 1.4, 0.25);
  const wide = new T.BoxGeometry(1.2, 0.4, 0.2);
  tall.computeBoundingBox();
  wide.computeBoundingBox();
  const dress = setupHint("Layer 3", false, tall, "EveningDress02.glb");
  assert.equal(dress.kind, "Dress");
  assert.equal(dressHem(selectionFor(dress.kind), dress.kind, false), 0.226);
  for (const geometry of [tall, wide]) {
    const top = setupHint("Cotton_Tank_Top", false, geometry);
    assert.equal(top.kind, "Top");
    assert.equal(
      patternFor(selectionFor(top.kind), top.kind, false).cut,
      "upper",
    );
    assert.equal(setupHint("T-Shirt", false, geometry).kind, "Shirt");
  }
  assert.equal(
    setupHint("Tank_top", false, tall, "EveningDress.glb").kind,
    "Top",
  );
  assert.equal(setupHint("Mesh", false, tall).kind, "Full body");
  assert.equal(setupHint("Mesh", true, tall).kind, "Dress");
  assert.equal(setupHint("Mesh", false, wide).kind, "Jacket");
  wide.rotateY(Math.PI / 2);
  assert.equal(setupHint("Mesh", false, wide).kind, "Jacket");
  assert.equal(setupHint("CottonTop", false, wide).kind, "Top");
});

test("setup reads compound names, garment combinations and the wearer's side before a preview loads", () => {
  assert.equal(setupHint("Jeans_w_Tank").kind, "Full body");
  assert.equal(setupHint("Loose_T-Shirt + Pants").kind, "Full body");
  assert.equal(setupHint("Jeans_Jacket").kind, "Jacket");
  assert.equal(setupHint("DressPants").kind, "Pants");
  assert.equal(setupHint("SportTShirt04").kind, "Shirt");
  assert.equal(setupHint("LeftBoot02").side, "left");
  assert.equal(
    setupHint("Right Shoe", false, undefined, "LeftBoot.glb", false).side,
    "right",
  );
  assert.equal(
    setupHint("LeftBoot02", false, undefined, "", true).side,
    "pair",
  );
});

test("sleeve words select upper arms or forearms without changing the preset", () => {
  function cut(name) {
    const { kind, side } = setupHint(name);
    return patternFor(initialSelection(kind, side, name), kind, false);
  }
  assert.equal(cut("LongSleeveTShirt").cuff, 0.58);
  assert.equal(cut("ShortSleeveShirt").cuff, 0.677);
  assert.equal(cut("Everyday Tee").cuff, 0.677);
  assert.equal(cut("Sleeveless T-Shirt").cut, "upper");
  assert.equal(cut("Sleeveless jacket").cut, "upper");
  assert.equal(cut("Sleeveless jacket with tee").cut, "sleeves");
  assert.equal(cut("Long_sleeves_crop_top").cut, "sleeves");
  assert.equal(cut("CropTop").cut, "upper");
  assert.equal(cut("Jacket").cut, "sleeves");
});

test("bodice recovery uses a neutral cuff until a short sleeve is requested", () => {
  const bodice = selectionFor("Top");
  const short = switchZone(bodice, 5, true);
  const long = switchZone(short, 6, true);
  assert.equal(patternFor(bodice, "Top", false).cut, "upper");
  assert.equal(patternFor(bodice, "Top", false).cuff, 0.58);
  assert.equal(patternFor(short, "Top", false).cuff, 0.677);
  assert.equal(patternFor(long, "Top", false).cuff, 0.58);
  assert.equal(patternFor(bodice, "Top", true), null);
});

test("separate shoes, a pair, and a combined outfit get different starting areas", () => {
  const geometry = (xs, height = 1) => {
    const m = new T.BufferGeometry();
    m.setAttribute(
      "position",
      new T.Float32BufferAttribute(
        xs.flatMap((x) => [x, 0, 0, x, height, 0.1]),
        3,
      ),
    );
    m.computeBoundingBox();
    return m;
  };
  assert.equal(
    setupHint("sneakers", false, geometry([-1, -0.2, 0.2, 1])).side,
    "pair",
  );
  assert.equal(setupHint("boot", false, geometry([-1, 0, 1])).side, "right");
  assert.equal(
    setupHint("T-shirt", false, geometry([-0.5, 0, 0.5])).kind,
    "Shirt",
  );
  const tee = initialSelection("Shirt", "pair", "T-shirt");
  assert(tee.has(5) && tee.has(-5) && !tee.has(6) && !tee.has(-6));
  assert.equal(
    setupHint("Layer 3", false, undefined, "Left_Boot.glb").side,
    "left",
  );
  assert.equal(
    setupHint("Layer 3", false, undefined, "Left_Boot.glb").kind,
    "Footwear",
  );
  assert.equal(
    setupHint("gloves", false, geometry([-1, 0, 1]), "", true).side,
    "pair",
  );
  assert.equal(
    setupHint("gloves", false, geometry([-1, -0.5, 0.5, 1]), "", false).side,
    "right",
  );
  assert.equal(
    setupHint("jeans_w_tank", false, geometry([-1, 0, 1], 4)).kind,
    "Full body",
  );
  assert.equal(initialStyle("cyberpunk_hood"), "Hood");
  assert.equal(defaultAnchor("Backpack", new Set()), "spine_05");
  assert.equal(
    defaultAnchor("Backpack", new Set(), ["spine_03", "spine_05"]),
    "spine_03",
  );
  assert.equal(defaultAnchor("Backpack", new Set(), ["spine_05"]), "spine_05");
  assert.equal(defaultAnchor("Glasses", new Set()), "head");
  assert.equal(defaultAnchor("Gloves", new Set([-7])), "hand_r");
  assert.equal(defaultAnchor("Gloves", new Set([-7, 7])), "");
  assert.equal(
    defaultAnchor("Footwear", selectionFor("Footwear", "left")),
    "foot_l",
  );
});
test("manual area placement puts a hat above the eyes, glasses in front and a pack behind the torso", () => {
  const body = new T.BufferGeometry().setAttribute(
    "position",
    new T.Float32BufferAttribute(
      [
        0, 0, 0, 0, 1.8, 0, -0.08, 1.7, -0.08, 0.08, 1.7, 0.1, -0.16, 1.2,
        -0.12, 0.16, 1.2, 0.12,
      ],
      3,
    ),
  );
  body.computeBoundingBox();
  const box = new T.Box3().setFromCenterAndSize(
    new T.Vector3(5, 2, -3),
    new T.Vector3(0.22, 0.12, 0.18),
  );
  function area(kind, multiplier = 1, keep = false) {
    const item = new T.Box3(
      box.min.clone().multiplyScalar(multiplier),
      box.max.clone().multiplyScalar(multiplier),
    );
    const p = suggest(body, item, selectionFor(kind), keep, kind);
    assert.ok(validPlacement(p));
    return item.applyMatrix4(placementMatrix(p));
  }
  const hat = area("Hat"),
    glasses = area("Glasses"),
    pack = area("Backpack");
  assert.ok(hat.min.y > glasses.getCenter(new T.Vector3()).y);
  assert.ok(hat.max.y > body.boundingBox.max.y);
  assert.ok(glasses.max.z >= 0.1 && glasses.getCenter(new T.Vector3()).z > 0);
  assert.ok(pack.min.z < -0.12 && pack.max.z < 0);
  for (const kind of ["Hood", "Backpack"]) {
    const normal = area(kind),
      large = area(kind, 1e6);
    assert.ok(normal.min.distanceTo(large.min) < 1e-10);
    assert.ok(normal.max.distanceTo(large.max) < 1e-10);
    assert.ok(
      area(kind, 1, true)
        .getSize(new T.Vector3())
        .distanceTo(box.getSize(new T.Vector3())) < 1e-10,
    );
  }
});
test("manual placement preserves source proportions across units and offsets", () => {
  const m = new T.BufferGeometry();
  m.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      [0, 0, 0, 0.06, 1.13, 0.08, -0.06, 1.3, -0.08, 0, 1.7, 0],
      3,
    ),
  );
  m.computeBoundingBox();
  const center = new T.Vector3(1, 2, 3);
  const box = new T.Box3().setFromCenterAndSize(
    center,
    new T.Vector3(0.8, 0.5, 0.3),
  );
  const a = suggest(m, box, selectionFor("Jacket"), false, "Jacket");
  const b = suggest(
    m,
    new T.Box3(
      box.min.clone().multiplyScalar(1000),
      box.max.clone().multiplyScalar(1000),
    ),
    selectionFor("Jacket"),
    false,
    "Jacket",
  );
  assert.ok(Math.abs(b.scale * 1000 - a.scale) < 1e-10);
  assert.ok(
    new T.Vector3(...a.translation_mm).distanceTo(
      new T.Vector3(...b.translation_mm),
    ) < 1e-8,
  );
});

test("Place on area seats a low neckline and both sleeve caps at the arm roots", () => {
  const mesh = (points) => {
    const g = new T.BufferGeometry().setAttribute(
      "position",
      new T.Float32BufferAttribute(points, 3),
    );
    g.computeBoundingBox();
    return g;
  };
  const body = mesh([0, 0, 0, 0, 1.8, 0, -0.1, 1.2, -0.12, 0.1, 1.2, 0.12]);
  const joints = {
    upperarm_l: [0.16, 1.44, -0.02],
    upperarm_r: [-0.16, 1.44, -0.02],
  };
  const selection = selectionFor("Shirt");
  const points = [];
  for (const sign of [-1, 1]) {
    points.push(sign * 0.5, 0.96, -0.05);
    points.push(sign * 0.06, 1.275, 0.15, sign * 0.06, 1.08, -0.15);
    // The right sleeve is narrower. Both shoulders share a depth span
    // from -0.12 to -0.04 m despite their different centres.
    for (const y of [1.3, 1.2])
      for (const z of [-0.12, sign > 0 ? -0.04 : -0.06])
        points.push(sign * 0.19, y, z);
  }
  const shirt = mesh(points);
  function place(source, keep, inverse) {
    const bounds = source.boundingBox.clone();
    if (inverse) bounds.applyMatrix4(inverse);
    return suggest(
      body,
      bounds,
      selection,
      keep,
      "Shirt",
      source,
      joints,
      inverse,
    );
  }
  const baseline = (g, keep = false) =>
    suggest(body, g.boundingBox, selection, keep, "Shirt", g);
  for (const keep of [false, true]) {
    const p = place(shirt, keep);
    const original = baseline(shirt, keep);
    assert.equal(p.scale, original.scale);
    assert.equal(p.translation_mm[0], original.translation_mm[0]);
    assert.deepEqual(p.degrees, original.degrees);
    const transform = placementMatrix(p);
    const neck = new T.Vector3(0, 1.275, 0).applyMatrix4(transform);
    const cap = new T.Vector3(0.19, 1.3, -0.08).applyMatrix4(transform);
    assert.ok(Math.abs(neck.y - 1.44) < 1e-6);
    assert.ok(Math.abs(cap.z + 0.02) < 1e-6);
  }
  // Source units, source origin and a saved translation/scale must not
  // change which part of the garment is measured.
  const p = place(shirt, false);
  const prior = new T.Matrix4().makeScale(1.3, 0.7, 0.8).setPosition(1, 2, 3);
  const reopened = place(
    shirt.clone().applyMatrix4(prior),
    false,
    prior.clone().invert(),
  );
  const mm = place(shirt.clone().scale(1000, 1000, 1000), false);
  for (const other of [reopened, mm])
    assert.ok(
      new T.Vector3(...other.translation_mm).distanceTo(
        new T.Vector3(...p.translation_mm),
      ) < 0.001,
    );
  const ordinary = shirt.clone();
  ordinary.attributes.position.setY(1, 1.3);
  const oneSide = shirt.clone();
  for (let i = 3; i < 7; i++) oneSide.attributes.position.setZ(i, 0.04);
  const sparse = mesh([
    ...points.slice(0, 18),
    ...points.slice(21),
    ...points.slice(9, 12),
  ]);
  sparse.setAttribute(
    "point",
    new T.Float32BufferAttribute(
      [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 3],
      1,
    ),
  );
  for (const g of [ordinary, oneSide, sparse])
    assert.deepEqual(place(g, false), baseline(g));
  assert.deepEqual(
    suggest(body, shirt.boundingBox, selection, false, "Shirt", shirt, {
      upperarm_l: joints.upperarm_l,
    }),
    baseline(shirt),
  );
});

test("separated gloves along depth and a sleeved outfit use their own setup", () => {
  const m = new T.BufferGeometry();
  m.setAttribute(
    "position",
    new T.Float32BufferAttribute(
      [-0.3, 0, -1, 0.3, 1, -0.3, -0.3, 1, 0.3, 0.3, 0, 1],
      3,
    ),
  );
  m.computeBoundingBox();
  assert.deepEqual(setupHint("combat_gloves", false, m), {
    kind: "Gloves",
    side: "pair",
  });
  const set = selectionFor("Full body");
  assert.equal(patternFor(set, "Full body", false).cut, "outfit");
  assert.equal(patternFor(switchZone(set, 5, false), "Full body", false), null);
});

test("offer separated variants with a clear gap, keep connected hats whole", () => {
  const m = new T.BufferGeometry();
  function hint(depth) {
    m.setAttribute(
      "position",
      new T.Float32BufferAttribute(
        [-1, 0, -2, 1, 1, -depth, -1, 0, depth, 1, 1, 2, 0, 0, 2],
        3,
      ),
    );
    m.computeBoundingBox();
    return setupHint("military_hat", false, m);
  }
  assert.equal(hint(1).split, 2);
  assert.equal(hint(0.06).split, undefined);
});

test("off-centre split uses the empty interval and counts faces on each side", () => {
  for (const axis of [0, 1, 2]) {
    const across = (axis + 1) % 3;
    const points = [0, 1, 1, 3, 3, 10, 9].map((v, i) =>
      new T.Vector3()
        .setComponent(axis, v)
        .setComponent(across, i % 2)
        .toArray(),
    );
    const g = new T.BufferGeometry();
    g.setAttribute("position", new T.Float32BufferAttribute(points.flat(), 3));
    g.setIndex([0, 1, 2, 3, 4, 5, 4, 5, 6]);
    g.computeBoundingBox();
    assert.equal(setupHint("Panel", false, g).split, axis);
    const split = splitHint(g);
    assert.ok(split.plane > 1 && split.plane < 3);
    assert.deepEqual([split.below, split.above], [1, 2]);
    g.setIndex([0, 1, 2, 3, 4, 5, 4, 5, 6, 1, 2, 4]);
    assert.equal(splitHint(g), undefined);
  }
});

test("small or equally plausible off-centre gaps never suggest a cut", () => {
  for (const spans of [
    [
      [0, 1],
      [4, 6],
      [9, 10],
    ],
    [
      [0, 1],
      [1.1, 10],
    ],
  ]) {
    const g = new T.BufferGeometry();
    g.setAttribute(
      "position",
      new T.Float32BufferAttribute(
        spans.flatMap(([a, b]) => [0, a, 0, 1, a, 0, 0, b, 0]),
        3,
      ),
    );
    g.computeBoundingBox();
    assert.equal(splitHint(g), undefined);
  }
});
