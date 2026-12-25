import assert from "node:assert/strict";

export async function checkCharacterScreens({
  open,
  button,
  measure,
  capture,
  dialog,
}) {
  const empty = {
    name: "",
    pieces: [],
    outfits: [],
    profile: null,
    dirty: false,
    saved: null,
  };
  const cards = ["One", "Two", "Three", "Four"].map((name) => ({
    name: "MHC_" + name,
    hash: name,
    height_cm: 170,
    engine: "5.9",
  }));
  const starter = { installation: "UE_5.9", names: ["Ada", "Ben"] };
  const welcome = {
    ".onboard .tileIcon": [694, 290, 52, 52],
    ".onboard h1": [null, 360, null, 36],
    ".onboard p": [470, 414, 500, 40],
    ".startActions button:first-child": [null, 481, null, 36],
    ".dropArea": [422, 544, 596, 90],
    ".onboard > button:last-child": [null, 652, null, 32],
  };
  const engine = async () => button("Create from Unreal presets").click();
  let page = await open({
    ...empty,
    fixture: {
      hold: "start",
      reject: "open",
      reason:
        "The revision folder referenced by wardrobe.adwardrobe is missing.",
    },
  });
  await page.locator(".onboard .py-progress").waitFor();
  await measure("06.01", {
    ".onboard .tileIcon": [694, 403.5, 52, 52],
    ".onboard .py-progress": [422, 565.5, 596, 5],
  });
  await capture("06.01");
  await page.evaluate(() => window.stub.finish());
  await page.locator(".dropArea").waitFor();
  await measure("06.02", {
    ...welcome,
    ".startActions button:first-child": [572, 481, 145, 36],
  });
  await capture("06.02");
  await page.evaluate(() => window.dropFile("invalid.txt"));
  await dialog("06.10", [442, 303, 556, 368], {
    ".summaryRow": [467, 439, 506, 36],
  });
  await page.evaluate(() => window.dropFile("broken.adwardrobe"));
  await dialog("06.09", [442, 328, 556, 318], {
    ".infoBox": [467, 464, 506, 40],
  });
  await page.locator(".startActions button").first().click();
  await engine();
  await page.locator(".dialog .panelAction").waitFor();
  await dialog("07.01", [442, 308, 556, 358], {
    ".dialog .panelAction": [467, 444, 506, 56],
    ".infoBox": [467, 514, 506, 56],
  });
  page = await open({ ...empty, starter, cards, fixture: { hold: "capture" } });
  await button("Start with Ada").waitFor();
  await measure("06.03", {
    ...welcome,
    ".startActions button:first-child": [498, 481, 142, 36],
    ".startActions button:last-child": [801, 481, 141, 36],
  });
  await capture("06.03");
  await button("All characters").click();
  await dialog("06.04", [385, 221, 670, 533], {
    ".characterGrid": [410, 395, 620, 171],
    ".characterGrid button:first-child": [410, 395, 149, 171],
    ".characterPicker > .py-button": [410, 580, 620, 32],
  });
  await button("Start with Ada").click();
  await button("Cancel capture").waitFor();
  await measure("07.05", {
    ".py-dialog": [442, 278, 556, 418],
    ".summaryRow": [467, 414, 506, 36],
  });
  await capture("07.05");
  await button("Cancel capture").click();
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  await button("All characters").click();
  await engine();
  await button("More measurements").waitFor();
  const preset = {
    ".bodyStage": [260, 64, 844, 774],
    ".bodyStage canvas": [260, 64, 844, 774],
    ".bodyStage .viewLabel": [260, 750, 844, 88],
    ".bodyStage .camera": [587.5, 71, 181, 32],
    ".chooseMotion": [1281, 858, 139, 32],
    ".bodyForm .py-select-trigger": [1124, 153, 296, 38],
    ".bodyForm + .panelFooter button:first-child": [1124, 746, 296, 36],
  };
  const parameters = (names, y, gap) =>
    Object.fromEntries(
      names.map((name, i) => [
        '.measure .range[aria-label="' + name + '"]',
        [1124, y + i * gap, 296, 20],
      ]),
    );
  await measure("07.02", {
    ...preset,
    ".bodyForm .presetName .py-field": [1124, 201, 296, 40],
    ".measureHeading": [1124, 251, 296, 24],
    ".measure .py-range-track": [1130, 315, 284, 20],
    ...parameters(
      ["Height", "Chest", "Waist", "Hip", "Across Shoulder", "Inseam"],
      315,
      62,
    ),
    ".bodyForm > button:last-child": [1124, 657, 296, 32],
  });
  await capture("07.02");
  await page.setViewportSize({ width: 970, height: 640 });
  await page.locator(".bodyForm > button:last-child").scrollIntoViewIfNeeded();
  assert(
    await page
      .locator(".bodyForm")
      .evaluate((el) => el.scrollWidth === el.clientWidth),
  );
  await button("More measurements").click();
  await page.setViewportSize({ width: 1440, height: 910 });
  await measure("07.03", {
    ...preset,
    ".measureHeading": [1124, 203, 296, 24],
    ...parameters(["Fat", "Masculine/Feminine", "Muscularity"], 269, 64),
    ".bodyForm .infoBox": [1124, 547, 296, 56],
  });
  await capture("07.03");
  await button("Back").click();
  await page.evaluate(() => (window.stub.previewError = "Preview offline"));
  await page.locator(".measureField input").first().fill("175");
  await page.keyboard.press("Enter");
  await button("Retry preview").waitFor();
  assert(await button("Create Ada").isDisabled());
  await measure("07.04", {
    ...preset,
    ".bodyForm .infoBox": [1124, 255, 296, 79],
    ".bodyForm > .py-button": [1124, 346, 296, 32],
  });
  await capture("07.04");
  await page.evaluate(() => delete window.stub.previewError);
  await button("Retry preview").click();
  await button("More measurements").waitFor();
  assert.equal(
    await page.locator(".measureField input").first().inputValue(),
    "175",
  );
  await button("Reset Height").click();
  await button("Reset Height").waitFor({ state: "detached" });
  await button("My characters").click();
  await button("Cancel").click();

  const populated = {
    name: "Sample",
    pieces: [{ name: "Shirt", fit: true, weighted: true }],
    cards,
    outfits: [],
    dirty: true,
    saved: null,
    clip: { identity: "sample", name: "Walk", frames: 121, fps: 30 },
  };
  page = await open({
    ...populated,
    fixture: {
      wardrobe: "test",
      reject: "save",
      reason:
        "Choose a writable folder or close the other editor using this wardrobe.",
    },
  });
  await page.locator(".layer").waitFor();
  const save = () => button("Save wardrobe (Ctrl+S)").click();
  await save();
  await dialog("06.05", [442, 272, 556, 430], {
    ".dialogItem": [467, 408, 506, 56],
    ".folderChoice": [467, 478, 506, 38],
    ".summaryProperty": [467, 530, 506, 22],
    ".infoBox": [467, 566, 506, 40],
  });
  await button(
    "Save an editable copy with the body and available preview textures",
  ).click();
  await dialog("06.06", [442, 276, 556, 422], {
    ".summaryRow": [467, 412, 506, 36],
    ".infoBox": [467, 562, 506, 40],
  });
  await button(
    "Save an editable copy with the body and available preview textures",
  ).click();
  await button("Choose new folder").click();
  await page.locator(".viewportFeedback.saved").waitFor();
  assert.equal(
    await page.evaluate(() => window.actions.at(-1).type),
    "saveCopy",
  );
  assert.equal(await page.getByLabel("Unsaved changes").count(), 1);
  await button("Dismiss").click();
  await save();
  await button("Choose folder").click();
  await button("Choose another folder").waitFor();
  await dialog("06.08", [442, 333, 556, 308], {
    ".summaryProperty": [467, 469, 506, 22],
  });
  await button("New character").click();
  await button("Use MHC_One").click();
  await dialog("06.07", [442, 320, 556, 334], {
    ".dialogItem": [467, 456, 506, 56],
  });
  const body = () => page.locator(".characterCard .person").click();
  await body();
  await dialog("07.06", [390, 210, 660, 554], {
    ".characterGrid": [415, 384, 610, 168],
    ".characterPicker .dialogItem": [415, 566, 610, 56],
  });
  await body();
  await button("Use MHC_One").click();
  await dialog("07.07", [442, 291, 556, 392], {
    ".summaryProperty": [467, 447, 506, 22],
  });
  await page.evaluate(() =>
    Object.assign(window.stub, {
      reject: "switch",
      reason:
        "Different body topology or bone order. The current wardrobe is unchanged.",
    }),
  );
  await body();
  await button("Use MHC_One").click();
  await button("Refit without saving").click();
  await button("Choose another body").waitFor();
  await dialog("07.10", [442, 343, 556, 288], {
    ".infoBox": [467, 479, 506, 56],
  });
  const profile = {
    name: "Sample",
    hash: "One",
    bones: 1,
    boneNames: ["root"],
    skin: false,
    faces: 1,
  };
  page = await open({
    ...populated,
    profile: { ...profile, canRefreshAppearance: true },
  });
  await page.locator(".layer").waitFor();
  await body();
  await dialog("07.08", [442, 285, 556, 404], {
    ".dialogItem": [467, 421, 506, 56],
    ".infoBox": [467, 491, 506, 56],
  });
  page = await open({
    ...empty,
    profile,
    cards: [{ ...cards[0], reference: true }],
  });
  await page.locator(".referenceOverview").waitFor();
  await measure("07.09", {
    ".referenceOverview .row": [1124, 153, 296, 32],
    ".referenceOverview .infoBox": [1124, 265, 296, 72],
    ".panelFooter button": [1124, 786, 296, 36],
  });
  await capture("07.09");

  page = await open({
    ...empty,
    name: "Sample",
    clip: populated.clip,
    profile: { ...profile, hair: true },
  });
  await button("Appearance").click();
  const common = {
    ".displayPanel .person": [1124, 153, 296, 56],
    ".displayPanel h3": [1124, 221, 296, 24],
    ".displayPanel .py-choice": [1124, 257, 296, 32],
    ".displayPanel .py-choice:nth-of-type(2)": [1124, 301, 296, 32],
    ".panelFooter button": [1124, 786, 296, 36],
  };
  await measure("01.03", {
    ...common,
    ".displayPanel .summaryProperty": [1124, 345, 296, 22],
    ".displayPanel .dialogItem": [1124, 379, 296, 56],
    ".displayPanel .measure": [1124, 496, 296, 52],
  });
  await capture("01.03");
  await page.locator(".displayPanel .py-choice").last().click();
  await measure("01.04", {
    ...common,
    ".displayPanel .infoBox": [1124, 345, 296, 56],
    ".displayPanel .measure": [1124, 449, 296, 52],
  });
  await capture("01.04");
  await button("Back to inspector").click();
  await button("Hide body").click();
  await measure("01.05", {
    ".hiddenSummary": [1124, 153, 296, 32],
    ".displayPanel .infoBox": [1124, 197, 296, 72],
    ".displayPanel .py-choice": [1124, 281, 296, 32],
    ".panelFooter button": [1124, 786, 296, 36],
  });
  await capture("01.05");
  await page.locator(".displayPanel + .panelFooter button").click();
  await button("Lighting").click();
  await measure("01.06", {
    ".displayPanel .equal": [1124, 153, 296, 36],
    ".displayPanel .keyPair": [1124, 201, 296, 22],
    ".displayPanel .py-choice": [1124, 284, 296, 32],
    ".displayPanel .measure": [1124, 496, 296, 52],
    ".displayPanel .keyPair:last-child": [1124, 594, 296, 22],
    ".panelFooter button": [1124, 786, 296, 36],
  });
  await capture("01.06");
  await button("Back to inspector").click();
  await page.locator(".displayPanel").waitFor({ state: "detached" });

  page = await open({
    ...empty,
    profile: { ...profile, hair: true },
    pieces: [{ name: "Hat", fit: true, weighted: true }],
  });
  await button("Appearance").click();
  const tuck = page
    .locator(".displayPanel .py-choice")
    .filter({ hasText: "Tuck hair under hats" });
  await tuck.waitFor();
  await tuck.click();
  await page
    .locator(".displayPanel .py-choice")
    .filter({ hasText: "Hair and facial hair" })
    .click();
  await tuck.waitFor({ state: "detached" });

  page = await open({
    ...populated,
    profile,
    saved: "sample",
    fixture: { hold: "scene_data" },
  });
  await page.locator(".viewportFeedback.loading").waitFor();
  await measure("18.09", {
    ".viewportFeedback": [462, 673, 442, 87],
    ".feedbackContent": [525, 690, 318, 53],
    ".feedbackContent .py-progress": [525, 738, 318, 5],
  });
  await capture("18.09");
  await page.evaluate(() => window.stub.finish());
  await page
    .locator(".viewportFeedback.loading")
    .waitFor({ state: "detached" });
  await save();
  await page.locator(".viewportFeedback.saved").waitFor();
  await measure("18.08", {
    ".viewportFeedback": [462, 682, 442, 78],
    ".feedbackContent": [525, 699, 318, 44],
    ".viewportFeedback .tileIcon": [479, 704, 34, 34],
  });
  await capture("18.08");
  await button("Dismiss").click();
  assert.equal(await page.getByLabel("Unsaved changes").count(), 0);
  page = await open({ ...populated, profile, fixture: { noGpu: true } });
  await button("Retry").waitFor();
  await measure("18.10", {
    ".viewportFeedback": [462, 352, 442, 114],
    ".feedbackContent": [525, 369, 318, 80],
    ".feedbackContent button": [525, 417, 78, 32],
  });
  await capture("18.10");
  await page.evaluate(() => (window.stub.noGpu = false));
  await button("Retry").click();
  await page.locator(".viewportFeedback").waitFor({ state: "detached" });
  await page.waitForFunction(() => window.calls.includes("scene_data"));
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "start").length,
    ),
    1,
  );
  assert.equal(await page.getByLabel("Unsaved changes").count(), 1);
}
