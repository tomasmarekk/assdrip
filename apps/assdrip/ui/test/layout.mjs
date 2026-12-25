import { checkShareScreens } from "./share-layout.mjs";
import { checkExportScreens } from "./export-layout.mjs";
import { checkProjectScreens } from "./project-layout.mjs";
import { checkAreaScreens } from "./area-layout.mjs";
import { checkPlacementScreens } from "./placement-layout.mjs";
import { checkImportScreens } from "./import-layout.mjs";
import { checkLibraryScreens } from "./library-layout.mjs";
import { checkScanScreens } from "./scan-layout.mjs";
import { checkStackScreens } from "./stack-layout.mjs";
import { checkOutfitScreens } from "./outfit-layout.mjs";
import { checkPlaybackScreens } from "./playback-layout.mjs";
import { checkMaskScreens } from "./mask-layout.mjs";
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { preview } from "vite";
import { chromium } from "playwright-core";
import { checkBrushScreens } from "./brush-layout.mjs";
import { checkCharacterScreens } from "./character-layout.mjs";
import { installBridge } from "./desktop-fixture.mjs";

// Design coordinates are relative to the content area, excluding the Windows
// frame. After npm run build, run npm run test:layout. STUDIO_CAPTURE writes
// screenshots and measurements locally. For pixel checks set STUDIO_REFERENCES
// to the directory of full 1x Figma frames plus header.png, context-hints.png,
// and the six toolbar exports 18.01.caption.png through 18.06.caption.png.
// Never store character files or design screenshots in the repository.
const output = process.env.STUDIO_CAPTURE;
const references = process.env.STUDIO_REFERENCES;
if (output) mkdirSync(output, { recursive: true });
const errors = [],
  metrics = [],
  failures = [];
