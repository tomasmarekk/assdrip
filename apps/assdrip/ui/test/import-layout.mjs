import assert from "node:assert/strict";
export async function checkImportScreens({ open, button, measure, capture }) {
  const path = "WI_SpinaAbito.glb";
  const offer = {
    offer: "This mesh has 624810 triangles and 384000 points.",
    original: true,
    geometry: true,
  };
  const page = await open({
    name: "Sample",
    pieces: [],
    dirty: false,
    outfits: [],
    fixture: { offer },
  });
  const drop = async (value) => {
    await page.evaluate(
      ({ path, value }) => {
        window.stub.offer = value;
        window.dropFile(path);
      },
      { path, value },
    );
    await page.locator(".py-dialog").waitFor();
  };
  const shot = async (id, box, entries) => {
    await measure(id, {
      ".py-dialog": box,
      ...Object.fromEntries(
        Object.entries(entries).map(([name, [y, h]]) => [
          name,
          [box[0] + 25, y, box[2] - 50, h],
        ]),
      ),
    });
    const actions = {
      10.01: [761, 682, 73, 36, 842, 162],
      10.02: [730, 630, 73, 36, 811, 162],
      10.03: [736, 613, 73, 36, 817, 156],
      10.04: [855, 641, 118, 36],
    }[id];
    await measure(id, {
      ".importActions > button": actions.slice(0, 4),
      ...(actions.length > 4
        ? {
            ".importActions > button:last-child": [
              actions[4],
              actions[1],
              actions[5],
              36,
            ],
          }
        : {}),
    });
    await capture(id);
  };
  const click = (name) => button(name).click();
  await page.locator(".stage canvas").waitFor();
  await drop(offer);
  assert(await page.getByRole("radio", { name: /Full detail/ }).isChecked());
  await page.getByText("Working copy", { exact: true }).click();
  await shot("10.01", [411, 237, 618, 500], {
    ".importFile": [339, 20],
    ".importOption": [373, 56],
    ".importOption+.importOption": [443, 56],
    ".importTarget": [513, 24],
    ".importTarget+.segments": [551, 36],
    ".segments+p": [601, 40],
  });
  assert.equal(
    await page.locator(".importFile").innerText(),
    path + "  ·  624,810 triangles",
  );
  await click("50,000");
  await page.evaluate(() => {
    window.stub.hold = "add";
    window.stub.progress = { stage: "Preparing textures", count: 64 };
  });
  await click("Import working copy");
  await page.getByText("64%").waitFor();
  await shot("10.04", [442, 279, 556, 417], {
    ".importProgress": [415, 85],
    ".importProgress+.summaryRow": [514, 36],
    ".summaryRow+.summaryRow": [564, 36],
  });
  assert.deepEqual(await page.evaluate(() => window.actions.at(-1).quality), {
    mode: "copy",
    target: 50000,
  });
  await click("Cancel import");
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  assert(await page.evaluate(() => window.stub.stopped));
  await page.evaluate(() => {
    delete window.stub.hold;
    delete window.stub.stopped;
  });
  const texture = {
    offer: "Textures need 621 MiB when decoded.",
    geometry: true,
    original: false,
  };
  await drop(texture);
  await shot("10.02", [442, 289, 556, 396], {
    ".importTextures": [425, 40],
    ".importTarget": [479, 24],
    ".importTarget+.segments": [517, 36],
    ".summaryProperty": [567, 22],
  });
  assert.equal(await page.getByRole("radio").count(), 0);
  await click("Cancel");
  await drop({ ...texture, geometry: false });
  assert.equal(await page.locator(".importTarget").count(), 0);
  await page.getByText("No simplification").waitFor();
  await page.getByText("Reduced for this copy").waitFor();
  await page.keyboard.press("Escape");
  // Texture reduction can also require a static repair. The backend
  // reports the combined explanation under the texture offer.
  const mixed = {
    offer: "Remove 3 zero-area triangles and unused points. " + texture.offer,
    geometry: false,
    textures: true,
    repair: false,
    original: false,
  };
  await drop(mixed);
  await page.getByText(mixed.offer, { exact: true }).waitFor();
  await page.getByText("No simplification").waitFor();
  await page.getByText("Reduced for this copy").waitFor();
  assert.equal(await page.getByText("Original geometry").count(), 0);
  assert.equal(await page.locator(".importTarget").count(), 0);
  assert.equal(await page.getByRole("radio").count(), 0);
  assert(await button("Import working copy").isEnabled());
  await click("Cancel");
  await drop({
    offer: "Remove 3 zero-area triangles and unused points.",
    repair: true,
    textures: false,
    geometry: false,
    original: false,
  });
  await page.getByText("Prepare a static copy").waitFor();
  await page.getByText(/Remove 3 zero-area/).waitFor();
  await page.getByText("No simplification").waitFor();
  await page.getByText("Original resolution").waitFor();
  assert.equal(await page.locator(".importTarget").count(), 0);
  await click("Cancel");
  await drop({
    offer: "This mesh has 2750000 triangles and 1290000 points.",
    geometry: true,
    textures: false,
    original: false,
  });
  await page.getByText("Reduce mesh detail").waitFor();
  await page.getByText("Original resolution").waitFor();
  assert(await button("250,000").isEnabled());
  await click("Cancel");
  await drop({
    offer: "Over 2,000,000 triangles. Split this mesh before import.",
    dense: true,
  });
  await shot("10.03", [442, 306, 556, 362], {
    ".importLimit": [462, 56],
    ".importLimit+.infoBox": [532, 40],
  });
  await click("Choose another file");
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => window.calls.at(-1)), "pick");
  await drop(offer);
  await click("Import full detail");
  await page.waitForFunction(
    () => window.actions.at(-1)?.quality?.mode === "original",
  );
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions.filter((a) => a.quality).map((a) => a.quality),
    ),
    [{ mode: "copy", target: 50000 }, { mode: "original" }],
  );

  const editor = await open({
    name: "Sample",
    pieces: [
      {
        name: "02_Jacket",
        sourceName: "02_Jacket.glb",
        weighted: true,
        fit: true,
        detail: 100,
      },
    ],
    outfits: [],
    dirty: false,
  });
  await editor.locator(".layer").first().click();
  const panel = editor
    .locator(".layerPanelToggle")
    .filter({ hasText: "Mesh detail" });
  await panel.click();
  const slider = editor.getByRole("slider", { name: "Mesh detail" });
  const apply = button("Apply detail");
  assert(await apply.isDisabled());
  await editor.getByText("02_Jacket.glb", { exact: true }).waitFor();
  await slider.press("Home");
  await click("Reset");
  assert.equal(await slider.inputValue(), "100");
  await slider.evaluate((node) => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    ).set.call(node, 75);
    node.dispatchEvent(new Event("input", { bubbles: true }));
    node.dispatchEvent(new Event("change", { bubbles: true }));
    node.blur();
  });
  await editor.getByText("75%", { exact: true }).waitFor();
  await click("Preview");
  assert(await apply.isEnabled());
  await measure("10.11", {
    ".right .panelHeading": [1104, 64, 336, 73],
    ".meshDetail > .summaryProperty": [1124, 153, 296, 22],
    ".meshDetail > .summaryProperty + .summaryProperty": [1124, 187, 296, 22],
    ".meshDetail .layerAmount": [1124, 221, 296, 52],
    ".meshDetail output": [1375, 222, 45, 26],
    ".meshDetail .layerAmount + .summaryProperty": [1124, 285, 296, 22],
    ".meshDetail .infoBox": [1124, 319, 296, 72],
    ".meshDetail .equal button": [1124, 405, 144, 32],
    ".meshDetail .equal button:last-child": [1276, 405, 144, 32],
    ".meshDetail + .panelFooter button": [1124, 746, 296, 36],
    ".meshDetail + .panelFooter button:last-child": [1124, 790, 296, 32],
  });
  await capture("10.11");
  await click("Cancel");
  assert.equal(
    await editor.evaluate(() =>
      window.actions.some((a) => a.type === "detail"),
    ),
    false,
  );
  await panel.click();
  assert.equal(await slider.inputValue(), "100");
  await slider.press("ArrowLeft");
  await apply.click();
  await panel.waitFor();
  assert.match(await panel.innerText(), /99%/);
  assert.deepEqual(await editor.evaluate(() => window.actions.at(-1)), {
    type: "detail",
    id: "piece-0",
    revision: 0,
    value: 99,
  });

  const setup = await open({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    outfits: [],
  });
  await setup.locator(".layer").click();
  await setup.locator(".fitActions button").first().click();
  await setup.locator(".setupFooter button:last-child:enabled").waitFor();
  await measure("10.08", {
    ".customizeFit": [1124, 566, 296, 38],
    ".areaHelp": [1124, 616, 296, 40],
    ".setupFooter button:last-child": [1124, 746, 296, 36],
    ".setupFooter button:first-child": [1124, 790, 296, 32],
  });
  await click("Body areas & options");
  await button("Position & fit").waitFor();
  await setup.locator(".fitting .py-spinner").waitFor({ state: "detached" });
  await measure("10.09", {
    ".fitMethod": [1124, 170, 296, 36],
    ".areaSummary": [1124, 218, 296, 216],
    ".areaSummary .areas": [1139, 229, 82, 194],
    ".areaTarget": [1235, 257.5, 170, 137],
    ".areaSummary + .py-choice": [1124, 446, 296, 32],
    ".directionTitle": [1124, 490, 296, 24],
    ".fitTurns": [1124, 526, 296, 36],
    ".fitTurns + .py-choice": [1124, 574, 296, 32],
    ".setupFooter button:last-child": [1124, 746, 296, 36],
    ".setupFooter button:first-child": [1124, 790, 296, 32],
  });
  await capture("10.09");
  await button("Screen left Forearm").click();
  assert.equal(
    await button("Screen right Forearm").getAttribute("aria-pressed"),
    "false",
  );
  await button("Screen left Forearm").click();
  await click("0°");
  await setup.waitForFunction(() => window.stub.lastCut?.turns === 4);
  await click("270°");
  await setup.waitForFunction(() => window.stub.lastCut?.turns === 7);
  await click("Auto");
  await setup.waitForFunction(() => window.stub.lastCut?.turns === 0);
  await click("Change garment type");
  await click("Body areas & options");
  await click("Position & fit");
  await button("Preview fit").waitFor();
  await click("Body area");
  await button("Position & fit").waitFor();
  await setup.getByText("Keep source size", { exact: true }).click();
  await button("Translate").waitFor();
  assert(
    await setup.getByRole("checkbox", { name: "Keep source size" }).isChecked(),
  );

  const empty = await open({
    name: "Sample",
    profile: null,
    pieces: [{ name: "Jacket" }],
    outfits: [],
  });
  await empty.locator(".layer").click();
  await empty.locator(".fitActions button").first().click();
  await button("Position garment").waitFor();
  assert(await button("Auto fit").isDisabled());
  await measure("10.10", {
    ".fitMethod": [1124, 170, 296, 36],
    ".missingTarget .infoBox": [1124, 218, 296, 56],
    ".missingTarget > button": [1124, 286, 296, 32],
    ".missingTarget h3": [1124, 330, 296, 24],
    ".missingTarget p": [1124, 366, 296, 40],
    ".setupFooter button:last-child": [1124, 746, 296, 36],
    ".setupFooter button:first-child": [1124, 790, 296, 32],
  });
  await capture("10.10");
  await click("Position garment");
  const x = empty.locator(".fitting .axes input").first();
  await x.fill("34");
  await x.press("Tab");
  await click("Save placement");
  await empty.locator(".fitActions").waitFor();
  assert.equal(await empty.evaluate(() => window.actions.at(-1).type), "place");
  assert.deepEqual(
    await empty.evaluate(() => window.actions.at(-1).placement.translation_mm),
    [34, 0, 0],
  );
  assert.equal(
    await empty.evaluate(() => window.calls.includes("dress_preview")),
    false,
  );
  await empty.locator(".fitActions button").first().click();
  await click("Choose a character");
  await empty.locator(".py-dialog").waitFor();

  const jacket = await open({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    outfits: [],
    fixture: { blocked: 14 },
  });
  await jacket.locator(".layer").click();
  await jacket.locator(".fitActions button").first().click();
  await click("Position & fit");
  await click("Review blocked openings");
  await measure("10.06", {
    ".meshReview .infoBox": [1124, 170, 296, 95],
    ".meshReview .meshChoice": [1124, 277, 296, 56],
    ".meshReview .meshChoice + .meshChoice": [1124, 345, 296, 56],
    ".meshReview > button:last-child": [1124, 413, 296, 32],
    ".meshReview + .panelFooter button": [1124, 746, 296, 36],
    ".meshReview + .panelFooter button:last-child": [1124, 790, 296, 32],
  });
  await capture("10.06");
  await click("Keep original");
  await button("Preview fit").waitFor();
  assert.equal(
    await jacket.evaluate(() =>
      window.actions.some((a) => a.type === "openCopy"),
    ),
    false,
  );
  await click("Review blocked openings");
  await click("Fit open copy");
  await jacket.waitForFunction(
    () => window.actions.at(-1)?.type === "openCopy",
  );
  assert.equal(await jacket.evaluate(() => window.actions.at(-1).expected), 14);

  const vest = await open({
    name: "Sample",
    pieces: [{ name: "Vest", sourceName: "Vest.glb", faces: 230 }],
    outfits: [],
    fixture: {
      blocked: {
        count: 2,
        regions: ["Armholes"],
        percent: 2.15,
        triangles: [
          [-0.2, 1.2, 0],
          [-0.15, 1.28, 0],
          [-0.2, 1.2, 0.1],
          [0.2, 1.2, 0],
          [0.15, 1.28, 0],
          [0.2, 1.2, 0.1],
        ],
      },
    },
  });
  await vest.locator(".layer").click();
  await vest.locator(".fitActions button").first().click();
  await click("Position & fit");
  await click("Review blocked openings");
  const warning = vest.locator(".meshReview .infoBox");
  assert.match(await warning.innerText(), /Armholes/);
  assert.match(await warning.innerText(), /2 triangles.*2\.15%/);
  assert.match(
    await vest.locator(".fitting .panelHeading").innerText(),
    /3 \/ 3/,
  );
  await click("Inspect area 1 of 2");
  await click("Inspect area 2 of 2");
  await click("Return to overview");
  await button("Frame mesh").waitFor();
  await vest.locator(".meshReview .meshChoice").first().click();
  assert.match(await warning.innerText(), /Select the copy/);
  await click("Continue with original");
  assert.equal(
    await vest.evaluate(() =>
      window.actions.some((a) => a.type === "openCopy"),
    ),
    false,
  );
  await click("Review blocked openings");
  await click("Fit open copy");
  await vest.waitForFunction(() => window.actions.at(-1)?.type === "openCopy");
  const copy = await vest.evaluate(() => window.actions.at(-1));
  assert.equal(copy.expected, 2);
  assert.equal(copy.request.pattern.cut, "upper");
  assert.equal(copy.request.autoRange, true);
  assert.equal(copy.distance, 85);

  const split = await open({
    name: "Sample",
    profile: null,
    pieces: [{ name: "Set", faces: 2, canSeparate: true }],
    outfits: [],
    fixture: { split: true },
  });
  await split.locator(".layer").click();
  await split.locator(".fitActions button").first().click();
  await click("Review mesh");
  await click("Separate items");
  await measure("10.07", {
    ".meshReview p": [1124, 170, 296, 40],
    ".meshChoice": [1124, 222, 296, 56],
    ".meshChoice+.meshChoice": [1124, 290, 296, 56],
    ".meshChoice+.meshChoice+.meshChoice": [1124, 358, 296, 56],
    ".meshReview .equal button": [1124, 428, 144, 32],
    ".meshReview .equal+.equal button:last-child": [1276, 476, 144, 32],
    ".meshReview + .panelFooter button": [1124, 746, 296, 36],
    ".meshReview + .panelFooter button:last-child": [1124, 790, 296, 32],
  });
  await split.waitForFunction(
    () => document.querySelectorAll(".meshThumb img").length === 3,
  );
  assert.equal(
    await split
      .locator(".meshThumb img")
      .evaluateAll((images) => new Set(images.map((img) => img.src)).size),
    3,
  );
  await capture("10.07");
  for (const side of ["Front", "Left", "Right", "Back"])
    await split
      .locator(".meshReview")
      .getByRole("button", { name: side, exact: true })
      .click();
  await split.locator(".meshChoice").last().click();
  await click("Fit selected item");
  await button("Position garment").waitFor();
  assert.equal(
    await split.evaluate(() =>
      window.actions.some((a) => a.type === "extractItem"),
    ),
    false,
  );
  await click("Separate items");
  await split.locator(".meshChoice").nth(1).click();
  await click("Fit selected item");
  await split.waitForFunction(
    () => window.actions.at(-1)?.type === "extractItem",
  );
  assert.deepEqual(await split.evaluate(() => window.actions.at(-1)), {
    type: "extractItem",
    id: "piece-0",
    revision: 0,
    axis: 0,
    positive: true,
  });
  const vertical = await open({
    name: "Sample",
    profile: null,
    pieces: [{ name: "Panel", faces: 2, canSeparate: true }],
    outfits: [],
    fixture: { split: "vertical" },
  });
  await vertical.locator(".layer").click();
  await vertical.locator(".fitActions button").first().click();
  await click("Review mesh");
  await click("Separate items");
  await vertical.waitForFunction(
    () => document.querySelectorAll(".meshThumb img").length === 3,
  );
  await vertical.getByRole("button", { name: /Upper item/ }).click();
  await click("Fit selected item");
  await vertical.waitForFunction(
    () => window.actions.at(-1)?.type === "extractItem",
  );
  assert.deepEqual(await vertical.evaluate(() => window.actions.at(-1)), {
    type: "extractItem",
    id: "piece-0",
    revision: 0,
    axis: 1,
    positive: true,
  });

  const parts = await open({
    name: "Sample",
    profile: null,
    pieces: [
      {
        name: "Jacket and mannequin",
        faces: 2,
        canSeparate: true,
        materials: ["Mannequin", "Unused", "Jacket"].map((name) => ({
          name,
          color: [0.5, 0.5, 0.5],
          roughness: 0.6,
          metallic: 0,
          base: null,
          normal: null,
          orm: null,
        })),
      },
    ],
    outfits: [],
    fixture: { split: "materials" },
  });
  await parts.locator(".layer").click();
  await parts.locator(".fitActions button").first().click();
  await click("Review mesh");
  await click("Choose parts by material");
  const confirm = button("Create selected copy");
  assert(await confirm.isDisabled());
  assert.equal(await parts.locator(".meshChoice").count(), 2);
  await parts.locator(".meshChoice").first().click();
  await click("Frame selection");
  await click("Show original");
  assert(await confirm.isDisabled());
  await click("Show selection");
  await capture("material-parts");
  await click("Clear");
  assert(await confirm.isDisabled());
  await parts
    .locator(".meshReview")
    .getByRole("button", { name: /Jacket/ })
    .click();
  await click("Back");
  await click("Choose parts by material");
  assert(await confirm.isDisabled());
  await parts.locator(".meshChoice").first().click();
  await confirm.click();
  await parts.waitForFunction(
    () => window.actions.at(-1)?.type === "extractItem",
  );
  assert.deepEqual(await parts.evaluate(() => window.actions.at(-1)), {
    type: "extractItem",
    id: "piece-0",
    revision: 0,
    slots: [2],
  });
}
