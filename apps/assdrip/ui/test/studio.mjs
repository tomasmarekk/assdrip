import assert from "node:assert/strict";
import { preview } from "vite";
import { chromium } from "playwright-core";

// Use the built editor with the real renderer and a synthetic Rust IPC boundary.
// No installed engine, user profile, file picker or private assets are involved.
function installBridge() {
  const callbacks = [],
    listeners = new Map();
  let maximized = false;
  const emit = (event) =>
    callbacks[listeners.get(event)]({ event, id: 1, payload: {} });
  window.calls = [];
  const pieces = Array.from({ length: 7 }, (_, i) => ({
    id: "piece-" + i,
    name: "Layer " + i,
    visible: true,
    revision: 0,
    fit: false,
    weighted: false,
    frozen: 0,
    faces: 1,
    placement: { translation_mm: [0, 0, 0], degrees: [0, 0, 0], scale: 1 },
    warnings: [],
    materials: [
      {
        name: "Linen",
        color: [0.4, 0.4, 0.4],
        roughness: 0.5,
        metallic: 0,
        base: null,
        normal: null,
        orm: null,
      },
    ],
  }));
  const state = {
    name: "Wardrobe with a deliberately long name",
    profile: {
      name: "Sample",
      hash: "sample",
      skin: false,
      bones: 1,
      boneNames: ["root"],
      faces: 1,
    },
    pieces,
    outfits: [{ name: "Full outfit", layers: pieces.map((_, i) => i) }],
    cards: [],
    peers: [],
    clips: [],
    saved: "sample",
    dirty: true,
    clip: null,
    message: "",
    result: null,
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main" },
    },
    transformCallback: (fn) => callbacks.push(fn) - 1,
    invoke: async (key, args) => {
      window.calls.push(key);
      switch (key) {
        case "plugin:event|listen":
          listeners.set(args.event, args.handler);
          return args.handler;
        case "plugin:window|is_maximized":
          return maximized;
        case "plugin:window|toggle_maximize":
          maximized = !maximized;
          await emit("tauri://resize");
          return;
        case "plugin:window|close":
          return emit("tauri://close-requested");
        case "plugin:window|minimize":
        case "plugin:window|start_dragging":
        case "plugin:window|destroy":
          return;
        case "progress":
          return { stage: "", count: 0 };
        case "dispatch":
          if (args.action.type === "save") state.dirty = false;
          return structuredClone(state);
        case "scene_data": {
          // Version 2, three vertices, one triangle, no weights.
          const data = new Uint32Array(6 + 3 * 12 + 3);
          data.set([2, 3, 3, 0, 1, 3]);
          const v = new Float32Array(data.buffer, 24, 36);
          for (const [i, x, y] of [
            [0, -0.3, 0],
            [1, 0.3, 0],
            [2, 0, 1.8],
          ])
            v.set([x, y, 0, 0, 0, 1, 0, 0, 0, 0, i, 0], i * 12);
          data.set([0, 1, 2], 42);
          return data.buffer;
        }
        default:
          throw Error("Unexpected IPC " + key);
      }
    },
  };
}
const server = await preview({
  preview: { host: "127.0.0.1", port: 0, open: false },
});
let browser;
try {
  browser = await chromium.launch({
    channel: process.env.STUDIO_BROWSER || "chrome",
    args: ["--enable-unsafe-swiftshader"],
  });
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", (err) => errors.push(err.message));
  await page.addInitScript(installBridge);
  await page.goto(server.resolvedUrls.local[0]);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).first().click();
  await page.locator(".layer").last().waitFor();
  await page.evaluate(() => document.fonts.ready);
  async function fits() {
    const overflow = await page.evaluate(() =>
      [
        ...document.querySelectorAll(
          ".editor,.windowBar,.panelScroll,.panelFooter,.dialog-scroll,.panelHeading,.left,.timeline,.segments,.areaChoices",
        ),
      ]
        .filter((n) => n.clientWidth && n.scrollWidth > n.clientWidth + 2)
        .map((n) => n.className),
    );
    assert.deepEqual(overflow, []);
  }
  for (const [width, height] of [
    [970, 640],
    [1280, 720],
    [1440, 910],
    [1920, 1080],
  ]) {
    await page.setViewportSize({ width, height });
    if (width === 970) {
      await click("Expand wardrobe");
      await page.getByPlaceholder("Search wardrobe").waitFor();
      await click("Collapse wardrobe");
      await page
        .getByPlaceholder("Search wardrobe")
        .waitFor({ state: "hidden" });
    }
    await click("Materials");
    await page.getByText("Apply materials", { exact: true }).waitFor();
    await fits();
    await click("Fit");
    await page.locator(".panelAction").first().click();
    await page.getByText("Position first", { exact: true }).waitFor();
    await fits();
    await click("Position first");
    for (const mode of ["Translate", "Rotate", "Scale"]) {
      const target = page.getByRole("button", { name: mode, exact: true });
      await target.click();
      assert.equal(await target.getAttribute("aria-pressed"), "true");
    }
    await fits();
    await click("Exit setup");
    await click("Export");
    await fits();
    await click("Continue");
    await fits();
    await click("Close");
    await page.locator(".py-dialog").waitFor({ state: "detached" });
  }
  await page.getByPlaceholder("Search wardrobe").fill("Layer 3");
  assert.equal(await page.locator(".layer").count(), 1);
  await page.getByPlaceholder("Search wardrobe").fill("");
  await page.locator(".outfitPicker").click();
  await click("Done");
  await click("Maximize");
  await click("Restore");
  await click("Minimize");
  await page.locator(".windowBar .brand").click();
  await click("Close window");
  await click("Keep editing");
  const calls = () => page.evaluate(() => window.calls);
  for (const k of ["toggle_maximize", "minimize", "start_dragging", "close"])
    assert.ok((await calls()).includes("plugin:window|" + k), k);
  assert.ok(!(await calls()).includes("plugin:window|destroy"));
  await click("Close window");
  await click("Discard changes");
  await page.waitForFunction(() =>
    window.calls.includes("plugin:window|destroy"),
  );
  assert.deepEqual(errors, []);
  console.log(
    "Studio passed at 4 sizes, including setup, export, layer search, outfit selection and window actions.",
  );
} finally {
  await browser?.close();
  await server.close();
}
