import assert from "node:assert/strict";
export async function checkBrushScreens({ open, button, measure, capture }) {
  const bones = [
    "root",
    "pelvis",
    "spine_01",
    "spine_02",
    "spine_03",
    "clavicle_l",
    "upperarm_l",
    "thigh_l",
    "thigh_r",
  ];
  const profile = {
    name: "Sample",
    hash: "rig",
    skin: false,
    bones: bones.length,
    boneNames: bones,
    faces: 1,
  };
  const base = {
    name: "Sample",
    profile,
    pieces: [{ name: "Jacket", weighted: true, fit: true }],
    dirty: false,
    outfits: [],
  };
  let page = await open({
    ...base,
    fixture: { weights: [4, 0.58, 5, 0.26, 6, 0.1599, 3, 0.0001] },
  });
  const brush = async () => {
    await page.locator(".fitActions button").nth(1).click();
    await page.locator(".sculptTools").waitFor();
  };
  const frame = async (id, checks) => {
    await measure(id, checks);
    await capture(id);
  };
  await brush();
  await button("Weights").click();
  await frame("03.02", {
    ".quickBones": [1124, 491, 296, 84],
    ".brushHistory": [1124, 587, 296, 36],
  });
  await page.mouse.click(682, 450);
  await page.locator(".boneResult").first().waitFor();
  assert.equal(await page.locator(".boneResult").count(), 4);
  assert.match(await page.locator(".boneResult").first().innerText(), /58%/);
  assert.match(await page.locator(".boneResult").last().innerText(), /<0\.1%/);
  await frame("03.03", {
    ".boneResult": [1124, 351, 296, 36],
    ".paintLegend": [1124, 543, 296, 40],
    ".brushPanel .py-field": [1124, 595, 296, 40],
    ".brushHistory": [1124, 647, 296, 36],
  });
  const filter = page.getByLabel("Filter bones");
  await filter.fill("arm.101");
  assert.equal(await page.locator(".brushPanel .panelAction").count(), 0);
  await frame("03.08", {
    ".brushPanel .infoBox": [1124, 367, 296, 56],
    ".quickBones": [1124, 479, 296, 84],
    ".brushHistory": [1124, 575, 296, 36],
  });
  await button("Clear search").click();
  await filter.fill("spine");
  assert.equal(await page.locator(".brushPanel .panelAction").count(), 3);
  await frame("03.04", {
    ".brushPanel .py-field": [1124, 315, 296, 40],
    ".brushPanel .panelAction": [1124, 403, 296, 56],
    ".brushHistory": [1124, 607, 296, 36],
  });
  await page.locator(".brushPanel .panelAction").last().click();
  assert.match(await page.locator(".paintBone").innerText(), /spine_03/);
  for (const [id, label, top, legend, history] of [
    ["03.05", "Surface", 315, 541, 627],
    ["03.06", "Through layers", 312, 601, 652],
    ["03.07", "Connected part", 315, 529, 629],
  ]) {
    await button(label).click();
    await frame(id, {
      ".paintBone .py-select-trigger": [1124, top, 296, 38],
      ".brushReach": [1124, top + (id === "03.06" ? 49 : 50), 296, 36],
      ".paintLegend": [1124, legend, 296, 40],
      ".brushHistory": [1124, history, 296, 36],
    });
  }

  page = await open({
    ...base,
    pieces: [{ name: "Jacket", fit: true, weighted: false }],
    fixture: {
      reject: "solve",
      reason:
        "No body samples within the current radius. Check placement or widen the search.",
    },
  });
  await page
    .locator(".inspectLink")
    .filter({ hasText: "Follow the body" })
    .click();
  await frame("03.01", {
    ".transferPanel .transferStatus": [1124, 153, 296, 32],
    ".transferPanel .measure": [1124, 233, 296, 52],
    ".transferPanel .infoBox": [1124, 349, 296, 56],
  });
  await button("Transfer weights").click();
  await button("Retry transfer").waitFor();
  await frame("03.09", {
    ".transferPanel .caution": [1124, 153, 296, 95],
    ".transferPanel .measure": [1124, 260, 296, 52],
    ".transferPanel button": [1124, 324, 296, 32],
  });
  await page.evaluate(() => delete window.stub.reject);
  await button("Retry transfer").click();
  await button("Transfer weights").waitFor();
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions.filter((a) => a.type === "solve").map((a) => a.distance),
    ),
    [85, 85],
  );

  const clip = { identity: "sample", name: "Walk", fps: 30, frames: 121 };
  const garment = { ...base.pieces[0], movement: 1 };
  const dress = async (piece, withMotion = true) => {
    page = await open({
      ...base,
      profile: { ...profile, boneNames: ["root"], bones: 1 },
      pieces: [piece],
      clip: withMotion ? clip : null,
    });
    if (!withMotion) {
      assert.equal(await page.locator(".timeline .fabric-toggle").count(), 0);
    } else if (!piece.movement) {
      const setup = button("Set up fabric movement");
      await setup.waitFor();
      assert.equal(await setup.innerText(), "Fabric off");
      await button("Materials").click();
      await page.locator(".finishEditor").waitFor();
      await page
        .locator(".timeline .fabric-toggle:is(:disabled, [aria-disabled=true])")
        .waitFor();
      await button("Fit").click();
      await setup.click();
      await page.locator('.brushPanel[data-mode="Fabric"]').waitFor();
      assert(await setup.isDisabled());
      return;
    }
    await brush();
    await button("Fabric").click();
  };
  await dress(garment);
  for (const [id, tool] of [
    ["04.02", "Pin"],
    ["04.03", "Strap"],
    ["04.04", "Pair"],
    ["04.05", "Hemline"],
    ["04.06", "Tie tail"],
  ]) {
    const pin = tool === "Pin";
    if (id === "04.06")
      await dress({
        ...garment,
        layering: {
          enabled: true,
          underCollar: true,
          thicknessMm: 1,
          pushOut: false,
          tuckIn: false,
          outward: 0,
          inward: 0,
        },
      });
    await page
      .locator(".fabricTools")
      .getByRole("button", { name: tool, exact: true })
      .click();
    await frame(id, {
      ".fabricTools": [1124, 243, 296, 117],
      ...(pin
        ? { ".brushReach": [1124, 398, 296, 36] }
        : { ".anchorInfo": [1124, 418, 296, 81] }),
      ".fabricLegend": [1124, pin ? 504 : 508, 296, 40],
      ".physicsControls .py-choice": [1124, pin ? 553 : 557, 296, 32],
      ".physicsControls .layerAmount": [1124, pin ? 594 : 598, 296, 52],
      ".brushHistory": [1124, pin ? 655 : 659, 296, 36],
    });
  }
  await button("Outfit preview · V").click();
  await frame("04.07", {
    ".movingPoints": [1124, 201, 296, 22],
    ".brushReview .layerAmount": [1124, 279, 296, 52],
    ".mapActions": [1124, 395, 296, 36],
    ".brushHistory": [1124, 511, 296, 36],
  });
  const review = page.locator(".brushReview");
  const simulation = review.locator(".py-choice");
  const status = review.locator(".infoBox");
  const wasOn = (await status.innerText()).includes("Painted fabric on");
  await simulation.click();
  await status
    .getByText(wasOn ? "Bone motion only" : "Painted fabric on")
    .waitFor();
  await button("Play preview").click();
  await button("Pause preview").click();
  await button("Play preview").waitFor();
  await simulation.click();
  await status
    .getByText(wasOn ? "Painted fabric on" : "Bone motion only")
    .waitFor();
  await button("Clear").click();
  await frame("04.09", {
    ".movingPoints": [1124, 381, 296, 22],
    ".mapWarning": [1124, 467, 296, 79],
    ".mapActions": [1124, 558, 296, 36],
    ".brushHistory": [1124, 606, 296, 36],
  });
  await button("Cancel").click();
  assert(
    !(await page.evaluate(() =>
      window.actions.some((a) => a.type === "fabric"),
    )),
  );
  await button("Outfit preview · V").click();
  await button("Clear").click();
  await button("Confirm").click();
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "fabric").at(-1).automatic,
    ),
    false,
  );
  await dress(base.pieces[0]);
  await frame("04.08", {
    ".fabricLegend": [1124, 381, 296, 40],
    ".previewStatus": [1124, 433, 296, 32],
    ".brushHistory": [1124, 573, 296, 36],
  });
  await page.getByText(/Loosen the bottom 43%/).waitFor();
  await button("Loosen").click();
  await page.locator(".brushReach").waitFor();
  assert(
    !(await page.evaluate(() =>
      window.actions.some((a) => a.type === "fabric"),
    )),
  );
  await dress(garment, false);
  await button("Outfit preview · V").click();
  await frame("04.10", {
    ".movingPoints": [1124, 245, 296, 22],
    ".fabricLegend": [1124, 279, 296, 40],
    ".brushReview .infoBox": [1124, 331, 296, 72],
    ".brushHistory": [1124, 459, 296, 36],
  });
  page = await open({
    ...base,
    pieces: [
      {
        name: "Suit with backpack",
        weighted: true,
        fit: true,
        revision: 7,
        frozen: 114,
      },
    ],
    fixture: { weights: [4, 0.58, 5, 0.42] },
  });
  await brush();
  await button("Freeze").click();
  assert.match(await page.locator(".sculptHint").innerText(), /Rigid/);
  await button("Rigid").click();
  assert.equal(await page.locator(".brushReach").count(), 0);
  assert.equal(
    await page
      .locator(".brushPanel")
      .getByRole("button", { name: "Back", exact: true })
      .getAttribute("aria-pressed"),
    "true",
  );
  await capture("rigid-part");
  await page.mouse.click(682, 450);
  await page.waitForFunction(
    () => window.actions.at(-1)?.stroke?.tool === "rigid",
  );
  let stroke = await page.evaluate(() => window.actions.at(-1).stroke);
  assert.equal(stroke.revision, 7);
  assert.equal(stroke.island, true);
  assert.equal(stroke.through, false);
  assert.equal(stroke.hits.length, 1);
  assert.equal(stroke.bone, 4);
  await button("Hips").click();
  await button("Attach all 114 frozen points").click();
  await page.waitForFunction(
    () => window.actions.at(-1)?.stroke?.tool === "rigidFrozen",
  );
  stroke = await page.evaluate(() => window.actions.at(-1).stroke);
  assert.equal(stroke.bone, 1);
  assert.equal(stroke.island, false);
  assert.equal(stroke.through, false);
  assert.deepEqual(stroke.hits, []);
  await button("Sculpt").click();
  assert.equal(await button("Surface").getAttribute("aria-pressed"), "true");
}
