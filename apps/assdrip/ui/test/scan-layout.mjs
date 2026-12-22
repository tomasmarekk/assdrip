import assert from "node:assert/strict";
export async function checkScanScreens({ open, button, measure, capture }) {
  const face = [0, 1, 2];
  const blank = {
    depth: 0,
    crossings: 0,
    self: 0,
    stretch: 1,
    unknown: 0,
    min: 1,
    focus: null,
    marks: [],
    edge: null,
    fold: null,
    partial: false,
    touches: 0,
  };
  const clear = { frames: Array(121).fill(blank), worst: 0, peak: 0, fold: 0 };
  const report = {
    ...clear,
    frames: clear.frames.slice(),
    worst: 76,
    peak: 96,
    fold: 24,
  };
  for (const n of [42, 43, 44, 74, 75, 76, 77, 78])
    report.frames[n] = {
      ...blank,
      depth: n === 76 ? 3.8 : 1,
      crossings: n === 42 ? 18 : 2,
      focus: face,
      marks: [face],
    };
  report.frames[96] = { ...blank, stretch: 1.12, edge: [0, 1] };
  report.frames[24] = { ...blank, self: 7, fold: [face, face] };
  const base = {
    name: "Sample",
    pieces: [{ name: "Jacket", fit: true, weighted: true }],
    outfits: [],
    dirty: false,
    clip: { name: "Walk", identity: "walk", frames: 121, fps: 30 },
    fixture: {
      report,
      bodyDepth: 0.005,
      hold: "scan",
      progress: { stage: "", count: 72 },
    },
  };
  const page = await open(base);
  const inspect = async (id, boxes, footer = 746) => {
    await measure(
      id,
      Object.fromEntries(
        Object.entries({ ".panelFooter button": [footer, 36], ...boxes }).map(
          ([name, [y, h]]) => [name, [1124, y, 296, h]],
        ),
      ),
    );
    await capture(id);
  };
  const click = async (name) => button(name).click();
  await page.locator(".layer").click();
  await click("Scan motion");
  await inspect("15.01", {
    ".scanPanel .dialogItem": [153, 56],
    ".scanPanel .dialogItem + .dialogItem": [221, 56],
    ".scanPanel .infoBox": [289, 72],
  });
  assert.equal(
    await page.evaluate(() => window.actions.some((a) => a.type === "scan")),
    false,
  );
  await click("Scan motion");
  await page.getByText("72 / 121").waitFor();
  await inspect(
    "15.02",
    {
      ".scanPanel .maskProgress": [153, 85],
      ".scanPanel .summaryProperty": [250, 22],
      ".scanPanel .summaryProperty + .summaryProperty": [284, 22],
    },
    786,
  );
  await click("Cancel scan");
  await page.locator(".scanPanel .dialogItem").first().waitFor();
  assert(await page.evaluate(() => window.stub.stopped));
  await page.evaluate(
    (clear) =>
      Object.assign(window.stub, { stopped: false, hold: "", report: clear }),
    clear,
  );
  await click("Scan motion");
  await page.getByText("No body clipping").waitFor();
  await inspect("15.03", {
    ".scanClear": [153, 32],
    ".scanChart": [197, 112],
    ".scanPanel .summaryProperty": [321, 22],
    ".scanPanel .infoBox": [389, 72],
    ".scanPanel > button": [473, 32],
  });
  await page.evaluate((report) => (window.stub.report = report), report);
  await click("Scan again");
  const graph = page.getByRole("slider", { name: "Review frame" });
  const frames = [
    ["15.04", "Deepest", 76, "3.8 mm"],
    ["15.05", "Most crossings", 42, "18"],
    ["15.06", "Stretch", 96, "12%"],
    ["15.07", "Folds", 24, "7"],
  ];
  for (const [id, key, n, value] of frames) {
    await click(key);
    assert.equal(await graph.inputValue(), String(n));
    assert.equal(
      await page.locator(".scanChart small").first().innerText(),
      value,
    );
    await page
      .locator(".scanLocation:visible")
      .filter({ hasText: "Frame " + n })
      .waitFor();
    await inspect(id, {
      ".scanPanel .segments": [153, 36],
      ".scanPanel .segments + .segments": [201, 36],
      ".scanChart": [249, 112],
      ".scanChart + .summaryProperty": [373, 22],
      ".scanActions": [407, 36],
      ".scanActions + .scanActions": [455, 36],
      ".scanActions + .summaryProperty": [503, 22],
    });
  }
  await click("Deepest");
  await graph.press("Home");
  await inspect("15.11", {
    ".scanChart": [153, 112],
    ".scanChart + .summaryProperty": [277, 22],
    ".scanActions": [311, 36],
    ".scanPanel .infoBox": [359, 72],
  });
  assert(await button("Sculpt here").isDisabled());
  await click("Next hit");
  assert.equal(await graph.inputValue(), "42");
  await click("Previous hit");
  assert.equal(await graph.inputValue(), "78");
  await click("Reduce clipping");
  await inspect("15.09", {
    ".scanPanel h3": [153, 24],
    ".scanPanel .segments": [189, 36],
    ".scanPanel .dialogItem": [237, 56],
    ".scanPanel .summaryRow": [305, 36],
    ".scanPanel .infoBox": [405, 72],
  });
  await click("Reference");
  assert.equal(await page.locator(".scanPanel .dialogItem").count(), 0);
  await click("Check clip");
  await click("Reduce clipping");
  await page.getByText("Report out of date").waitFor();
  assert.equal(await page.evaluate(() => window.actions.at(-1).mode), "refine");
  assert.equal(await graph.count(), 0);
  await inspect("15.10", {
    ".scanPanel .infoBox": [153, 79],
    ".scanChart": [244, 112],
    ".scanPanel .summaryProperty": [368, 22],
    ".scanPanel .summaryProperty + .summaryProperty": [402, 22],
  });
  await click("Scan again");
  await click("Deepest");
  await click("Sculpt here");
  await page.locator(".scanPin").waitFor();
  await page
    .locator(".scanLocation:visible")
    .filter({ hasText: "Reference" })
    .waitFor();
  await measure("15.08", {
    ".scanLocation": [664.5, 433.5, 35, 35],
    ".scanLocation > span": [712, 436, null, 30],
  });
  await inspect("15.08", {
    ".scanPin": [249, 56],
    ".sculptTools": [317, 120],
    ".brushReach": [449, 36],
    ".brushHistory": [625, 36],
  });
  assert.match(await page.locator(".scanPin").innerText(), /frame 76/);
  assert.equal(await button("Inflate").getAttribute("aria-pressed"), "true");
  // Skin five millimetres in front of the garment wins the default ray test. Only a dab at the pin can reach the garment.
  await page.mouse.click(810, 450);
  assert.equal(
    await page.evaluate(() => window.actions.at(-1).type),
    "beginBrush",
  );
  await page.mouse.click(682, 450);
  await page.waitForFunction(() =>
    window.actions.some(
      (a) =>
        a.type === "brush" &&
        a.stroke.tool === "inflate" &&
        a.stroke.amount === 1.5,
    ),
  );
  await page.locator(".scanPin").waitFor({ state: "detached" });
  assert(await page.locator(".scanLocation").isHidden());
  await click("Done");
  await page.locator(".fitActions").waitFor();
}
