import assert from "node:assert/strict";
export async function checkExportScreens({ open, button, measure, capture }) {
  let page;
  const click = (name) => button(name).click();
  const pieces = [
    "Jacket",
    "Tie",
    "Shirt",
    "Trousers",
    "Fedora",
    "Left shoe",
    "Right shoe",
  ].map((name) => ({ name, fit: true, weighted: true }));
  const file = "C:/Test/Sample.uproject";
  const init = async ({
    connected = true,
    items = pieces,
    fixture = {},
  } = {}) => {
    page = await open({
      name: "Sample · Suit",
      pieces: items,
      dirty: false,
      profile: {
        name: "Sample",
        hash: "sample",
        skin: false,
        bones: 1,
        boneNames: ["root"],
        faces: 1,
        project: connected ? file : null,
        canConnect: true,
      },
      clip: { name: "Walk", identity: "walk", frames: 121, fps: 30 },
      outfits:
        items.length === 7
          ? [{ name: "Suit", layers: pieces.map((_, i) => i) }]
          : [],
      peers: [{ hash: "second", asset: "/Game/Second" }],
      fixture: {
        project: file,
        engine: "C:/UE_5.9",
        presets: { names: ["Sample B"], installation: "C:/UE_5.9" },
        size: "C:/Test/Second/wardrobe.adwardrobe",
        export: "C:/Result",
        exchange: "C:/Meshes",
        ...fixture,
      },
    });
    await click("Export");
  };
  const screen = async (id, rect, boxes) => {
    await measure(id, { ".py-dialog": rect, ...boxes });
    await capture(id);
  };
  const native = () => click("Create Unreal project");
  const dialog = () => page.locator(".py-dialog");
  await init({
    items: pieces.map((p, i) => ({ ...p, movement: i < 2 ? 5 : 0 })),
    fixture: {
      reject: "publish",
      reason: "Size 3 · Jacket · A different movement map was found.",
    },
  });
  await click("Continue");
  await dialog().getByText("Include editable AssDrip files").click();
  await screen("16.02", [393, 175, 654, 624], {
    ".projectPath": [418, 311, 604, 38],
    ".exportCheck": [418, 363, 604, 32],
    ".exportMore": [418, 499, 604, 36],
    ".exportPreset": [418, 549, 604, 38],
    ".py-dialog .infoBox": [418, 647, 604, 56],
  });
  await dialog().locator(".projectPath").last().click();
  await dialog().getByText("Visible layers together").click();
  await screen("16.03", [442, 238, 556, 498], {
    ".exportOption": [467, 374, 506, 56],
    ".exportOption[aria-pressed=true]": [467, 444, 506, 56],
    ".py-dialog .infoBox": [467, 584, 506, 56],
  });
  await page.getByLabel("Wear one garment").selectOption("piece-2");
  await click("Use combination");
  await click("Other characters");
  await click("Select all");
  await click("Done");
  await click("Add saved size");
  await click("Add saved size");
  await page.evaluate(
    () => (window.stub.size = "C:/Test/Third/wardrobe.adwardrobe"),
  );
  await click("Add saved size");
  await screen("16.06", [400, 223, 640, 528], {
    ".exportRow": [425, 359, 590, 56],
    ".py-dialog .infoBox": [425, 615, 590, 40],
  });
  await click("Use 3 sizes");
  await native();
  await dialog().getByText("Size 03 needs attention").waitFor();
  await screen("16.07", [442, 285, 556, 404], {
    ".exportRow": [467, 421, 506, 56],
    ".py-dialog .infoBox": [467, 491, 506, 56],
  });
  const request = await page.evaluate(() =>
    window.actions.find((a) => a.type === "publish"),
  );
  assert.equal(request.active, "piece-2");
  assert.equal(request.editable, true);
  assert.deepEqual(request.wearers, ["second"]);
  assert.equal(request.sizes.length, 2);
  await click("Remove");
  await click("Use 2 sizes");
  await init({
    items: pieces.map((p, i) => ({
      ...p,
      weighted: i > 1,
      opacityReview: i === 0,
    })),
  });
  await click("Continue");
  await native();
  await screen("16.04", [442, 285, 556, 404], {
    ".exportRow": [467, 421, 506, 56],
    ".py-dialog .dialogActions": [443, 615, 554, 73],
  });
  await dialog()
    .getByRole("button", { name: /Transfer missing weights/ })
    .click();
  await native();
  await screen("16.08", [442, 283, 556, 408], {
    ".exportRow": [467, 439, 506, 56],
    ".exportCheck": [467, 509, 506, 32],
    ".py-dialog .infoBox": [467, 555, 506, 40],
  });
  assert.ok(await button("Create Unreal project").isDisabled());
  await dialog().getByText("Use the opaque preview for this export").click();
  await native();
  assert.equal(
    await page.evaluate(
      () => window.actions.find((a) => a.type === "publish").opaque,
    ),
    true,
  );
  await init({ connected: false });
  await click("Continue");
  await dialog().locator(".projectPath").first().click();
  await dialog().locator(".projectPath").last().click();
  await screen("16.05", [442, 281, 556, 412], {
    ".projectPath": [467, 437, 506, 38],
    ".py-dialog .infoBox": [467, 541, 506, 56],
  });
  await click("Connect wardrobe");
  assert.equal(
    await page.evaluate(
      () => window.actions.find((a) => a.type === "reconnect").project,
    ),
    file,
  );
  const collection = {
    status: "staged",
    project: file,
    characters: ["Sample"],
    wardrobe: ["Suit"],
    sizes: 1,
    editable: true,
  };
  await init({
    fixture: {
      hold: "publish",
      progress: { stage: "Preparing Wardrobe Items", count: 4 },
      collection,
    },
  });
  await click("Continue");
  await dialog().getByText("Include editable AssDrip files").click();
  await native();
  await dialog().getByText("4 of 7").waitFor();
  await screen("16.10", [442, 279, 556, 417], {
    ".exportProgress": [467, 415, 506, 85],
    ".py-dialog .summaryRow": [467, 514, 506, 36],
  });
  await page.evaluate(() => window.stub.finish());
  await button("Show project in Explorer").waitFor();
  await screen("16.11", [385, 273, 670, 428], {
    ".exportRow": [410, 409, 620, 56],
    ".py-dialog .infoBox": [410, 549, 620, 56],
  });
  await init({
    fixture: {
      collection: {
        status: "skeletal",
        folder: "C:/Meshes",
        meshes: pieces.map((p) => ({ name: p.name, file: p.name + ".fbx" })),
        bones: 1,
      },
    },
  });
  await dialog().getByText("Skeletal meshes (.fbx)").click();
  await click("Continue");
  await screen("16.09", [442, 248, 556, 478], {
    ".projectPath": [467, 384, 506, 38],
    ".exportCheck": [467, 436, 506, 32],
    ".summaryProperty": [467, 482, 506, 22],
    ".py-dialog .infoBox": [467, 590, 506, 40],
  });
  await click("Save FBX folder");
  await button("Show files in Explorer").waitFor();
  await screen("16.12", [442, 301, 556, 372], {
    ".py-dialog .summaryRow": [467, 437, 506, 36],
    ".py-dialog .infoBox": [467, 537, 506, 40],
  });
  assert.equal(await dialog().getByText("7 meshes").count(), 1);
  await init({ items: [], connected: false });
  await screen("16.13", [442, 310, 556, 354], {
    ".exportRow": [467, 466, 506, 56],
    ".py-dialog .dialogActions": [443, 590, 554, 73],
  });
}
