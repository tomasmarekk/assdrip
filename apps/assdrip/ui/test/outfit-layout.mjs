import assert from "node:assert/strict";
export async function checkOutfitScreens({ open, button, measure, capture }) {
  const slot = {
    color: [1, 1, 1],
    roughness: 0.25,
    metallic: 0.8,
    base: null,
    normal: null,
    orm: null,
  };
  const base = {
    name: "Sample",
    fixture: { swatches: [0xffcfb777] },
    dirty: false,
    clip: { identity: "walk", name: "Walk", frames: 121, fps: 30 },
    pieces: [
      { name: "Shirt", fit: true, weighted: true },
      {
        name: "Jacket",
        movement: 1,
        fit: true,
        weighted: true,
        materials: [
          { ...slot, name: "Outer fabric", base: 0 },
          { ...slot, name: "Buttons" },
        ],
        layering: {
          enabled: true,
          thicknessMm: 2,
          tuckIn: true,
          tuckStrength: 25,
          pushOut: true,
          outward: 80,
          inward: 25,
        },
      },
    ],
    outfits: [],
  };
  let page = await open(base);
  const inspect = async (id, boxes) => {
    await measure(
      id,
      Object.fromEntries(
        Object.entries(boxes).map(([name, [y, h]]) => [
          name,
          [1124, y, 296, h],
        ]),
      ),
    );
    await capture(id);
  };
  const popup = async (id, box, anchors) => {
    await page.locator(".py-dialog").waitFor();
    await measure(id, { ".py-dialog": box, ...anchors });
    await capture(id);
  };
  await page.locator(".layer").filter({ hasText: "Jacket" }).click();
  await button("Fabric preview").click();
  await button("Materials").click();
  const color = page.getByLabel("Hex color", { exact: true });
  await color.fill("#12ZZ");
  await inspect("13.03", {
    ".tintValue": [287, 40],
    ".finishEditor [role=alert]": [339, 56],
    ".finishEditor > button": [407, 32],
  });
  assert(await button("Apply materials").isDisabled());
  await color.press("Escape");
  assert.equal(await color.inputValue(), "#FFFFFF");
  await color.fill("#011203");
  await page.locator(".finishEditor .py-select-trigger").click();
  await page.getByRole("option").filter({ hasText: "Buttons" }).click();
  await button("Brass tint").click();
  assert.equal(await color.inputValue(), "#A18964");
  await page.getByText(/2 slots edited/).waitFor();
  await inspect("13.02", {
    ".finishEditor .py-select-trigger": [201, 38],
    ".tintChips": [287, 36],
    ".tintValue": [335, 40],
    ".finishFactor": [387, 52],
    ".finishFactor + .finishFactor": [451, 52],
    ".finishEditor > button": [515, 32],
    ".finishEditor > p": [559, 20],
  });
  await color.fill("#1X");
  assert(await button("Apply materials").isDisabled());
  await color.press("Escape");
  await measure("13.04", {
    ".panelFooter button": [1124, 746, 296, 36],
    ".panelFooter button:last-child": [1124, 790, 296, 32],
  });
  const layers = page.locator(".segments button").last();
  await layers.click();
  const confirm = page.locator(".py-dialog");
  await popup("13.04", [452, 310, 536, 354], {
    ".pendingMaterials": [477, 466, 486, 56],
    ".pendingMaterials + button": [477, 536, 486, 32],
    ".pendingMaterials ~ .dialogActions button:first-child": [
      717, 609, 110, 36,
    ],
    ".pendingMaterials ~ .dialogActions button:last-child": [835, 609, 128, 36],
  });
  await button("Keep editing").click();
  await confirm.waitFor({ state: "detached" });
  assert.equal(await color.inputValue(), "#A18964");
  await layers.click();
  await confirm.getByRole("button", { name: "Apply materials" }).click();
  await confirm.waitFor({ state: "detached" });
  await page.waitForFunction(() =>
    window.actions.some(
      (a) => a.type === "setMaterials" && Object.keys(a.finishes).length === 2,
    ),
  );
  await page.locator(".layerOptions").waitFor();
  await button("Materials").click();
  await color.fill("#114477");
  await layers.click();
  await button("Discard preview").click();
  await page.locator(".layerOptions").waitFor();
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "setMaterials").length,
    ),
    1,
  );
  await page.locator(".layerOptions > .py-choice").click();
  await page.getByText("Excluded from spacing").waitFor();
  await inspect("13.06", {
    ".layerOptions > .py-choice": [245, 32],
    ".layerOptions .infoBox": [289, 56],
    ".layerOptions .dialogItem": [357, 56],
    ".panelFooter button": [786, 36],
  });
  await page.locator(".layerOptions > .py-choice").click();
  await page.locator(".layerTuning").waitFor();
  await page.locator(".spacingSettings > .py-choice").click();
  await inspect("13.07", {
    ".spacingSettings .infoBox": [245, 56],
    ".spacingSettings .summaryProperty": [313, 22],
    ".spacingSettings .summaryProperty + .summaryProperty": [347, 22],
    ".panelFooter button": [746, 36],
    ".panelFooter button:last-child": [790, 32],
  });
  await button("Enable spacing").click();
  await page.locator(".layerTuning").waitFor();
  assert.equal(
    await page.locator(".spacingToggle").getAttribute("aria-pressed"),
    "true",
  );

  const parts = ["Shoes", "Hat", "Tie", "Pants", "Shirt", "Jacket", "Gloves"];
  const pieces = parts.map((name) => ({ name, weighted: true, fit: true }));
  const suit = { name: "Suit", layers: [0, 1, 2, 3, 4, 5, 6] };
  page = await open({
    ...base,
    pieces: pieces.map((p, i) => ({ ...p, visible: i !== 6 })),
    outfits: [suit],
  });
  const picker = () => page.locator(".outfitPicker").click();
  await picker();
  await button("Save current combination").click();
  const field = page.getByLabel("Outfit name", { exact: true });
  await field.fill("suit");
  assert(await button("Save combination").isDisabled());
  await field.fill("Evening suit");
  await popup("13.08", [380, 192, 680, 590], {
    ".outfitGrid": [405, 366, 630, 120],
    ".outfitGrid .outfitThumb": [405, 366, 98, 98],
    ".dialog .py-field": [405, 538, 630, 40],
    ".outfitSummary": [405, 630, 630, 56],
  });
  assert.equal(await page.locator(".outfitGrid > div").count(), 6);
  await button("Save combination").click();
  await page.getByText("Evening suit", { exact: true }).last().waitFor();
  assert.deepEqual(await page.evaluate(() => window.actions.at(-1)), {
    type: "saveOutfit",
    name: "Evening suit",
  });
  page = await open({
    ...base,
    pieces,
    outfits: [
      suit,
      { name: "Shirt and tie", layers: [2, 4] },
      { name: "Without fedora", layers: [0, 2, 3, 4, 5, 6] },
    ],
  });
  await picker();
  await popup("13.09", [442, 250, 556, 474], {
    ".outfitRows .asset": [467, 386, 506, 56],
    ".outfitRows .asset:last-child": [467, 526, 506, 56],
    ".outfitRows + button": [467, 596, 506, 32],
  });
  await button("Remove Suit from saved outfits").click();
  await button("Remove outfit").waitFor();
  await popup("13.11", [442, 333, 556, 308], {
    ".outfitSummary": [467, 489, 506, 56],
    ".dialogActions button:last-child": [853, 586, 120, 36],
  });
  await button("Cancel").click();
  assert.equal(await page.locator(".outfitRows .asset").count(), 3);
  await button("Remove Suit from saved outfits").click();
  await button("Remove outfit").click();
  await page.waitForFunction(
    () => document.querySelectorAll(".outfitRows .asset").length === 2,
  );
  await button("Wear").click();
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  assert.deepEqual(await page.evaluate(() => window.actions.slice(-2)), [
    { type: "forgetOutfit", name: "Suit" },
    { type: "wear", name: "Shirt and tie" },
  ]);
  assert.equal(await page.locator(".layer").count(), 7);
  page = await open({
    ...base,
    pieces: [{ name: "Shirt", visible: false }, { name: "Jacket" }],
  });
  await picker();
  await popup("13.10", [442, 316, 556, 342], {
    ".outfitSingle": [467, 452, 506, 56],
    ".dialog .infoBox": [467, 522, 506, 40],
  });
  assert(await button("Save combination").isDisabled());
  await button("Back to layers").click();
}
