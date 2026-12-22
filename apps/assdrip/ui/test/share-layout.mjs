import assert from "node:assert/strict";
export async function checkShareScreens({ open, button, measure, capture }) {
  let page;
  const click = (name) => button(name).click();
  const asset = (name, kind) => ({ name, kind, path: "/Game/Content/" + name });
  const garments = ["WI_Jacket", "WI_Shirt", "WI_Hat"].map((n) =>
    asset(n, "MetaHumanWardrobeItem"),
  );
  const setup = async ({ empty = false, author = false } = {}) => {
    const file = "C:/Test/Sample.uproject";
    const source = {
      project: {
        name: "Sample",
        association: "5.9",
        plugin: author,
        paired: author,
        enabled: author,
        wardrobe: true,
      },
      file,
      installation: "C:/UE_5.9",
      captures: [],
      notes: [],
    };
    const assets = ["MHC_01", "MHC_02", "MHC_02B", "MHC_03"]
      .map((n) => asset(n, "MetaHumanCharacter"))
      .concat(empty ? [] : garments);
    page = await open({
      name: "Sample",
      outfits: [],
      dirty: false,
      pieces: [{ name: "02_Jacket", fit: true, weighted: true }],
      fixture: {
        project: file,
        source,
        inventory: {
          assets,
          count: assets.length,
          native: true,
          engine: "5.9",
          shareVersion: "5.9",
        },
        other: {
          file: "C:/Other/Wardrobe.uproject",
          assets: garments.slice(0, 2),
        },
        report: "C:/Test/result.json",
        stageResult: {
          kind: "pending",
          slug: "Jacket",
          manifest: "current",
          engine: "5.9",
          build: "61469031",
          path: "C:/Test/manifest.json",
        },
        buildResult: { kind: "mismatch", slug: "Shirt", build: "B_01" },
        export: "C:/Shared",
        reject: "share",
        reason:
          "Different packages share the same path /Game/Characters/Wardrobe/WI_Jacket. Rename one in its source project first.",
      },
    });
    await page.locator(".layer").click();
    await click("Unreal Engine");
    await click("Open Unreal project");
    await page.locator(".projectBrowser .asset").first().waitFor();
    if (!author) await click("Share existing wardrobe");
  };
  const screen = async (id, rect, boxes) => {
    await measure(id, { ".py-dialog": rect, ...boxes });
    await capture(id);
  };
  const row = (name) =>
    page.locator(".shareRows").getByText(name, { exact: true }).click();
  await setup();
  await row("MHC_01");
  await row("MHC_02");
  await screen("17.01", [390, 159, 660, 656], {
    ".py-dialog .py-field": [415, 295, 610, 40],
    ".shareSelection": [415, 349, 610, 36],
    ".shareRows .captureRow": [415, 399, 610, 56],
    ".py-dialog .infoBox": [415, 679, 610, 40],
  });
  await page.getByLabel("Filter characters").fill("02");
  await screen("17.02", [442, 256, 556, 462], {
    ".py-dialog .py-field": [467, 392, 506, 40],
    ".shareSelection": [467, 446, 506, 36],
    ".shareRows .captureRow": [467, 496, 506, 56],
  });
  await click("Select results");
  await row("MHC_02B");
  await click("Choose wardrobe");
  await row("WI_Jacket");
  await row("WI_Shirt");
  await screen("17.03", [384, 153, 672, 668], {
    ".py-dialog .py-field": [409, 335, 622, 40],
    ".shareRows .captureRow": [409, 439, 622, 56],
    ".shareWear": [409, 687, 622, 38],
  });
  await click("Choose another project");
  await page.locator(".shareExternal").waitFor();
  assert(await button("Save new Unreal project").isDisabled());
  await row("WI_Shirt");
  await row("WI_Jacket");
  await page.getByLabel("Outfit worn on open").selectOption(garments[0].path);
  await screen("17.04", [389, 228, 662, 518], {
    ".shareRows .captureRow": [414, 364, 612, 56],
    ".shareWear": [414, 542, 612, 38],
    ".py-dialog .infoBox": [414, 594, 612, 56],
  });
  await click("Save new Unreal project");
  await page.locator(".shareConflict").waitFor();
  await screen("17.06", [442, 297, 556, 380], {
    ".shareConflict": [467, 453, 506, 74],
    ".shareError": [467, 541, 506, 40],
  });
  const request = await page.evaluate(() =>
    window.actions.find((a) => a.type === "share"),
  );
  assert.equal(request.active, 1);
  assert.equal(request.external, true);
  assert.equal(request.characters.length, 2);
  assert.equal(request.items[1], garments[0].path);
  await click("Cancel");
  assert.equal(
    await page.getByLabel("Outfit worn on open").inputValue(),
    garments[0].path,
  );
  await setup({ empty: true });
  await row("MHC_01");
  await row("MHC_02");
  await click("Choose wardrobe");
  await screen("17.05", [442, 343, 556, 288], {
    ".py-dialog .summaryRow": [467, 499, 506, 36],
  });
  await click("Choose another project");
  await page.locator(".shareExternal").waitFor();
  await setup({ author: true });
  await click("Build a wardrobe item");
  await click("Prepare for Unreal");
  await page.getByText("Awaiting Unreal").waitFor();
  await screen("17.07", [442, 291, 556, 392], {
    ".py-dialog .summaryProperty": [467, 447, 506, 22],
    ".py-dialog .dialogActions": [443, 609, 554, 73],
  });
  await click("Read a build result");
  await button("Choose result.json").waitFor();
  await screen("17.09", [442, 305, 556, 364], {
    ".py-dialog .summaryProperty": [467, 461, 506, 22],
    ".shareError": [467, 533, 506, 40],
  });
  await page.evaluate(
    () =>
      (window.stub.buildResult = {
        kind: "review",
        detail: "Jacket · staged",
        report: {
          garment_slug: "Jacket",
          status: "staged",
          checks: { asset_reload: "pass" },
          evidence: [],
          assets: [
            { kind: "WI", object_path: "/Game/Test/WI_Jacket.WI_Jacket" },
          ],
        },
      }),
  );
  await click("Choose result.json");
  await page.locator(".buildDetail").waitFor();
  await screen("17.08", [442, 268, 556, 438], {
    ".buildDetail": [467, 404, 506, 36],
    ".py-dialog .infoBox": [467, 554, 506, 56],
  });
  await page.getByText("Not checked", { exact: true }).waitFor();
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions.filter((a) => a.type === "report").map((a) => a.expected),
    ),
    ["current", "current"],
  );
  await click("Show project in Explorer");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "reveal" && a.target === "project"),
  );
  await click("Done");
  await page.locator(".projectBrowser").waitFor();
  await click("Read a build result");
  await click("Show result in Explorer");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "reveal" && a.target === "report"),
  );
}
