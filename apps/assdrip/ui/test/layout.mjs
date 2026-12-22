import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { preview } from "vite";
import { chromium } from "playwright-core";
import { checkCharacterScreens } from "./character-layout.mjs";
import { installBridge } from "./desktop-fixture.mjs";

// Design coordinates are relative to the content area, excluding the Windows
// frame. After npm run build, run npm run test:layout. STUDIO_CAPTURE writes
// screenshots and measurements locally. For pixel checks set STUDIO_REFERENCES
// to the directory of 1x Figma PNGs (header.png and 18.01.png to 18.06.png).
// Never store character files or design screenshots in the repository.
const output = process.env.STUDIO_CAPTURE;
const references = process.env.STUDIO_REFERENCES;
if (output) mkdirSync(output, { recursive: true });
const errors = [],
  metrics = [],
  failures = [];
let measured = 0;
const server = await preview({
  preview: { host: "127.0.0.1", port: 0, open: false },
});
let browser;
try {
  browser = await chromium.launch({
    channel: process.env.STUDIO_BROWSER || "chrome",
    // Exercise classic scrollbars like the Windows desktop, even in headless mode.
    ignoreDefaultArgs: ["--hide-scrollbars"],
    args: ["--enable-unsafe-swiftshader"],
  });
  const openStudio = async (scenario) => {
    const current = await browser.newPage({
      viewport: { width: 1440, height: 910 },
      deviceScaleFactor: 1,
    });
    current.setDefaultTimeout(6000);
    current.on("pageerror", (err) => errors.push(err.message));
    await current.addInitScript(installBridge, scenario);
    await current.goto(server.resolvedUrls.local[0]);
    return current;
  };
  const parts = [
    "Trousers",
    "Shirt",
    "Tie",
    "Jacket",
    "Hat",
    "Right shoe",
    "Left shoe",
  ];
  let page = await openStudio({
    name: "Sample - Suit",
    dirty: false,
    pieces: parts.map((name) => ({
      name,
      movement: name === "Jacket" ? 1 : 0,
      weighted: true,
      fit: true,
    })),
    outfits: [{ name: "Suit", layers: parts.map((_, i) => i) }],
    clip: { identity: "sample", name: "Walk", frames: 121, fps: 30 },
  });

  const button = (name) =>
    page.getByRole("button", { name, exact: true }).first();
  const settle = async () => {
    await page.mouse.move(400, 310);
    await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      );
    });
  };
  const measure = async (label, expected) => {
    await settle();
    const actual = await page.evaluate(
      (keys) =>
        Object.fromEntries(
          keys.map((selector) => {
            const element = document.querySelector(selector);
            if (!element) return [selector, null];
            const { x, y, width, height } = element.getBoundingClientRect();
            return [selector, [x, y, width, height]];
          }),
        ),
      Object.keys(expected),
    );
    for (const [selector, box] of Object.entries(expected)) {
      measured++;
      if (
        !actual[selector] ||
        box.some(
          (n, i) => n !== null && Math.abs(actual[selector][i] - n) > 0.5,
        )
      )
        failures.push([label, selector, box, actual[selector]]);
    }
  };
  const capture = async (id, header = false) => {
    if (!output && !(references && header)) return;
    const png = await page.screenshot({
      animations: "disabled",
      ...(header ? { clip: { x: 0, y: 0, width: 1440, height: 64 } } : {}),
    });
    if (output) writeFileSync(join(output, id + ".actual.png"), png);
    if (!references || !header) return;
    const reference = readFileSync(join(references, id + ".png"));
    const scores = await page.evaluate(
      async (pair) => {
        const images = await Promise.all(
          pair.map(async (data) => {
            const blob = await fetch("data:image/png;base64," + data).then(
              (r) => r.blob(),
            );
            const bitmap = await createImageBitmap(blob);
            if (bitmap.width !== 1440 || bitmap.height < 64)
              throw Error("Expected a 1440 px wide frame or toolbar");
            const ctx = new OffscreenCanvas(1440, 64).getContext("2d");
            ctx.drawImage(bitmap, 0, 0);
            bitmap.close();
            return ctx.getImageData(0, 0, 1440, 64).data;
          }),
        );
        return ["minimize", "maximize/restore", "close"].map(
          (control, index) => {
            let total = 0,
              large = 0;
            const left = 1302 + 46 * index;
            for (let y = 0; y < 64; y++)
              for (let x = left; x < left + 46; x++) {
                const offset = (1440 * y + x) * 4;
                let delta = 0;
                for (let c = 0; c < 3; c++)
                  delta = Math.max(
                    delta,
                    Math.abs(images[0][offset + c] - images[1][offset + c]),
                  );
                total += delta;
                if (delta > 40) large++;
              }
            return { control, mean: total / (46 * 64), large };
          },
        );
      },
      [png, reference].map((b) => b.toString("base64")),
    );
    for (const score of scores) {
      metrics.push({ id, ...score });
      // Two rasterizers can disagree on antialiased edge pixels. Fail on
      // shifted strokes, missing icons or a different button background.
      if (score.mean > 1.5 || score.large > 8) failures.push([id, score]);
    }
  };
  await page.locator(".layer").filter({ hasText: "Jacket" }).click();
  await page.locator(".fitActions").waitFor();
  await button("Fabric preview").click();
  await measure("01.02", {
    ".fileTools": [157, 16, 217, 32],
    ".crumb": [411, 22, null, 20],
    ".windowBar .compactAction": [905, 16, 86, 32],
    ".characterCard": [0, 64, 260, 164],
    ".characterCard .person": [16, 118, 228, 58],
    ".shelf .py-field": [12, 318, 236, 40],
    ...Object.fromEntries(
      parts.map((_, i) => [
        ".pieces .layer:nth-child(" + (i + 1) + ")",
        [12, 365 + 49 * i, 236, 48],
      ]),
    ),
    ".leftBottom": [0, 736, 260, 102],
    ".camera": [587.5, 71, 181, 32],
    ".viewLabel": [260, 798, 844, 40],
    ".panelHeading .tileIcon": [1124, 82, 36, 36],
    ".segments": [1124, 153, 296, 36],
    ".fitStatus": [1124, 199, 296, 32],
    ".fitStatus + .equal": [1124, 241, 296, 36],
    ...Object.fromEntries(
      [0, 1, 2].map((i) => [
        ".fitActions button:nth-child(" + (i + 1) + ")",
        [1124, 321 + 66 * i, 296, 56],
      ]),
    ),
    ".layerPanelToggle": [1124, 564, 296, 36],
    ".panelFooter button": [1124, 746, 296, 36],
    ".timeline .fabric-toggle": [414, 857, 102, 34],
    ".timeline .fabric-toggle span": [null, 864, null, 20],
    ".timeline .py-thumb": [530, 868, 14, 14],
    ".timeline .counter": [1211, 857, 106, 34],
    ".timeline .clip-name": [20, 855, 175, 38],
    ".timeline .row": [224, 858, 176, 32],
  });
  await capture("01.02");
  const glyph = await button("Maximize")
    .locator("rect")
    .evaluate((e) => {
      const b = e.getBoundingClientRect();
      return [
        b.x,
        b.y,
        b.width,
        b.height,
        e.rx.baseVal.value,
        getComputedStyle(e).strokeWidth,
      ];
    });
  assert.deepEqual(glyph, [1366, 27, 10, 10, 1, "1px"]);
  await capture("header", true);
  await button("Maximize").click();
  await button("Restore").waitFor();
  await settle();
  await capture("18.01", true);
  await button("Restore").hover();
  await capture("18.03", true);
  await button("Restore").click();
  await button("Minimize").hover();
  await capture("18.02", true);
  await button("Close window").hover();
  await capture("18.04", true);
  await page.mouse.down();
  await capture("18.05", true);
  await page.mouse.move(400, 310);
  await page.mouse.up();
  await page.evaluate(() => {
    Object.defineProperty(document, "hasFocus", {
      configurable: true,
      value: () => false,
    });
    window.dispatchEvent(new Event("blur"));
  });
  await page.locator('.windowBar[data-active="false"]').waitFor();
  await capture("18.06", true);
  await page.evaluate(() => {
    delete document.hasFocus;
    window.dispatchEvent(new Event("focus"));
  });
  await button("Fabric preview").click();
  await page.locator(".fitActions button").nth(1).click();
  await page.locator(".sculptTools").waitFor();
  for (const [id, width, height, left, toolY, reachY, radiusY, offsetY] of [
    ["18.11", 970, 640, 60, 158, 280, 353, 412],
    ["18.12", 1280, 720, 228, 210, 338, 414, 476],
    ["18.13", 1920, 1080, 260, 249, 449, 527, 591],
    ["02.02", 1440, 910, 260, 249, 449, 527, 591],
  ]) {
    await page.setViewportSize({ width, height });
    const right = width - 336,
      compact = height <= 740,
      x = right + (compact ? 18 : 20),
      w = compact ? 300 : 296;
    await measure(id, {
      ".windowBar": [0, 0, width, 64],
      ".left": [0, 64, left, height - 136],
      ".stage": [left, 64, right - left, height - 136],
      ".dock": [right, 64, 336, height - 136],
      ".timeline": [0, height - 72, width, 72],
      ".timeline .py-thumb": [532, height - 42, 14, 14],
      ".brushModes": [
        x,
        toolY - (width === 970 ? 43 : compact ? 46 : 48),
        w,
        36,
      ],
      ".sculptTools button:first-child": [x, toolY, (w - 18) / 4, 54],
      ".sculptTools button:nth-child(5)": [
        x,
        toolY + (compact ? (width === 970 ? 61 : 64) : 66),
        (w - 12) / 3,
        54,
      ],
      ".brushReach": [x, reachY, 296, 36],
      '.brushPanel [aria-label="Brush radius"]': [x, radiusY, 296, 20],
      '.brushPanel [aria-label="Offset"]': [x, offsetY, 296, 20],
      ...Object.fromEntries(
        [1, 2, 3].map((i) => [
          ".captionControls button:nth-child(" + i + ")",
          [width - 184 + 46 * i, 0, 46, 64],
        ]),
      ),
    });
    await capture(id);
    if (width === 970) {
      await button("More file actions").click();
      await button("Save a copy").waitFor();
      await page.keyboard.press("Escape");
      await button("Save a copy").waitFor({ state: "hidden" });
    }
  }
  await measure("02.02", { ".activeBrush": [281, 129, null, 30] });
  await button("Weights").click();
  await measure("03.02", {
    ".weightTools": [1124, 249, 296, 54],
    ".brushPanel .py-field": [1124, 403, 296, 40],
  });
  await capture("03.02");
  await button("Target").click();
  await page.getByText("Bone", { exact: true }).first().waitFor();
  await button("Fabric").click();
  await measure("04.01", {
    ".fabricTools": [1124, 235, 296, 113],
    ".brushReach": [1124, 378, 296, 36],
    ".brushHistory": [1124, 672, 296, 36],
  });
  await capture("04.01");
  // A scrollbar must consume the inset and leave the brush aligned.
  const scrollbar = await page.addStyleTag({
    content: ".brushPanel {overflow-y: scroll; scrollbar-width: auto;}",
  });
  await measure("04.01 classic scrollbar", {
    ".fabricTools": [1124, 235, 296, 113],
  });
  await scrollbar.evaluate((el) => el.remove());
  const overlay = await page.addStyleTag({
    content: ".brushPanel {scrollbar-width: none;}",
  });
  await measure("04.01 overlay scrollbar", {
    ".fabricTools": [1124, 235, 296, 113],
  });
  await overlay.evaluate((el) => el.remove());
  await button("Done").click();
  await page.locator(".fitActions").waitFor();
  const dialog = async (id, box, anchors = {}) => {
    await page.locator(".py-dialog").waitFor();
    await measure(id, { ".py-dialog": box, ...anchors });
    await capture(id);
    await page.keyboard.press("Escape");
    await page.locator(".py-dialog").waitFor({ state: "detached" });
  };
  await button("Materials").click();
  await measure("13.01", {
    ".finishEditor .py-select-trigger": [1124, 201, 296, 38],
    ".tintChips": [1124, 287, 296, 36],
    ".tintValue": [1124, 335, 296, 40],
    ".finishFactor": [1124, 387, 296, 52],
    ".finishEditor .infoBox": [1124, 515, 296, 56],
  });
  await capture("13.01");
  await page.locator(".segments button").last().click();
  await measure("13.05", {
    ".spacingSettings > .py-choice": [1124, 201, 296, 32],
    ".layerOptions > .py-choice": [1124, 245, 296, 32],
    ".followAmount .layerAmount": [1124, 289, 296, 52],
    ".layerTuning > .layerAmount": [1124, 387, 296, 52],
    ".layerTuning h3": [1124, 451, 296, 24],
  });
  await capture("13.05");
  await button("Fit").click();
  await page.locator(".fitActions button").last().click();
  await measure("05.01", {
    ".maskChoices h3": [1124, 153, 296, 24],
    ".maskChoices .panelAction": [1124, 189, 296, 56],
    ".maskChoices .infoBox": [1124, 470, 296, 72],
  });
  await capture("05.01");
  await button("Back to inspector").click();
  await button("Export").click();
  await dialog("16.01", [442, 273, 556, 428], {
    ".format": [467, 409, 506, 56],
    ".infoBox": [467, 549, 506, 56],
  });
  await button("Unreal Engine").click();
  await dialog("08.07", [442, 228, 556, 518], {
    ".dialog .panelAction": [467, 384, 506, 56],
  });
  await page.locator(".layer.selected").hover();
  await button("Remove Jacket").click();
  await dialog("01.09", [442, 306, 556, 362], {
    ".dialogItem": [467, 462, 506, 56],
  });
  await page.getByLabel("Search wardrobe").fill("coat 04");
  await measure("01.08", {
    ".searchMiss .infoBox": [12, 365, 236, 63],
    ".searchMiss strong": [50, 377, null, 20],
    ".searchMiss button": [12, 435, 236, 32],
  });
  await capture("01.08");
  await button("Clear search").click();
  assert.equal(await page.locator(".layer").count(), 7);
  await button("Rename").click();
  await measure("01.07", {
    ".orderPanel .segments": [1124, 153, 296, 36],
    ".orderPanel .py-field": [1124, 237, 296, 40],
    ".orderPanel .equal": [1124, 325, 296, 36],
    ".orderPanel .py-choice": [1124, 373, 296, 32],
    ".orderPanel .panelAction": [1124, 469, 296, 56],
    ".orderPanel + .panelFooter button": [1124, 746, 296, 36],
    ".orderPanel + .panelFooter button:last-child": [1124, 790, 296, 32],
  });
  await capture("01.07");
  await page.getByLabel("Garment name").fill("Draft");
  await button("Move up").click();
  await button("Cancel").click();
  assert.equal(
    await page.evaluate(() => window.actions.some((a) => a.type === "rename")),
    false,
  );
  await button("Rename").click();
  assert.equal(await page.getByLabel("Garment name").inputValue(), "Jacket");
  await page.getByLabel("Garment name").fill("Coat");
  await button("Apply name").click();
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "rename").at(-1)?.name,
    ),
    "Coat",
  );
  await button("Layer actions").click();
  await button("Start over").click();
  await dialog("01.10", [442, 306, 556, 362]);
  await page.close();

  page = await openStudio({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    outfits: [],
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await button("Position first").waitFor();
  await measure("10.08", {
    ".fitting .py-progress": [1124, 153, 296, 5],
    ".fitMethod": [1124, 170, 296, 36],
    ".areaChoices": [1124, 218, 296, 336],
    ".areaChoices button:first-child": [1124, 218, 95.33, 46],
  });
  await capture("10.08");
  await button("Review mesh").click();
  await page.locator(".fitting .dialogItem").waitFor();
  await measure("10.05", {
    ".fitting .dialogItem": [1124, 170, 296, 56],
    ".fitting .panelScroll hr": [1124, 282, 296, 1],
    ".fitting .py-select-trigger": [1124, 331, 296, 38],
    ".fitting .tintChips": [1124, 381, 296, 36],
    ".fitting .tintValue": [1124, 429, 296, 40],
  });
  await capture("10.05");
  await page.close();

  page = await openStudio({
    name: "Sample",
    pieces: [],
    outfits: [],
    dirty: true,
    clip: { identity: "sample", name: "Walk", frames: 121, fps: 30 },
    clips: [{ name: "Walk", path: "sample", frames: 121 }],
    profile: {
      hash: "sample",
      name: "Sample",
      skin: false,
      bones: 1,
      boneNames: ["root"],
      faces: 1,
      project: "sample",
    },
  });

  await page.locator(".empty").waitFor();
  await measure("01.01", {
    ".empty": [16, 298, 228, 216],
    ".empty .tileIcon": [109, 321, 42, 42],
    ".overview .person": [1124, 153, 296, 56],
    ".overview h3": [1124, 221, 296, 24],
    ".overview dl": [1124, 257, 296, null],
    ".panelFooter button": [1124, 786, 296, 36],
    ".timeline .py-thumb": [414, 868, 14, 14],
  });
  await capture("01.01");
  await button("Motion library").click();
  await dialog("14.01", [442, 268, 556, 438], {
    ".motionRows": [467, 508, 506, 56],
  });
  await button("Close window").click();
  await dialog("18.07", [442, 320, 556, 334]);
  await checkCharacterScreens({
    open: async (scenario) => {
      await page.close();
      page = await openStudio(scenario);
      return page;
    },
    button,
    measure,
    capture,
    dialog,
  });
  if (metrics.length)
    console.table(metrics.map((m) => ({ ...m, mean: m.mean.toFixed(3) })));
  if (output)
    writeFileSync(
      join(output, "measurements.json"),
      JSON.stringify({ measured, metrics, errors, failures }, null, 2),
    );
  assert.deepEqual(errors, []);
  assert.deepEqual(failures, []);
  console.log(measured + " design bounds verified at 4 window sizes.");
} finally {
  await browser?.close();
  await server.close();
}