let measured = 0;
let contextBackground;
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
  const openStudio = async (scenario, deviceScaleFactor = 1) => {
    const current = await browser.newPage({
      viewport: { width: 1440, height: 910 },
      deviceScaleFactor,
    });
    current.setDefaultTimeout(6000);
    current.on("pageerror", (err) => errors.push(err.message));
    await current.addInitScript(installBridge, scenario);
    await current.goto(server.resolvedUrls.local[0]);
    return current;
  };
  for (const scale of [1, 1.25, 1.5, 2]) {
    const sample = await openStudio({ pieces: [] }, scale);
    const mark = sample.getByRole("img", { name: "AssDrip", exact: true });
    const dimensions = await mark.evaluate(async (img) => {
      await img.decode();
      return [
        img.naturalWidth,
        img.naturalHeight,
        img.currentSrc.startsWith("data:image/svg+xml") ||
          img.currentSrc.endsWith(".svg"),
      ];
    });
    assert.deepEqual(dimensions, [96, 16, scale !== 1]);
    await sample.close();
  }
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
    fixture: { swatches: [0xff805030, 0xff00ffff] },
    dirty: false,
    pieces: parts.map((name) => ({
      name,
      ...(name === "Jacket"
        ? {
            materials: [
              {
                name: "Outer fabric",
                color: [1, 1, 1],
                base: 0,
                orm: 1,
                normal: null,
                roughness: 0.7,
                metallic: 0,
              },
            ],
          }
        : {}),
      movement: name === "Jacket" ? 1 : 0,
      canUndo: true,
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
  const dialogs = new Map(),
    frames = new Set(),
    bounds = {};
  const measure = async (label, expected, keepPointer = false) => {
    if (!keepPointer) await settle();
    const box = expected[".py-dialog"];
    // The compact dialog family shares a 38px badge and a 32px close target.
    if (box && box[2] <= 680) {
      const [x, y, w] = box;
      dialogs.set(label, box);
      expected = {
        ...expected,
        ".dialog .py-heading-panel .tileIcon": [x + 25, y + 21, 38, 38],
        ".dialog .py-heading-panel .tileIcon svg": [x + 35, y + 31, 18, 18],
      };
    }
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
      (bounds[label] ??= []).push([selector, box, actual[selector]]);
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
    frames.add(id);
    const dialogBox = dialogs.get(id);
    const modal = id === "14.02";
    const pendingMaterials = id === "13.04";
    const panel = [
      "01.02",
      "03.02",
      "05.02",
      "07.02",
      "09.02",
      "10.05",
      "10.06",
      "10.07",
      "10.08",
      "10.09",
      "10.10",
      "10.11",
      "11.01",
      "11.02",
      "11.03",
      "11.04",
      "11.05",
      "11.06",
      "11.07",
      "11.08",
      "11.09",
      "11.10",
      "11.11",
      "11.13",
      "12.01",
      "12.02",
      "12.03",
      "12.04",
      "12.05",
      "12.06",
      "12.07",
      "12.08",
      "12.09",
      "12.10",
      "12.11",
      "12.12",
      "12.13",
      "14.07",
      "15.04",
    ].includes(id);
    if (panel) {
      const title = page.locator(".panelHeading:visible h2").first();
      await title.waitFor();
      await settle();
      assert.deepEqual(
        await title.evaluate((el) => {
          const font = getComputedStyle(el);
          return [
            font.fontFamily.split(",")[0],
            font.fontWeight,
            font.fontSize,
            font.lineHeight,
            document.fonts.check("500 16px Geist"),
          ];
        }),
        ["Geist", "500", "16px", "24px", true],
        id + " panel type",
      );
    }
    const overviewScreen = id === "01.01";
    const compare =
      header ||
      modal ||
      panel ||
      pendingMaterials ||
      dialogBox ||
      overviewScreen;
    if (!output && !(references && compare)) return;
    const png = await page.screenshot({
      animations: "disabled",
      ...(id === "header"
        ? { clip: { x: 0, y: 0, width: 1440, height: 64 } }
        : {}),
    });
    if (output) writeFileSync(join(output, id + ".actual.png"), png);
    if (!references || !compare) return;
    // The full Figma frame clips the top corners, whereas Windows rounds
    // them outside the webview. Test every button pixel on the source toolbar.
    const suffix = header && id !== "header" ? ".caption.png" : ".png";
    const reference = readFileSync(join(references, id + suffix));
    const scores = await page.evaluate(
      async ({
        pair,
        modal,
        panel,
        fabric,
        pendingMaterials,
        dialogBox,
        overviewScreen,
      }) => {
        const height =
          modal || fabric || dialogBox || overviewScreen
            ? 910
            : panel
              ? 130
              : 64;
        const images = await Promise.all(
          pair.map(async (data) => {
            const blob = await fetch("data:image/png;base64," + data).then(
              (r) => r.blob(),
            );
            const bitmap = await createImageBitmap(blob);
            if (bitmap.width !== 1440 || bitmap.height < height)
              throw Error("Expected a 1440 px wide frame or toolbar");
            const ctx = new OffscreenCanvas(1440, height).getContext("2d");
            ctx.drawImage(bitmap, 0, 0);
            bitmap.close();
            return ctx.getImageData(0, 0, 1440, height).data;
          }),
        );
        const regions = pendingMaterials
          ? [["dimmed wordmark", 20, 16, 100, 32]]
          : panel
            ? [["panel icon", 1124, 82, 36, 36]]
            : (dialogBox && !modal) || overviewScreen
              ? []
              : ["minimize", "maximize/restore", "close"].map((name, i) => [
                  name,
                  1302 + 46 * i,
                  0,
                  46,
                  64,
                ]);
        if (overviewScreen) {
          // Figma 01.01, centres of stationary glyphs independent of profile data.
          const icons = [
            ["New character", 228, 94],
            ["Body picker", 225, 147],
            ["Body type", 24, 200],
            ["Appearance", 188, 200],
            ["Visibility", 228, 200],
            ["New layer", 228, 255],
            ["Empty wardrobe", 130, 342],
            ["My garments", 22, 764],
            ["Motion library", 22, 804],
            ["Motion link", 239, 804],
            ["Overview", 1142, 100],
            ["Menu", 1412, 100],
            ["Character picker", 1402, 181],
            ["Clip", 1150, 436],
            ["Clip link", 1402, 436],
            ["New", 173, 32],
            ["Open", 209, 32],
            ["Save", 245, 32],
            ["Copy", 281, 32],
            ["Undo", 322, 32],
            ["Redo", 358, 32],
          ];
          for (const [label, x, y] of icons)
            regions.push([label, x - 15, y - 15, 30, 30]);
          regions.push(
            ["Body type text", 39, 190, 85, 20, true],
            ["Drop hint", 30, 406, 200, 40, true],
            ["Body heading", 1124, 221, 99, 24, true],
            ["Hair label", 1124, 325, 132, 22, true],
            ["Inspector hint", 1124, 525, 296, 40, true],
          );
        }
        if (dialogBox) {
          const [x, y, w] = dialogBox;
          regions.push(
            ["dialog icon", x + 25, y + 21, 38, 38],
            ["dialog close", x + w - 57, y + 24, 32, 32],
          );
        }
        if (
          !panel &&
          !modal &&
          !pendingMaterials &&
          !dialogBox &&
          !overviewScreen
        )
          regions.push(["wordmark", 20, 16, 100, 32]);
        if (fabric) regions.push(["fabric waves", 414, 857, 32, 34]);
        if (modal)
          regions.push(
            ["inactive toolbar", 680, 0, 110, 64],
            ["dimmed sidebar", 10, 70, 200, 10],
            ["dialog border", 442, 316, 10, 340],
            ["dialog corner", 442, 211, 24, 24],
            ["selected row", 681, 402, 234, 54],
            ["checkbox", 943, 419, 20, 20],
            ["motion icon", 477, 413, 32, 32],
          );
        return regions.map(([control, left, top, w, h, text]) => {
          // Thin Lucide paths have few solid pixels. Compare the icon in
          // place against translating just its strokes one pixel each way,
          // without counting the badge corners or the neighbouring label.
          const glyph =
            (overviewScreen && !text) ||
            panel ||
            control === "dialog icon" ||
            control === "dialog close";
          const shifts = glyph ? [4, -4, 1440 * 4, -1440 * 4] : [];
          const errors = shifts.map(() => 0);
          let inkError = 0;
          // Labels sit on a uniform surface. Integrate their contrast against
          // the corner pixel so ClearType fringes don't count as extra stems.
          const contrast = [0, 0];
          const origin = (1440 * top + left) * 4;
          let total = 0,
            worst = 0,
            flat = 0,
            large = 0;
          for (let y = top; y < top + h; y++)
            for (let x = left; x < left + w; x++) {
              const offset = (1440 * y + x) * 4;
              let delta = 0;
              for (let c = 0; c < 3; c++)
                delta = Math.max(
                  delta,
                  Math.abs(images[0][offset + c] - images[1][offset + c]),
                );
              if (text) {
                for (let i = 0; i < 2; i++)
                  for (let c = 0; c < 3; c++)
                    contrast[i] += Math.abs(
                      images[i][offset + c] - images[i][origin + c],
                    );
              }
              // The tick has only a one-pixel stroke. Measure every edge
              // separately from the solid white interior of its 20px square.
              worst = Math.max(worst, delta);
              if (images[1][offset] === 255) flat = Math.max(flat, delta);
              if (
                glyph &&
                Math.abs(x - left - w / 2) <= 10 &&
                Math.abs(y - top - h / 2) <= 10
              ) {
                inkError += delta;
                for (const [i, shift] of shifts.entries()) {
                  let shifted = 0;
                  for (let c = 0; c < 3; c++)
                    shifted = Math.max(
                      shifted,
                      Math.abs(
                        images[0][offset + c + shift] - images[1][offset + c],
                      ),
                    );
                  errors[i] += shifted;
                }
              }
              total += delta;
              if (delta > 40) large++;
            }
          return {
            control,
            mean: total / (w * h),
            large,
            worst,
            flat,
            ...(text
              ? { inkRatio: contrast[0] / Math.max(1, contrast[1]) }
              : {}),
            ...(glyph
              ? {
                  shiftError: Number(
                    (inkError / Math.max(1, Math.min(...errors))).toFixed(3),
                  ),
                }
              : {}),
          };
        });
      },
      {
        pair: [png, reference].map((b) => b.toString("base64")),
        modal,
        panel,
        pendingMaterials,
        fabric: id === "01.02",
        dialogBox,
        overviewScreen,
      },
    );
    for (const score of scores) {
      metrics.push({ id, ...score });
      // Two rasterizers can disagree on antialiased edge pixels. Fail on
      // shifted strokes, missing icons or a different button background.
      if (score.inkRatio !== undefined) {
        if (Math.abs(score.inkRatio - 1) > 0.12 || score.mean > 19)
          failures.push([id, score]);
      } else if (score.shiftError !== undefined) {
        // The aligned glyph must be at least twice as close as every
        // one-pixel shift. Also reject absent or recolored strokes.
        if (score.shiftError >= 0.5 || score.worst > 90 || score.mean > 3)
          failures.push([id, score]);
      } else if (score.control === "checkbox") {
        if (score.flat > 1 || score.worst > 34 || score.mean > 3)
          failures.push([id, score]);
      } else if (score.mean > 1.5 || score.large > 8)
        failures.push([id, score]);
    }
  };
  await page.locator(".layer").filter({ hasText: "Jacket" }).click();
  await page.locator(".fitActions").waitFor();
  assert.equal(await button("Fabric preview").innerText(), "Fabric off");
  await button("Fabric preview").click();
  await page.locator('.timeline .fabric-toggle[aria-pressed="true"]').waitFor();
  assert.equal(await button("Fabric preview").innerText(), "Fabric on");
  await measure("01.02", {
    ".brand": [20, 16, 100, 32],
    ".brand img": [22, 24, 96, 16],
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
    ".pieces .layer:first-child .layerPreview": [40, 373, 32, 32],
    ".pieces .layer.selected .layerPreview": [41, 520, 32, 32],
    ".leftBottom": [0, 736, 260, 102],
    ".camera": [587.5, 71, 181, 32],
    ".viewLabel": [260, 750, 844, 88],
    ".viewLabel > svg": [276, 811, 14, 14],
    ".viewLabel > span": [299, 810, null, 16],
    ".viewLabel kbd": [966, 808, 22, 20],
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
    ".timeline .fabric-toggle span": [448, 864, null, 20],
    ".timeline .fabric-toggle svg": [424, 866, 16, 16],
    ".timeline .py-thumb": [530, 868, 14, 14],
    ".timeline .counter": [1211, 857, 106, 34],
    ".timeline .clip-name": [20, 855, 175, 38],
    ".timeline .row": [224, 858, 176, 32],
  });
  await page.locator(".pieces .layer.selected img.thumb").waitFor();
  assert.equal(
    await page
      .locator(".pieces .layer.selected .layerPreview")
      .evaluate((el) => getComputedStyle(el).backgroundColor),
    "rgb(10, 10, 10)",
  );
  await capture("01.02");
  // Check hit testing against the live canvas, including the text line.
  const targets = await page.evaluate(() =>
    [752, 781, 811, 837].map((y) => document.elementFromPoint(350, y)?.tagName),
  );
  assert.deepEqual(targets, ["CANVAS", "CANVAS", "CANVAS", "CANVAS"]);
  await page.locator(".viewLabel button").click({ trial: true });
  if (references) {
    const sample = await page.addStyleTag({
      content:
        ".stage {background:#2e3138!important} .stage>canvas{visibility:hidden}",
    });
    const png = await page
      .locator(".viewLabel")
      .screenshot({ animations: "disabled" });
    await sample.evaluate((el) => el.remove());
    if (output) writeFileSync(join(output, "context-hints.actual.png"), png);
    const ref = readFileSync(join(references, "context-hints.png"));
    const score = await page.evaluate(
      async (pair) => {
        const channels = await Promise.all(
          pair.map(async (data) => {
            const blob = await fetch("data:image/png;base64," + data).then(
              (r) => r.blob(),
            );
            const bitmap = await createImageBitmap(blob);
            if (bitmap.width !== 844 || bitmap.height !== 88)
              throw Error("Expected an 844 x 88 context strip");
            const ctx = new OffscreenCanvas(844, 88).getContext("2d");
            ctx.fillStyle = "#2e3138";
            ctx.fillRect(0, 0, 844, 88);
            ctx.drawImage(bitmap, 0, 0);
            bitmap.close();
            // Empty space between the orbit hints and the F key spans all five stops.
            return ctx.getImageData(400, 0, 240, 88).data;
          }),
        );
        let sum = 0,
          worst = 0;
        for (let i = 0; i < channels[0].length; i += 4) {
          const delta = Math.max(
            ...[0, 1, 2].map((c) =>
              Math.abs(channels[0][i + c] - channels[1][i + c]),
            ),
          );
          sum += delta;
          worst = Math.max(worst, delta);
        }
        return { mean: sum / (240 * 88), worst };
      },
      [png, ref].map((buf) => buf.toString("base64")),
    );
    contextBackground = score;
    console.log("Context hints background", score);
    if (score.mean > 1.5 || score.worst > 4)
      failures.push(["Context hints", score]);
  }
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
      ".stage > canvas": [left, 64, right - left, height - 136],
      ".viewLabel": [left, height - 160, right - left, 88],
      ...(width === 970
        ? { ".compactHints:last-child": [541, 538, 81, 20] }
        : {}),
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
  const dialog = async (id, box, anchors = {}) => {
    await page.locator(".py-dialog").waitFor();
    await measure(id, { ".py-dialog": box, ...anchors });
    await capture(id);
    await page.keyboard.press("Escape");
    await page.locator(".py-dialog").waitFor({ state: "detached" });
  };
  const layer = (name) =>
    page.locator(".layer-main").filter({ hasText: name }).click();
  await button("Discard").click();
  await dialog("02.10", [455, 333, 530, 308], {
    ".discardItem": [480, 489, 480, 56],
  });
  await layer("Tie");
  await dialog("02.11", [445, 308, 550, 358], {
    ".switchItem": [470, 444, 500, 56],
    ".switchItem + .switchItem": [470, 514, 500, 56],
  });
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "endBrush").length,
    ),
    0,
  );
  for (const [id, tool, reach, keys] of [
    ["02.01", "Move", 449, 561],
    ["02.03", "Deflate", 449, 625],
    ["02.04", "Smooth", 449, 625],
    ["02.05", "Relax", 457, 627],
    ["02.06", "Freeze", 449, 609],
    ["02.07", "Unfreeze", 449, 609],
    ["02.08", "Freeze", 469, 565],
  ]) {
    await page
      .locator(".sculptTools")
      .getByRole("button", { name: tool, exact: true })
      .click();
    await button(
      id === "02.08"
        ? "Connected part"
        : id === "02.03" || id === "02.05"
          ? "Through layers"
          : "Surface",
    ).click();
    await measure(id, {
      ".brushModes": [1124, tool === "Relax" ? 199 : 201, 296, 36],
      ".brushReach": [1124, reach, 296, 36],
      ".brushKeys": [1124, keys, 296, 22],
      ".brushHistory": [1124, keys + (tool === "Relax" ? 32 : 34), 296, 36],
      ...(tool.endsWith("reeze")
        ? { ".frozenSummary": [1124, keys - 48, 296, 36] }
        : {}),
    });
    await capture(id);
  }
  await button("Surface").click();
  await button("Outfit preview · V").click();
  await measure("02.09", {
    ".previewStatus": [1124, 201, 296, 32],
    ".previewMotion": [1124, 245, 296, 56],
    ".brushReview .py-choice": [1124, 313, 296, 32],
    ".brushHistory": [1124, 445, 296, 36],
    ".brushReview .infoBox": [1124, 493, 296, 56],
  });
  await capture("02.09");
  await button("Play preview").click();
  await button("Pause preview").click();
  await button("Edit").click();
  await button("Weights").click();
  await measure("03.02", {
    ".weightTools": [1124, 249, 296, 54],
    ".brushPanel .py-field": [1124, 403, 296, 40],
  });
  await capture("03.02");
  await button("Target").click();
  await page.locator(".paintBone").waitFor();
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
  await button("Materials").click();
  await page.getByText("Texture tint", { exact: true }).waitFor();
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
  await page.locator(".fitActions button").nth(1).click();
  await page.locator(".sculptTools").waitFor();
  await layer("Tie");
  await button("Done and switch").click();
  await page.locator(".layer.selected").filter({ hasText: "Tie" }).waitFor();
  const end = await page.evaluate(() =>
    window.actions.filter((a) => a.type === "endBrush"),
  );
  assert.equal(end.length, 2);
  assert(end.every((a) => a.discard === false));
  await page.locator(".fitActions button").nth(1).click();
  await button("Discard").click();
  await button("Discard strokes").click();
  await page.locator(".fitActions").waitFor();
  assert.equal(
    await page.evaluate(
      () => window.actions.filter((a) => a.type === "endBrush").at(-1).discard,
    ),
    true,
  );
  await page.close();

  page = await openStudio({
    name: "Sample",
    pieces: [{ name: "Jacket" }],
    outfits: [],
  });
  await page.locator(".layer").click();
  await page.locator(".fitActions button").first().click();
  await button("Self-position").waitFor();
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
  await page.getByLabel("Hex color", { exact: true }).fill("#fail");
  assert(await button("Choose area").isDisabled());
  await page.getByLabel("Hex color", { exact: true }).press("Escape");
  assert(await button("Choose area").isEnabled());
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
      hair: true,
      skin: false,
      bones: 1,
      boneNames: ["root"],
      faces: 1,
      project: "sample",
    },
  });

  await page.locator(".empty").waitFor();
  const overview = {
    ".characterCard .bodyControls": [16, 184, 228, 32],
    ".shelf h2": [16, 245, null, 20],
    ".shelf .quantity": [71, 245, 24, 20],
    ".leftBottom kbd": [223, 754, 23, 20],
    ".empty": [16, 298, 228, 216],
    ".empty small": [33, 407, 194, 40],
    ".empty .tileIcon": [109, 321, 42, 42],
    ".overview .person": [1124, 153, 296, 56],
    ".overview .person small": [1180, 183.5, 204, 16],
    ".overview h3": [1124, 221, 296, 24],
    ".overview dl": [1124, 257, 296, 103],
    ".overview dl > div:last-child": [1124, 325, 296, 22],
    ".overview h3:nth-of-type(2)": [1124, 372, 296, 24],
    ".overview .panelAction": [1124, 408, 296, 56],
    ".overview .panelAction strong": [1176, 417.5, 208, 20],
    ".overview .panelAction small": [1176, 438.5, 208, 16],
    ".overview p": [1124, 525, 296, 40],
    ".panelFooter button": [1124, 786, 296, 36],
    ".timeline .py-thumb": [414, 868, 14, 14],
  };
  await measure("01.01", overview);
  await capture("01.01");
  const caption = async (id) => {
    await measure(id, overview, true);
    await capture(id, true);
  };
  await button("Maximize").click();
  await button("Restore").waitFor();
  await settle();
  await caption("18.01");
  await button("Restore").hover();
  await caption("18.03");
  await button("Restore").click();
  await button("Minimize").hover();
  await caption("18.02");
  await button("Close window").hover();
  await caption("18.04");
  await page.mouse.down();
  await caption("18.05");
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
  await caption("18.06");
  await page.evaluate(() => {
    delete document.hasFocus;
    window.dispatchEvent(new Event("focus"));
  });

  await button("Visible").click();
  await button("Hidden").click();
  await button("Visible").waitFor();

  // Scan the synthetic body's center column. The triangle's base should
  // leave space for footwear above the overlay, which starts at y=750.
  const strip = await page.screenshot({
    clip: { x: 682, y: 700, width: 1, height: 80 },
  });
  const baseline = await page.evaluate(async (data) => {
    const blob = await fetch("data:image/png;base64," + data).then((r) =>
      r.blob(),
    );
    const bitmap = await createImageBitmap(blob);
    const ctx = new OffscreenCanvas(1, 80).getContext("2d");
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close();
    const pixels = ctx.getImageData(0, 0, 1, 80).data;
    for (let i = 79; i >= 0; i--)
      if (pixels[i * 4] - pixels[i * 4 + 2] > 30) return i + 700;
    return -1;
  }, strip.toString("base64"));
  assert(baseline >= 726 && baseline <= 733, "Body baseline at " + baseline);

  await button("Motion library").click();
  await dialog("14.01", [442, 268, 556, 438], {
    ".motionRows": [467, 508, 506, 56],
  });
  await button("Close window").click();
  await dialog("18.07", [442, 320, 556, 334]);
  for (const test of [
    checkBrushScreens,
    checkMaskScreens,
    checkPlaybackScreens,
    checkOutfitScreens,
    checkScanScreens,
    checkStackScreens,
    checkLibraryScreens,
    checkImportScreens,
    checkPlacementScreens,
    checkAreaScreens,
    checkProjectScreens,
    checkExportScreens,
    checkShareScreens,
    checkCharacterScreens,
  ])
    await test({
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
  // A stale screenshot from an older test run cannot fill a gap in coverage.
  const chapterLengths = [
    10, 11, 9, 10, 9, 10, 10, 12, 10, 11, 13, 13, 11, 11, 11, 13, 9, 13,
  ];
  const pad = (n) => String(n).padStart(2, "0");
  chapterLengths.forEach((size, i) => {
    for (let j = 1; j <= size; j++) {
      const id = pad(i + 1) + "." + pad(j);
      if (!frames.has(id) || !bounds[id]?.length)
        failures.push([id, "missing capture or measurement"]);
    }
  });
  if (metrics.length)
    console.table(metrics.map((m) => ({ ...m, mean: m.mean.toFixed(3) })));
  if (output)
    writeFileSync(
      join(output, "measurements.json"),
      JSON.stringify(
        { measured, metrics, contextBackground, errors, failures, bounds },
        null,
        2,
      ),
    );
  assert.deepEqual(errors, []);
  assert.deepEqual(failures, []);
  console.log(measured + " design bounds verified at 4 window sizes.");
} finally {
  await browser?.close();
  await server.close();
}
