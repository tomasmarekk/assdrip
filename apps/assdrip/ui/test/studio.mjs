import assert from "node:assert/strict";
import { preview } from "vite";
import { chromium } from "playwright-core";

import { checkFoldPreview } from "./fold-preview.mjs";
import { installBridge } from "./desktop-fixture.mjs";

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
    await page.getByText("Self-position", { exact: true }).waitFor();
    await fits();
    await click("Self-position");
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
  await checkFoldPreview(browser, server.resolvedUrls.local[0]);
  console.log(
    "Studio passed at 4 sizes, including setup, export, layer search, outfit selection and window actions. Fold rendering passed on cloth and metal.",
  );
} finally {
  await browser?.close();
  await server.close();
}
