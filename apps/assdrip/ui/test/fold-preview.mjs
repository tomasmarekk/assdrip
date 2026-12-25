import assert from "node:assert/strict";
import { installBridge } from "./desktop-fixture.mjs";

// Two facing panels with separate rigid influences. The right edge of
// the atlas has no weave. Both panels intentionally share the same UVs.
function surfaces() {
  const side = 32,
    n = 2 * side * side,
    c = 12 * (side - 1) ** 2;
  const mesh = new Uint32Array(6 + 12 * n + c + 4);
  mesh.set([2, n, c, 2, 1, c]);
  const v = new Float32Array(mesh.buffer, 24, n * 12);
  let j = 6 + 12 * n;
  for (let i = 0; i < n; i++) {
    const x = i % side,
      y = Math.floor(i / side) % side,
      panel = Number(i >= n / 2);
    v.set(
      [
        (x - 15.5) * 0.032,
        0.4 + y * 0.032,
        0.21 - panel * 0.012,
        0,
        0,
        panel ? 1 : -1,
        0.1 + x * 0.026,
        0.1 + y * 0.026,
        panel,
        1,
        i,
        0,
      ],
      12 * i,
    );
    if (x && y) {
      mesh.set([i - side - 1, i - side, i, i - side - 1, i, i - 1], j);
      j += 6;
    }
  }
  new Float32Array(mesh.buffer, 4 * j, 4).set([0, 1, 1, 1]);
  const map = new Uint8Array(8 + 256 * 256 * 4);
  new Uint32Array(map.buffer, 0, 2).set([256, 256]);
  for (let y = 0; y < 256; y++)
    for (let x = 0; x < 256; x++) {
      const value =
        x > 165 ? 58 : 100 + ((x >> 1) % 2) * 15 + ((y >> 1) % 2) * 10;
      map.set([value, value, value, 255], 8 + 4 * (y * 256 + x));
    }
  const animation = new Float32Array(2 * 2 * 16);
  for (let i = 0; i < animation.length; i += 16)
    for (let k = 0; k < 16; k += 5) animation[i + k] = 1;
  const encode = (buf) => Buffer.from(buf.buffer).toString("base64");
  return {
    "piece-0": encode(mesh),
    "piece-0@0": encode(map),
    animation: encode(animation),
  };
}

export async function checkFoldPreview(browser, url) {
  await checkPanels(browser, url, 0);
  await checkPanels(browser, url, 1);
}

async function checkPanels(browser, url, metallic) {
  const page = await browser.newPage({
    viewport: { width: 1280, height: 800 },
  });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (e) => {
    if (e.type() === "error") errors.push(e.text());
  });
  await page.addInitScript(installBridge, {
    fixture: { buffers: surfaces() },
    profile: {
      name: "Sample",
      hash: "fold",
      skin: false,
      bones: 2,
      boneNames: ["base", "hinge"],
      faces: 1,
    },
    pieces: [
      {
        name: "Panels",
        fit: true,
        weighted: true,
        faces: 3844,
        materials: [
          {
            name: "Weave",
            color: [1, 1, 1],
            roughness: 1,
            metallic,
            base: 0,
            normal: null,
            orm: null,
          },
        ],
      },
    ],
    outfits: [],
    clip: { name: "Test", identity: "fold", frames: 2, fps: 30 },
  });
  await page.goto(url);
  await page.locator(".layer").last().waitFor();
  await page
    .locator(".timeline")
    .getByRole("button", { name: "Next frame", exact: true })
    .click();
  await page.getByRole("button", { name: "Lighting", exact: true }).click();
  const toggle = page
    .locator(".displayPanel .py-choice")
    .filter({ hasText: "Recover fabric detail in folds" });
  await toggle.waitFor();
  const capture = async () => {
    await page.mouse.move(10, 300);
    await page.evaluate(
      () =>
        new Promise((r) =>
          requestAnimationFrame(() => requestAnimationFrame(r)),
        ),
    );
    const canvas = page.locator(
      'canvas[aria-label="Garment fitting viewport"]',
    );
    const { x, y, width, height } = await canvas.boundingBox();
    return (
      await page.screenshot({
        clip: {
          x: x + width / 2 - 160,
          y: y + height / 2 - 120,
          width: 320,
          height: 240,
        },
      })
    ).toString("base64");
  };
  const initial = await capture();
  await toggle.click();
  const off = await capture();
  await toggle.click();
  const on = await capture();
  const [changed, drift, detail] = await page.evaluate(
    async (images) => {
      const ctx = new OffscreenCanvas(320, 240).getContext("2d", {
        willReadFrequently: true,
      });
      const frames = [];
      for (const encoded of images) {
        const bitmap = await createImageBitmap(
          new Blob([Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0))], {
            type: "image/png",
          }),
        );
        ctx.drawImage(bitmap, 0, 0);
        bitmap.close();
        frames.push(ctx.getImageData(0, 0, 320, 240).data);
      }
      // Count restored fine detail inside a continuous flat area. A
      // solid lighter fill would pass a simple difference check.
      let detail = 0;
      const [restored, original] = frames;
      for (let y = 1; y < 239; y++)
        for (let x = 1; x < 319; x++) {
          const i = 4 * (y * 320 + x) + 1;
          if (Math.abs(restored[i] - original[i]) <= 5) continue;
          for (const stride of [4, 1280]) {
            const a = i - stride,
              b = i + stride;
            if (
              Math.abs(restored[a] - original[a]) <= 5 ||
              Math.abs(restored[b] - original[b]) <= 5
            )
              continue;
            if (
              Math.abs(original[a] - original[i]) <= 1 &&
              Math.abs(original[b] - original[i]) <= 1 &&
              Math.abs(restored[a] + restored[b] - 2 * restored[i]) > 4
            ) {
              detail++;
              break;
            }
          }
        }
      const changed = frames.slice(1).map((frame) => {
        let n = 0;
        for (let i = 1; i < frame.length; i += 4)
          if (Math.abs(frame[i] - frames[0][i]) > 5) n++;
        return n;
      });
      return [...changed, detail];
    },
    [initial, off, on],
  );
  assert.deepEqual(errors, []);
  if (metallic)
    assert.equal(changed, 0, "A metal surface must keep its own color");
  else {
    assert.ok(
      changed > 1000,
      "Missing textured fold in the rendered panel: " + changed,
    );
    assert.ok(
      detail > changed * 0.1,
      "The fold was filled without restoring the weave",
    );
  }
  assert.ok(
    changed < 320 * 240 * 0.5,
    "The whole material changed: " + changed,
  );
  assert.equal(
    drift,
    0,
    "Repeated toggling must restore the same rendered fabric",
  );
  await page.close();
}
