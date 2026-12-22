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
  async function area(kind) {
    page = await open({
      name: "Sample",
      pieces: [{ name: "Jacket" }],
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
    await click("Use " + kind);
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
  await area("Shoes");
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
  await area("Boots");
  await click("Both");
  await screen("12.04", { ...limbs, ".areaHelp": [530, 40] });
  assert.equal((await submit("wearAccessory")).accessory.kind, "pair");
  await area("Gloves");
  await screen("12.05", { ...limbs, ".areaHelp": [530, 40] });
  assert.equal((await submit("wearAccessory")).accessory.kind, "gloves");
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
}
