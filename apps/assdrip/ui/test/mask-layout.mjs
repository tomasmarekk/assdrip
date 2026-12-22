import assert from "node:assert/strict";
export async function checkMaskScreens({
  open,
  button,
  measure,
  capture,
  dialog,
}) {
  let page;
  const start = async (piece = {}, fixture = {}) => {
    page = await open({
      name: "Sample",
      dirty: false,
      outfits: [],
      clip: { name: "Walk", identity: "walk", frames: 121, fps: 30 },
      pieces: [{ name: "Combat gloves", weighted: true, fit: true, ...piece }],
      fixture: { maskSpans: [[256, 256, 257]], ...fixture },
    });
    await page.locator(".fitActions button").last().waitFor();
  };
  const select = async (title) => {
    await page.locator(".fitActions button").last().click();
    await page
      .locator(".maskChoices button")
      .filter({ hasText: title })
      .click();
  };
  const check = async (id, boxes) => {
    await page.locator(".maskEditor").waitFor();
    await measure(id, {
      ".maskEditor .panelHeading .tileIcon": [1124, 82, 36, 36],
      ".maskEditor .panelFooter button": [1124, 746, 296, 36],
      ".maskEditor .panelFooter button:last-child": [1124, 790, 296, 32],
      ...Object.fromEntries(
        Object.entries(boxes).map(([name, [y, h]]) => [
          ".maskControls " + name,
          [1124, y, 296, h],
        ]),
      ),
    });
    await capture(id);
  };
  const applied = async () =>
    page.evaluate(() => window.actions.filter((a) => a.type === "applyMask"));
  await start();
  await select("Fitted areas");
  await check("05.02", {
    ".maskTools": [153, 54],
    ".maskRadius": [219, 52],
    ".summaryProperty": [283, 22],
    ".infoBox": [317, 56],
    ".brushKeys": [385, 22],
    ".brushHistory": [419, 36],
    "> .py-button": [467, 32],
    ".py-choice": [511, 32],
  });
  assert(await button("Apply mask").isDisabled());
  await page.locator(".maskControls .py-choice").click();
  assert(await button("Apply mask").isEnabled());
  await page.mouse.click(682, 450);
  assert.match(
    await page.locator(".maskControls .summaryProperty").innerText(),
    /0$/,
  );
  await page.keyboard.press("Control+z");
  assert.match(
    await page.locator(".maskControls .summaryProperty").innerText(),
    /1$/,
  );
  assert(await button("Apply mask").isDisabled());
  await button("Cancel").click();
  assert.equal((await applied()).length, 0);

  await start(
    {},
    {
      hold: "reviewMask",
      progress: { stage: "Checking coverage across 121 frames", count: 64 },
    },
  );
  await select("Check clip");
  await page.locator('.maskProgress [aria-valuenow="64"]').waitFor();
  await dialog("05.03", [442, 293, 556, 389], {
    ".maskProgress": [467, 429, 506, 85],
    ".maskProgress .py-progress": [479, 497, 482, 5],
    ".dialog .summaryProperty": [467, 528, 506, 22],
    ".dialogActions button": [858, 627, 115, 36],
  });
  assert(await page.evaluate(() => window.calls.includes("stop_task")));
  assert.equal((await applied()).length, 0);
  assert.equal(await page.locator(".maskEditor").count(), 0);
  await start();
  await select("Check clip");
  await check("05.04", {
    ".maskStatus": [153, 32],
    ".maskTools": [197, 54],
    ".maskRadius": [263, 52],
    ".summaryProperty": [327, 22],
    ".brushHistory": [395, 36],
    ".maskPair": [443, 36],
    ".infoBox": [491, 56],
    ".py-choice": [559, 32],
  });
  await page.locator(".maskControls .py-choice").click();
  await button("Preview").click();
  await check("05.07", {
    ".maskStatus": [153, 32],
    ".summaryProperty": [197, 22],
    ".py-choice": [265, 32],
    "> .py-button": [309, 32],
  });
  await button("Apply mask").click();
  await page.locator(".maskEditor").waitFor({ state: "detached" });
  assert.deepEqual((await applied())[0].spans, [[256, 256, 257]]);

  await start();
  await select("Paint mask");
  await page.mouse.click(682, 450);
  assert.match(
    await page.locator(".maskControls .summaryProperty").innerText(),
    /1$/,
  );
  const radius = page.getByRole("slider", { name: "Mask radius" });
  for (let i = 0; i < 12; i++) await radius.press("ArrowRight");
  await check("05.05", {
    ".maskTools": [153, 54],
    ".maskRadius": [219, 52],
    ".summaryProperty": [283, 22],
    ".mintKey": [317, 36],
    ".brushKeys": [365, 22],
    ".brushHistory": [399, 36],
    "> .py-button": [447, 32],
  });
  assert.equal(await page.locator(".maskRadius output").innerText(), "36 mm");
  await button("Preview with garment").click();
  await button("Return to mask").click();
  assert.equal(await button("Hide").getAttribute("aria-pressed"), "true");
  await start({ opacityReview: true });
  await select("Check clip");
  await button("Preview").click();
  await check("05.06", {
    ".maskStatus": [153, 32],
    ".infoBox": [197, 72],
    ".py-choice": [281, 32],
    "> .py-button": [325, 32],
  });
  assert(await button("Apply mask").isDisabled());
  await start({ masked: true, canUndo: true });
  await select("Edit mask");
  await button("Clear mask").click();
  await button("Remove mask").click();
  await dialog("05.08", [442, 333, 556, 308], {
    ".dialog .summaryProperty": [467, 469, 506, 22],
    ".dialog .infoBox": [467, 505, 506, 40],
    ".dialogActions button": [746, 586, 100, 36],
  });
  assert.equal((await applied()).length, 0);
  await button("Remove mask").click();
  await page.locator(".dialogActions button").last().click();
  await page.locator(".maskEditor").waitFor({ state: "detached" });
  assert.deepEqual((await applied())[0].spans, []);
  await start({ masked: true, canUndo: true });
  await button("Undo").click();
  await page.locator(".fitActions button").last().click();
  await page.locator(".maskChanged").waitFor();
  await measure("05.09", {
    ".maskChanged .infoBox": [1124, 153, 296, 72],
    ".maskChanged .summaryProperty": [1124, 237, 296, 22],
    ".maskChanged .panelAction": [1124, 271, 296, 56],
    ".panelFooter button": [1124, 746, 296, 36],
  });
  assert.match(
    await page.locator(".maskChanged .summaryProperty").innerText(),
    /1$/,
  );
  await capture("05.09");
}
