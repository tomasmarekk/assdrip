import assert from "node:assert/strict";

export async function checkPlaybackScreens({ open, button, measure, capture }) {
  const clip = { name: "Walk", identity: "walk", frames: 121, fps: 30 };
  const base = { name: "Sample", pieces: [], dirty: false, outfits: [], clip };
  let page = await open({ ...base, clip: null });
  const side = (name) =>
    page.locator(".playbackPanel").getByRole("button", { name, exact: true });
  const timeline = (name) =>
    page.locator(".timeline").getByRole("button", { name, exact: true });
  const state = async (id, boxes) => {
    await page.locator(".playbackPanel").waitFor();
    await measure(id, {
      ".playbackPanel .panelHeading .tileIcon": [1124, 82, 36, 36],
      ".playbackPanel .panelFooter button": [
        1124,
        id === "14.06" ? 786 : 746,
        296,
        36,
      ],
      ...Object.fromEntries(
        Object.entries(boxes).map(([name, [y, h]]) => [
          ".playbackControls " + name,
          [1124, y, 296, h],
        ]),
      ),
    });
    await capture(id);
  };
  await timeline("Choose motion").click();
  await state("14.06", {
    ".infoBox": [153, 56],
    "> .py-button": [221, 32],
    "> .py-button:last-child": [309, 32],
  });
  assert(await side("Project motions").isDisabled());
  assert(await timeline("Play").isDisabled());
  page = await open(base);
  await timeline("Play").click();
  await side("Pause").waitFor();
  const status = page.locator(".playbackStatus [data-fps]");
  await page.waitForFunction(
    () =>
      Number(
        document.querySelector(".playbackStatus [data-fps]")?.dataset.fps,
      ) > 0,
  );
  assert.match(await status.textContent(), /^Preview [1-9]\d* fps$/);
  assert.equal(
    await status.getAttribute("title"),
    "Live preview · Clip 30 fps",
  );
  await state("14.07", {
    ".playbackStatus": [153, 32],
    ".panelAction": [197, 56],
    ".summaryProperty": [265, 22],
    ".py-choice": [333, 32],
    ".playbackKeys": [377, 22],
  });
  await side("Pause").click();
  await side("Play").waitFor();
  assert.equal(await status.textContent(), "Clip 30 fps");
  assert.equal(await status.getAttribute("data-fps"), "0");
  const field = page.locator(".playbackControls input[inputmode=numeric]");
  await field.fill("28");
  await field.press("Enter");
  await page
    .locator(".timeline .counter")
    .filter({ hasText: "28 / 120" })
    .waitFor();
  await state("14.08", {
    ".playbackStatus": [153, 32],
    ".playbackLabel": [197, 24],
    ".py-field": [233, 40],
    ".playbackStep": [285, 36],
    ".py-choice": [333, 32],
    ".py-select-trigger": [377, 38],
  });
  await side("Next frame").click();
  assert.equal(await field.inputValue(), "29");
  await timeline("Previous frame").click();
  assert.equal(await field.inputValue(), "28");
  await field.fill("172");
  await field.press("Enter");
  await state("14.09", {
    ".playbackLabel": [153, 24],
    ".py-field": [189, 40],
    ".infoBox": [241, 56],
    ".summaryProperty": [309, 22],
  });
  assert(await side("Jump to frame").isDisabled());
  await field.press("Escape");
  assert.equal(await field.inputValue(), "28");
  await page.locator(".playbackControls .py-choice").click();
  assert.equal(await timeline("Loop").getAttribute("aria-pressed"), "false");
  await timeline("1×").click();
  assert.match(
    await page.locator(".playbackPanel .py-select-trigger").innerText(),
    /2×/,
  );
  await side("Reference pose").click();
  await page.locator(".playbackPanel").waitFor({ state: "detached" });
  page = await open({
    ...base,
    fixture: { dense: true },
    pieces: [{ name: "Dense", weighted: true, fit: true, faces: 50562 }],
  });
  await timeline("Play").click();
  await page.waitForFunction(() => window.stub.usingGrid === true);
  await side("Pause").click();
  await page.waitForFunction(() => window.stub.usingGrid === false);
  const jump = page.locator(".playbackControls input[inputmode=numeric]");
  await jump.fill("34");
  await jump.press("Enter");
  await page
    .locator(".timeline .counter")
    .filter({ hasText: "34 / 120" })
    .waitFor();
  assert.equal(await page.evaluate(() => window.stub.usingGrid), false);
  await timeline("Play").click();
  await page.waitForFunction(() => window.stub.usingGrid === true);
  page = await open({
    ...base,
    pieces: [
      { name: "Jacket", weighted: true, fit: true, movement: 1, gravity: 100 },
    ],
  });
  await button("Fabric preview").click();
  await timeline("Play").click();
  await side("Pause").waitFor();
  await measure("14.10", { ".timeline .fabric-toggle": [414, 857, 102, 34] });
  await state("14.10", {
    ".playbackStatus": [153, 32],
    ".py-choice": [197, 32],
    ".layerAmount": [285, 52],
    ".summaryProperty": [349, 22],
    ".infoBox": [383, 56],
  });
  await page.locator(".playbackControls .py-choice").last().click();
  assert.equal(
    await button("Fabric preview").getAttribute("aria-pressed"),
    "false",
  );
  await page
    .locator(".playbackControls")
    .getByRole("slider", { name: "Gravity" })
    .press("ArrowRight");
  await page.waitForFunction(() =>
    window.actions.some(
      (a) => a.type === "gravity" && a.value === 101 && a.id === "piece-0",
    ),
  );
  const settings = page.locator(".playbackControls .fabricSettings");
  assert.match(
    await settings.locator(".py-select-trigger").innerText(),
    /Cotton/,
  );
  await settings.locator(".py-select-trigger").click();
  await page.getByRole("option", { name: /Silk/ }).click();
  await page.waitForFunction(() =>
    window.actions.some(
      (a) =>
        a.type === "setFabricResponse" &&
        a.id === "piece-0" &&
        a.settings.stiffness === 16 &&
        a.settings.damping === 22 &&
        a.settings.inertia === 96,
    ),
  );
  await settings.getByText("Tune movement").click();
  const sample = settings.getByRole("figure", { name: "Test strip response" });
  await sample.waitFor();
  const response = sample.locator("polyline");
  const silk = await response.getAttribute("points");
  assert(silk && !/NaN|Infinity/.test(silk));
  assert.match(await sample.locator("output").innerText(), /mm peak/);
  await sample.scrollIntoViewIfNeeded();
  await capture("fabric-response");
  const damping = settings.getByRole("slider", { name: "Damping" });
  await settings
    .locator(".py-select-trigger")
    .filter({ hasText: /Silk/ })
    .waitFor();
  assert.equal(Number(await damping.inputValue()), 22);
  await damping.press("ArrowRight");
  await settings
    .locator(".py-select-trigger")
    .filter({ hasText: /Custom/ })
    .waitFor();
  const updates = await page.evaluate(() =>
    window.actions.filter((a) => a.type === "setFabricResponse"),
  );
  assert.equal(updates.length, 2);
  assert.equal(updates[1].revision, updates[0].revision + 1);
  assert.deepEqual(updates[1].settings, {
    stiffness: 16,
    damping: 23,
    inertia: 96,
  });
  assert.equal(Number(await damping.inputValue()), 23);
  await page.waitForFunction(
    (prior) =>
      document
        .querySelector(".playbackControls .fabricSwatch polyline")
        ?.getAttribute("points") !== prior,
    silk,
  );
  assert.notEqual(await response.getAttribute("points"), silk);
  const restore = settings.getByRole("button", {
    name: "Restore cotton response",
  });
  await restore.click();
  await settings
    .locator(".py-select-trigger")
    .filter({ hasText: /Cotton/ })
    .waitFor();
  assert(await restore.isDisabled());
  assert.notEqual(await response.getAttribute("points"), silk);
  assert.equal(Number(await damping.inputValue()), 50);
  const reset = await page.evaluate(() =>
    window.actions.filter((a) => a.type === "setFabricResponse").at(-1),
  );
  assert.equal(reset.revision, updates[1].revision + 1);
  assert.deepEqual(reset.settings, {
    stiffness: 50,
    damping: 50,
    inertia: 100,
  });
  await side("Back to inspector").click();
  await page.locator(".fitActions").waitFor();
  assert(await timeline("Pause").isVisible());

  const sequence = (name, status = "compatible") => ({
    path: "/Game/" + name,
    name,
    status,
  });
  page = await open({
    ...base,
    profile: {
      name: "Sample",
      hash: "rig",
      skin: false,
      project: "Example.uproject",
      bones: 1,
      boneNames: ["root"],
      faces: 1,
    },
    clips: [{ name: "Walk", path: "walk", frames: 121 }],
    fixture: {
      stock: [
        sequence("Body_test"),
        sequence("Walk", "existing"),
        sequence("Run"),
        sequence("Turn_left", "mismatch"),
      ].map((s) => ({
        ...s,
        path: s.path.replace(
          "/Game/",
          "/MetaHumanCharacter/Optional/Animation/",
        ),
      })),
      project: [sequence("Walk"), sequence("Idle"), sequence("Run")],
      motion: "bad.motion.json",
      reject: "motion",
      reason: "AD_PROFILE_MISMATCH",
    },
  });
  const popup = async (id, box, anchors) => {
    await measure(id, { ".py-dialog": box, ...anchors });
    await capture(id);
  };
  await button("Motion library").click();
  await button("MetaHuman motions").click();
  const rows = page.locator(".motionChoices button");
  await rows.first().click();
  await rows.nth(2).click();
  assert(await rows.nth(1).isDisabled());
  assert(await rows.nth(3).isDisabled());
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions.filter((a) => a.type === "loadMotions"),
    ),
    [{ type: "loadMotions", stock: true, browse: true, paths: [] }],
  );
  await popup("14.02", [442, 211, 556, 552], {
    ".dialog .py-field": [467, 347, 506, 40],
    ".motionChoices button": [467, 401, 506, 56],
    ".motionChoices button:last-child": [467, 611, 506, 56],
    ".motionChoices .tileIcon": [477, 413, 32, 32],
    ".motionChoices .grow": [519, 410.5, 414, 37],
    ".motionCheck": [943, 419, 20, 20],
    ".motionCheck svg": [946, 422, 14, 14],
    ".dialogActions button:last-child": [843, 708, 130, 36],
  });
  await page.evaluate(() =>
    Object.assign(window.stub, {
      hold: "loadMotions",
      progress: { stage: "Body_test", count: 1 },
    }),
  );
  await button("Import selected").click();
  await page.getByText("Checking and capturing animation frames.").waitFor();
  await popup("14.05", [442, 304, 556, 367], {
    ".maskProgress": [467, 440, 506, 85],
    ".maskProgress .py-progress": [479, 508, 482, 5],
    ".dialogActions button": [855, 616, 118, 36],
    ".summaryRow": [467, 539, 506, 36],
  });
  await button("Cancel import").click();
  await button("Back to library").click();
  assert(await page.evaluate(() => window.stub.stopped));
  await page.evaluate(() => {
    delete window.stub.hold;
    delete window.stub.stopped;
  });
  await button("Project motions").click();
  await rows.first().click();
  await popup("14.03", [442, 223, 556, 528], {
    ".dialog .py-field": [467, 359, 506, 40],
    ".motionChoices button": [467, 413, 506, 56],
    ".motionChoices button:last-child": [467, 553, 506, 56],
    ".motionChoices + button": [467, 623, 506, 32],
  });
  const input = page.getByLabel("Filter motions");
  await input.fill("Run");
  await button("Select all compatible").click();
  await input.fill("");
  assert.equal(await rows.nth(1).getAttribute("aria-pressed"), "false");
  assert.equal(await rows.first().getAttribute("aria-pressed"), "true");
  await button("Import selected").click();
  await page.getByText("2 clips added").waitFor();
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions
        .filter((a) => a.type === "loadMotions")
        .map((a) => [a.stock, a.browse, a.paths])
        .slice(-2),
    ),
    [
      [false, true, []],
      [false, false, ["/Game/Walk", "/Game/Run"]],
    ],
  );
  await button("Close").click();
  await button("Motion library").click();
  await input.fill("Sprint left");
  await popup("14.04", [442, 301, 556, 372], {
    ".dialog .py-field": [467, 437, 506, 40],
    ".dialog .infoBox": [467, 491, 506, 40],
    ".dialog .infoBox + button": [467, 545, 506, 32],
  });
  await button("Clear search").click();
  assert.equal(await input.inputValue(), "");
  await button("Open motion.json").click();
  await button("Open another clip").waitFor();
  await popup("14.11", [442, 318, 556, 338], {
    ".summaryRow": [467, 474, 506, 36],
    ".summaryRow + .summaryRow": [467, 524, 506, 36],
    ".dialogActions button:last-child": [829, 601, 144, 36],
  });
  await button("Back to library").click();
  await page.getByText("Current clip · Walk · 121 frames").waitFor();
}
