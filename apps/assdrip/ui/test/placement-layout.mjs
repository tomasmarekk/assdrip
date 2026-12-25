import assert from "node:assert/strict";

export async function checkPlacementScreens({
  open,
  button,
  measure,
  capture,
}) {
  const click = (name) => button(name).click();
  let page;
  async function setup(piece = {}, contact = true) {
    page = await open({
      name: "Sample",
      pieces: [{ name: "Jacket", ...piece }],
      outfits: [],
      dirty: false,
      fixture: { contact },
      clip: piece.weighted
        ? { name: "Walk", identity: "walk", frames: 121, fps: 30 }
        : null,
    });
    await page.locator(".layer").click();
    await page.locator(".fitActions button").first().click();
    if (!piece.fit) {
      await click("Position & fit");
    }
    await button("Translate").waitFor();
  }
  const state = async (id, boxes) => {
    await page.locator(".panelHeading h2").first().click();
    await page.mouse.move(900, 600);
    await measure(id, {
      ".fitting .panelHeading .tileIcon": [1124, 82, 36, 36],
      ".setupFooter button:last-child": [1124, 746, 296, 36],
      ...boxes,
    });
    await capture(id);
  };
  const axis = (i) => page.locator(".poseControls .axis input").nth(i);
  const modes = (y) => ({
    ".placeModes": [1124, y, 296, 54],
    ".placeModes button:nth-child(2)": [1224.67, y, 94.67, 54],
  });
  await setup({ name: "Cyberpunk jacket" });
  await axis(1).fill("12");
  await axis(2).fill("-4");
  await axis(2).press("Tab");
  await page.locator(".poseActions").getByText("Undo").click();
  await page.locator(".poseActions").getByText("Redo").click();
  for (const [id, title] of [
    ["11.01", "Translate"],
    ["11.02", "Rotate"],
    ["11.03", "Scale"],
  ]) {
    await click(title);
    await state(id, {
      ...modes(170),
      ".modeHints": [1124, 236, 296, 22],
      ".poseControls h3": [1124, 270, 296, 24],
      ".poseControls .axis": [1124, 307, 93.33, 34],
      ".poseControls .axes:nth-of-type(4) .axis:last-child": [
        1326.66, 391, 93.33, 34,
      ],
      ".poseControls .uniform": [1124, 474, 296, 40],
      ".poseControls .py-choice": [1124, 526, 296, 32],
      ".poseActions button:first-child": [1124, 572, 144, 32],
    });
  }
  const scale = page.locator(".uniform input");
  await scale.fill("0");
  await scale.press("Tab");
  assert(await button("Preview fit").isDisabled());
  await state("11.04", {
    ...modes(170),
    ".uniform": [1124, 272, 296, 40],
    ".poseControls .invalid": [1124, 324, 296, 40],
    ".poseControls > button": [1124, 376, 296, 32],
  });
  await click("Reset scale");
  assert.equal(await axis(1).inputValue(), "12");
  await page.evaluate(() => {
    window.stub.fitCheck = {
      crossings: 1,
      inside: 2,
      uncertain: 3,
      depthMm: 6.4,
      marked: 2,
      triangles: [
        [-0.3, 0, 0],
        [0.3, 0, 0],
        [0, 1.8, 0],
        [0.23, 1.3, 0.12],
        [0.26, 1.32, 0.12],
        [0.25, 1.3, 0.13],
      ],
    };
  });
  await click("Preview fit");
  await click("Regular");
  await page.waitForFunction(() => window.stub.preview?.ease === 8);
  await state("11.07", {
    ".previewStatus": [1124, 153, 296, 32],
    ".fitReview .fitEase": [1124, 233, 296, 36],
    ".fitReview p": [1124, 281, 296, 60],
    ".fitReview .py-choice": [1124, 353, 296, 32],
    ".weightSearch": [1124, 441, 296, 52],
    ".fitReview > button": [1124, 505, 296, 32],
  });
  await button("Show clipping").waitFor();
  assert.match(
    await page.locator(".fitCheck").innerText(),
    /1 crossing face · 2 points inside · up to 6\.4 mm deep\. 3 points have uncertain depth\./,
  );
  assert.equal(await page.evaluate(() => window.stub.inspection.ease), 8);
  await click("Show clipping");
  await button("Hide clipping").waitFor();
  await capture("fit-check");
  await click("Inspect");
  await page.getByText("Area 1 of 2.", { exact: true }).waitFor();
  await click("Next area");
  await page.getByText("Area 2 of 2.", { exact: true }).waitFor();
  await click("Zoom out");
  await click("Hide clipping");
  await button("Show clipping").waitFor();
  // Jump directly to a contact, then invalidate it by changing the fit.
  await click("Inspect");
  await button("Next area").waitFor();
  await page.evaluate(() => {
    delete window.stub.fitCheck;
  });
  await click("Fitted");
  await page
    .getByText("No body clipping detected in this pose.", { exact: true })
    .waitFor();
  assert.equal(await button("Hide clipping").count(), 0);
  assert.equal(await button("Next area").count(), 0);
  await click("Regular");
  await page.waitForFunction(() => window.stub.inspection?.ease === 8);
  const search = page.locator(".weightSearch");
  assert.match(await search.locator("output").innerText(), /Auto .*300 mm/);
  await search.getByRole("slider").press("ArrowLeft");
  assert.doesNotMatch(await search.locator("output").innerText(), /Auto/);
  await click("Use auto");
  assert.match(await search.locator("output").innerText(), /Auto .*300 mm/);
  await click("Edit placement");
  assert.equal(await axis(2).inputValue(), "-4");
  await click("Preview fit");
  await page.getByText("Correct body clipping", { exact: true }).click();
  await page.waitForFunction(
    () => window.stub.preview?.pattern?.skipCorrection,
  );
  await page.evaluate(() => {
    window.stub.hold = "tailor";
    window.stub.progress = {
      stage: "Checking the fit and binding to the skeleton",
      count: 0,
    };
  });
  await click("Fit & wear");
  await button("Cancel fit").waitFor();
  await page
    .getByText("Checking the fit and binding to the skeleton")
    .waitFor();
  await measure("11.12", {
    ".py-dialog": [442, 311, 556, 353],
    ".fitProgress": [467, 447, 506, 85],
    ".fitProgress .py-progress": [479, 515, 482, 5],
    ".fitProgress+.summaryProperty": [467, 546, 506, 22],
    ".importActions button": [885, 609, 88, 36],
  });
  await capture("11.12");
  await click("Cancel fit");
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  await page.locator(".fitReview").waitFor();
  assert(await page.evaluate(() => window.stub.stopped));
  await page.evaluate(() => {
    window.stub.stopped = false;
    window.stub.hold = undefined;
  });
  await click("Fit & wear");
  await page.locator(".fitResult").waitFor();
  await page.mouse.move(900, 600);
  await measure("11.13", {
    ".fitResult .fitStatus": [1124, 153, 296, 32],
    ".fitResult .fitActions button:first-child": [1124, 197, 296, 56],
    ".fitResult .fitActions button:nth-child(2)": [1124, 265, 296, 56],
    ".fitResult .fitActions button:last-child": [1124, 333, 296, 56],
    ".fitResult > button": [1124, 401, 296, 32],
    ".fitResult+.panelFooter button:first-child": [1124, 746, 296, 36],
    ".fitResult+.panelFooter button:last-child": [1124, 790, 296, 32],
  });
  await capture("11.13");
  await click("Full inspector");
  await page.getByText("Fit and movement", { exact: true }).waitFor();
  const action = await page.evaluate(() => window.actions.at(-1));
  assert.equal(action.type, "tailor");
  assert.deepEqual(action.placement.translation_mm, [0, 12, -4]);
  assert.equal(action.ease, 8);
  assert.equal(action.pattern.skipCorrection, true);
  assert.equal(action.autoRange, true);
  assert(!action.placementOnly);

  page = await open({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await click("Self-position");
  await axis(0).fill("");
  await axis(0).pressSequentially("12");
  await click("Auto fit");
  await click("Position & fit");
  await axis(0).fill("27");
  await click("Garment type");
  await click("Shirt");
  await click("Position & fit");
  assert.equal(await axis(0).inputValue(), "0");
  await click("Garment type");
  await click("Jacket");
  await click("Position & fit");
  assert.equal(await axis(0).inputValue(), "27");
  await click("Garment type");
  await click("Self-position");
  assert.equal(await axis(0).inputValue(), "12");
  await page.locator(".poseActions").getByText("Undo").click();
  assert.equal(await axis(0).inputValue(), "0");
  await page.locator(".poseActions").getByText("Redo").click();
  assert.equal(await axis(0).inputValue(), "12");
  await click("Preview fit");
  await page.locator(".poseMethod select").selectOption("exact");
  await page.waitForFunction(() => window.stub.lastCut?.cut === "exact");
  await page.waitForFunction(
    () => window.stub.inspection?.pattern?.cut === "exact",
  );
  assert.deepEqual(
    await page.evaluate(() => window.stub.inspection.placement.translation_mm),
    [12, 0, 0],
  );
  await state("11.08", {
    ".fitReview h3": [1124, 170, 296, 24],
    ".poseMethod": [1124, 206, 296, 38],
    ".fitReview p": [1124, 256, 296, 40],
    ".weightSearch": [1124, 308, 296, 52],
    ".fitReview .infoBox": [1124, 372, 296, 56],
    ".fitReview > button": [1124, 440, 296, 32],
  });
  await click("Edit placement");
  assert.equal(await axis(0).inputValue(), "12");
  await click("Auto fit");
  await page.waitForFunction(
    () =>
      window.stub.lastCut?.cut === "sleeves" &&
      !window.stub.lastCut.skipCorrection,
  );
  await click("Self-position");
  await click("Preview fit");
  await page.waitForFunction(() => window.stub.lastCut?.cut === "exact");
  await click("Fit & wear");
  await page.locator(".fitActions").waitFor();
  assert.equal(
    await page.evaluate(() => window.actions.at(-1).pattern.cut),
    "exact",
  );
  assert.deepEqual(
    await page.evaluate(() => window.actions.at(-1).placement.translation_mm),
    [12, 0, 0],
  );
  await click("Start over");
  await click("Reset and reposition");
  await page.locator(".py-dialog").waitFor({ state: "detached" });
  await page.locator(".fitActions button").first().click();
  assert.equal(await axis(0).inputValue(), "12");
  await click("Preview fit");
  await page.waitForFunction(
    () =>
      window.stub.preview?.pattern?.cut === "exact" &&
      window.stub.preview.revision === 2,
  );
  assert.deepEqual(
    await page.evaluate(() => window.stub.preview.placement.translation_mm),
    [12, 0, 0],
  );

  // An unsupported area switches to manual placement. Changing category
  // must not silently return to Auto fit or forget the chosen hand.
  page = await open({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    profile: {
      name: "Sample",
      hash: "sample",
      skin: false,
      bones: 3,
      boneNames: ["root", "ring_01_l", "ring_01_r"],
      jointPositions: { ring_01_l: [0.35, 1, 0], ring_01_r: [-0.35, 1, 0] },
      faces: 1,
    },
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await click("Body areas & options");
  await button("Chest").press("Enter");
  await axis(0).fill("14");
  await page.getByLabel("Garment type").selectOption("Accessories");
  await page.getByLabel("Attach to").selectOption("ring_01_l");
  assert.equal(
    await button("Self-position").getAttribute("aria-pressed"),
    "true",
  );
  assert.equal(await axis(0).inputValue(), "14");
  await click("Rotate");
  await axis(1).fill("32");
  await click("Scale");
  await page.locator(".uniform input").fill("0.75");
  await click("Save placement");
  await page.locator(".fitActions").waitFor();
  const saved = await page.evaluate(() => window.actions.at(-1));
  assert.equal(saved.type, "place");
  assert.equal(saved.placement.scale, 0.75);
  assert.equal(saved.placement.degrees[1], 32);
  await page.locator(".fitActions button").first().click();
  assert.equal(
    await page.getByLabel("Garment type").inputValue(),
    "Accessories",
  );
  assert.equal(await page.getByLabel("Attach to").inputValue(), "ring_01_l");
  await click("Review attachment");
  await click("Attach & wear");
  await page.locator(".fitActions").waitFor();
  const attached = await page.evaluate(() => window.actions.at(-1));
  assert.equal(attached.type, "attachRigid");
  assert.equal(attached.joint, "ring_01_l");
  assert.deepEqual(attached.placement, saved.placement);

  await setup({}, false);
  await axis(1).fill("12");
  await axis(2).fill("-4");
  await state("11.09", {
    ...modes(153),
    ".poseControls .contactOff": [1124, 219, 296, 32],
    ".poseControls .infoBox": [1124, 263, 296, 72],
    ".poseControls .axis": [1124, 384, 93.33, 34],
    ".poseActions button:first-child": [1124, 433, 144, 32],
  });
  await click("Preview fit");
  await click("Keep placement only");
  await page.locator(".fitActions").waitFor();
  assert.equal(
    await page.evaluate(() => window.actions.at(-1).placementOnly),
    true,
  );
  page = await open({
    name: "Sample",
    pieces: [{ name: "Cyberpunk jacket" }],
    outfits: [],
    dirty: false,
    profile: {
      name: "Sample",
      hash: "sample",
      skin: false,
      bones: 1,
      boneNames: ["root"],
      faces: 1,
      arms: {
        groups: [0],
        joints: [1, -1].map((s) => [
          [s * 0.2, 1.4, 0],
          [s * 0.38, 1.2, 0],
          [s * 0.58, 1, 0],
        ]),
      },
    },
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await click("Self-position");
  await click("Place on area");
  const suggested = await Promise.all(
    [0, 1, 2].map((i) => axis(i).inputValue()),
  );
  await click("Match arm pose");
  await click("A-pose");
  await click("Move garment");
  await click("Setup options");
  assert.deepEqual(
    await Promise.all([0, 1, 2].map((i) => axis(i).inputValue())),
    suggested,
  );
  await click("Setup options");
  await click("Body area");
  await click("Setup options");
  await click("T-pose");
  await click("Setup options");
  await state("11.05", {
    ".poseControls .fitMethod": [1124, 170, 296, 36],
    ".poseControls .py-choice": [1124, 218, 296, 32],
    ".poseControls .panelAction": [1124, 262, 296, 56],
    ".poseControls .panelAction+.panelAction": [1124, 330, 296, 56],
    ".poseControls p": [1124, 398, 296, 40],
    ".poseActions button:first-child": [1124, 452, 144, 32],
  });
  await click("Move garment");
  await state("11.06", {
    ".previewStatus": [1124, 153, 296, 32],
    ...modes(197),
    ".poseControls .py-choice": [1124, 263, 296, 32],
    ".poseControls .infoBox": [1124, 307, 296, 56],
    ".poseControls > button": [1124, 375, 296, 32],
    ".poseControls .fitEase": [1124, 455, 296, 36],
  });
  await click("Body area");
  await click("Reset");
  await click("Cancel pose");
  await click("Preview fit");
  await page.waitForFunction(() => window.stub.lastCut?.pose?.length === 4);
  await click("Edit placement");
  await click("Reset pose");
  await button("Match arm pose").waitFor();
  const fitted = { name: "02_Jacket", fit: true, weighted: true, clearance: 8 };
  await setup(fitted);
  assert(await button("Apply move").isDisabled());
  await axis(0).fill("2");
  await axis(2).fill("-3");
  await axis(2).press("Tab");
  await state("11.10", {
    ...modes(153),
    ".poseControls .axis": [1124, 256, 93.33, 34],
    ".poseControls .fitEase": [1124, 339, 296, 36],
    ".poseControls .py-choice": [1124, 387, 296, 32],
    ".poseControls .infoBox": [1124, 475, 296, 56],
    ".poseActions button:first-child": [1124, 545, 144, 32],
  });
  await click("Reset");
  await click("Relaxed");
  await click("Apply move");
  await page.locator(".fitActions").waitFor();
  assert.equal(await page.evaluate(() => window.actions.at(-1).ease), 16);
  await setup({ ...fitted, frozen: 1248 });
  await state("11.11", {
    ".frozenNotice": [1124, 153, 296, 79],
    ".poseControls > button": [1124, 244, 296, 32],
    ...modes(288),
    ".poseControls .axis": [1124, 391, 93.33, 34],
  });
  assert(await button("Apply move").isDisabled());
  assert(await axis(0).isDisabled());
  await click("Open Unfreeze brush");
  await page.locator(".brushPanel").waitFor();
  assert.equal(await button("Unfreeze").getAttribute("aria-pressed"), "true");

  const precise = {
    translation_mm: [30.08153219981, -1029.123456789, 16.548234569],
    degrees: [0, 90, 0],
    scale: 1,
  };
  page = await open({
    name: "Sample",
    pieces: [{ name: "Jacket", placement: precise }],
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await click("Self-position");
  await axis(0).waitFor();
  assert.equal(await axis(0).inputValue(), "30.08153");
  for (const [i, name] of ["X Side", "Y Height", "Z Depth"].entries()) {
    assert.equal(
      await axis(i).getAttribute("aria-label"),
      name + " position in millimetres",
    );
    assert(
      await axis(i).evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
    );
  }
  // Merely visiting a field must not round the pose or leave an undo step.
  await axis(0).focus();
  assert.equal(await axis(0).inputValue(), String(precise.translation_mm[0]));
  await axis(0).press("Tab");
  assert.equal(await axis(0).inputValue(), "30.08153");
  await axis(1).press("Tab");
  await axis(2).pressSequentially("-4,25");
  await axis(2).press("Tab");
  assert.equal(await axis(2).inputValue(), "-4.25");
  await page.locator(".poseActions").getByText("Undo").click();
  await click("Preview fit");
  await page.waitForFunction(() => window.stub.preview?.placement);
  assert.deepEqual(
    await page.evaluate(() => window.stub.preview.placement.translation_mm),
    precise.translation_mm,
  );
}
