import assert from "node:assert/strict";

export async function checkAreaScreens({ open, button, measure, capture }) {
  const click = (name) => button(name).click();
  const profile = {
    name: "Sample",
    hash: "sample",
    skin: false,
    bones: 5,
    boneNames: ["root", "head", "neck_01", "spine_03", "spine_05"],
    faces: 1,
  };
  let page;
  async function area(kind, pairPossible) {
    page = await open({
      name: "Sample",
      pieces: [{ name: "Jacket", pairPossible }],
      profile,
      outfits: [],
      dirty: false,
      fixture: { contact: true },
    });
    await page.locator(".layer").click();
    await page.locator(".fitActions button").first().click();
    await page
      .locator(".areaChoices")
      .getByRole("button", { name: kind, exact: true })
      .click();
    await click("Body areas & options");
    await button("Position & fit").waitFor();
  }
  async function screen(id, boxes) {
    await page.locator(".panelHeading h2").first().click();
    await page.mouse.move(900, 600);
    await page.locator(".fitting .py-spinner").waitFor({ state: "detached" });
    await measure(id, {
      ".fitMethod": [1124, 170, 296, 36],
      ".areaSummary": [1124, 218, 296, 216],
      ".areaSummary .areas": [1139, 229, 82, 194],
      ".setupFooter button:last-child": [1124, 746, 296, 36],
      ...Object.fromEntries(
        Object.entries(boxes).map(([k, [y, h]]) => [k, [1124, y, 296, h]]),
      ),
    });
    await capture(id);
  }
  const toggle = (name) => page.getByText(name, { exact: true }).click();
  const submit = async (type) => {
    await click("Position & fit");
    await click("Fit & wear");
    await page.waitForFunction(
      (t) => window.actions.some((a) => a.type === t),
      type,
    );
    return page.evaluate((t) => window.actions.find((a) => a.type === t), type);
  };
  const choice = { ".areaSummary + .py-choice": [446, 32] };
  const title = { ".directionTitle": [446, 24] };
  await area("Pants");
  await screen("12.01", {
    ...choice,
    ".fitTurns": [490, 36],
    ".areaHelp": [538, 40],
  });
  await toggle("Preserve trouser rise");
  await page.waitForFunction(
    () =>
      window.stub.lastCut?.matchRise === false &&
      window.stub.lastCut.cut === "legs",
  );
  await area("Tie");
  await screen("12.02", { ...choice, ".areaHelp": [490, 60] });
  await toggle("Under shirt collar");
  assert.equal((await submit("wearAccessory")).accessory.underCollar, false);
  const limbs = { ...title, ".limbPlacement": [482, 36] };
  await area("Footwear");
  await click("Left");
  await toggle("Mirror to other foot");
  await screen("12.03", {
    ...limbs,
    ".limbPlacement + .py-choice": [530, 32],
    ".areaHelp": [574, 20],
  });
  assert.equal(
    await page.locator('.areaSummary .areas [aria-pressed="true"]').count(),
    4,
  );
  const shoe = await submit("wearAccessory");
  assert.equal(shoe.accessory.kind, "left");
  assert.equal(shoe.duplicate, true);
  await area("Footwear");
  await click("Both");
  await screen("12.04", { ...limbs, ".areaHelp": [530, 40] });
  assert.equal((await submit("wearAccessory")).accessory.kind, "pair");
  await area("Footwear", false);
  assert.equal(await button("Both").count(), 0);
  await click("Left");
  await click("Mirror pair");
  assert.equal(
    await button("Mirror pair").getAttribute("aria-pressed"),
    "true",
  );
  assert.match(
    await page.locator(".limbPlacement + .areaHelp").innerText(),
    /left shoe/,
  );
  const mirrored = await submit("wearAccessory");
  assert.equal(mirrored.accessory.kind, "left");
  assert.equal(mirrored.duplicate, true);
  await area("Footwear", false);
  await click("Mirror pair");
  await click("Right");
  const onlyRight = await submit("wearAccessory");
  assert.equal(onlyRight.accessory.kind, "right");
  assert.equal(onlyRight.duplicate, false);
  await area("Footwear", true);
  assert.equal(await button("Both").getAttribute("aria-pressed"), "true");
  assert.equal(await button("Mirror pair").count(), 0);
  assert.equal((await submit("wearAccessory")).accessory.kind, "pair");
  await area("Gloves", false);
  assert.equal(await button("Both").count(), 0);
  await click("Left");
  assert.equal((await submit("wearAccessory")).accessory.kind, "gloveLeft");
  await area("Gloves");
  await screen("12.05", { ...limbs, ".areaHelp": [530, 40] });
  assert.equal((await submit("wearAccessory")).accessory.kind, "gloves");
  await area("Gloves");
  await page.evaluate(() => (window.stub.accessoryFaces = [[2, 0, 1]]));
  await click("Position & fit");
  await click("Review blocked openings");
  const notice = await page.locator(".meshReview .infoBox").innerText();
  assert.match(notice, /Wrist openings/);
  assert.match(notice, /1 triangle\./);
  assert.doesNotMatch(notice, /%/);
  await click("Inspect opening");
  await click("Return to overview");
  await click("Fit open copy");
  await page.waitForFunction(
    () => window.actions.at(-1)?.type === "openAccessory",
  );
  const opened = await page.evaluate(() => window.actions.at(-1));
  assert.equal(opened.expected, 1);
  assert.equal(opened.request.accessory.kind, "gloves");
  for (const [kind, side, expected] of [
    ["Gloves", "Left", "gloveLeft"],
    ["Gloves", "Right", "gloveRight"],
    ["Belt", null, "belt"],
    ["Hood", null, "hood"],
  ]) {
    await area(kind);
    if (side) await click(side);
    assert.equal((await submit("wearAccessory")).accessory.kind, expected);
    assert.equal(
      await page.evaluate(() => window.stub.preview.accessory.kind),
      expected,
    );
  }
  const ringProfile = {
    ...profile,
    boneNames: [...profile.boneNames, "ring_01_l", "ring_01_r"],
    jointPositions: {
      ring_01_l: [0.35, 1, 0],
      ring_01_r: [-0.35, 1, 0],
    },
  };
  page = await open({
    name: "Sample",
    pieces: [{ name: "Ring" }],
    profile: ringProfile,
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  assert.equal(
    await button("Accessories").getAttribute("aria-pressed"),
    "true",
  );
  assert.equal(await button("Boots").count(), 0);
  assert.equal(await button("Shoes").count(), 0);
  assert.equal(await page.getByLabel("Attach to").inputValue(), "ring_01_r");
  await page.getByLabel("Attach to").selectOption("ring_01_l");
  await click("Position & fit");
  await button("Translate").waitFor();
  await click("Attach & wear");
  await page.waitForFunction(
    () => window.actions.at(-1)?.type === "attachRigid",
  );
  const ring = await page.evaluate(() => window.actions.at(-1));
  assert.equal(ring.joint, "ring_01_l");
  assert.equal(ring.placement.translation_mm[0], 350);
  assert(ring.placement.scale > 0 && ring.placement.scale < 1);
  assert.equal(
    await page.evaluate(() => window.calls.includes("dress_preview")),
    false,
  );
  // Moving an existing attachment edits the fitted mesh. Its name must not
  // trigger a second attachment to a newly suggested joint.
  page = await open({
    name: "Sample",
    pieces: [{ name: "Ring", fit: true, weighted: true, revision: 4 }],
    profile: ringProfile,
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await page.waitForFunction(() => window.stub.preview != null);
  await page.evaluate(() => (window.stub.hold = "dress_preview"));
  await click("Relaxed");
  await page.getByText("Fitting to 16 mm clearance…").waitFor();
  assert(await button("Apply move").isDisabled());
  await page.evaluate(() => {
    delete window.stub.hold;
    window.stub.finish();
  });
  await page.locator(".fitFeedback").waitFor({ state: "hidden" });
  await click("Fitted");
  const x = page.locator(".poseControls .axis input").first();
  await x.fill("3");
  await x.press("Tab");
  await click("Apply move");
  await page.locator(".fitActions").waitFor();
  const moved = await page.evaluate(() => window.actions.at(-1));
  assert.equal(moved.type, "adjustFit");
  assert.equal(moved.revision, 4);
  assert.deepEqual(moved.placement.translation_mm, [3, 0, 0]);
  assert.equal(moved.joint, undefined);
  for (const [id, kind, joint] of [
    ["12.06", "Hat", "neck_01"],
    ["12.07", "Glasses", "head"],
    ["12.08", "Backpack", "spine_05"],
  ]) {
    await area(kind);
    await screen(id, {
      ".poseMethod select": [446, 38],
      ".poseMethod + .py-choice": [496, 32],
      ".areaHelp": [540, 40],
    });
    const select = page.getByLabel("Rigid attachment joint");
    assert.equal(
      await select.inputValue(),
      kind === "Backpack" ? "spine_03" : "head",
    );
    await select.selectOption(joint);
    await toggle("Correct body clipping");
    const mount = { joint, correct: kind !== "Backpack" };
    const action = await submit("wearAccessory");
    assert.deepEqual(action.accessory.mount, mount);
    assert.deepEqual(
      await page.evaluate(() => window.stub.preview.accessory.mount),
      mount,
    );
  }
  await area("Dress");
  await screen("12.09", {
    ...title,
    ".poseMethod select": [482, 38],
    ".poseMethod + .py-choice": [532, 32],
    ".areaHelp": [576, 40],
  });
  await page.getByLabel("Hem placement").selectOption({ label: "Ankle" });
  assert.equal((await submit("tailor")).hem, 0.052);
  await area("Skirt");
  await screen("12.10", {
    ...title,
    ".fitTurns": [482, 36],
    ".fitTurns + .py-choice": [530, 32],
    ".areaHelp": [574, 20],
  });
  await area("Shirt");
  await screen("12.11", {
    ...choice,
    ".py-choice + .py-choice": [490, 32],
    ".areaHelp": [534, 40],
  });
  await toggle("Straighten front");
  await click("Position & fit");
  await click("Preview fit");
  assert.equal(
    await page.getByRole("checkbox", { name: "Straighten front" }).isChecked(),
    false,
  );
  await area("Vest");
  await screen("12.12", {
    ...choice,
    ".fitTurns": [490, 36],
    ".fitTurns + .py-choice": [538, 32],
  });

  page = await open({
    name: "Sample",
    pieces: [
      {
        name: "Gothic dress",
        fit: true,
        weighted: true,
        neckline: true,
        clearance: 8,
      },
    ],
    profile,
    outfits: [],
    dirty: false,
  });
  await page.locator(".layer").click();
  const openDress = () =>
    page.getByText("Collar & straps", { exact: true }).click();
  await openDress();
  await click("Side detail");
  await click("Front detail");
  await page.mouse.move(900, 600);
  await measure("12.13", {
    ".panelHeading .tileIcon": [1124, 82, 36, 36],
    ".necklinePanel .fitMethod": [1124, 153, 296, 36],
    ".necklinePanel .equal button:first-child": [1124, 203, 144, 32],
    ".necklinePanel .equal button:last-child": [1276, 203, 144, 32],
    ".necklinePanel .layerAmount": [1124, 249, 296, 52],
    ".necklinePanel .py-choice": [1124, 313, 296, 32],
    ".necklinePanel h3": [1124, 357, 296, 24],
    ".necklinePanel h3 + .fitEase": [1124, 393, 296, 36],
    ".necklinePanel > button": [1124, 441, 296, 32],
    ".necklinePanel p": [1124, 485, 296, 40],
    ".panelFooter button:first-child": [1124, 746, 296, 36],
  });
  await capture("12.13");
  await click("General");
  await openDress();
  await toggle("Auto-place at shoulders");
  assert(await button("Refit neckline").isDisabled());
  await click("Cancel");
  await openDress();
  const slider = page.getByRole("slider", { name: "Strap spacing" });
  assert.equal(await slider.inputValue(), "40");
  await slider.press("ArrowRight");
  await click("Fitted");
  await click("Fit to body");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "neckline"),
  );
  const edit = await page.evaluate(() =>
    window.actions.find((a) => a.type === "neckline"),
  );
  assert.equal(edit.offset, 0.2);
  assert.equal(edit.ease, 3);
}
