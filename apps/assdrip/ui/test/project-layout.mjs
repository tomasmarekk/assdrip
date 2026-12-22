import assert from "node:assert/strict";
export async function checkProjectScreens({ open, button, measure, capture }) {
  let page;
  const click = (name) => button(name).click();
  const asset = (kind, name, folder) => ({
    kind,
    name,
    path: "/Game/" + folder + "/" + name,
  });
  const people = ["MHC_01", "MHC_02", "MHC_03", "MHC_04", "MHC_05"];
  const items = ["WI_Suit", "WI_Shirt"];
  const setup = async ({ connected = false, mismatch = false } = {}) => {
    const file = "C:\\Projects\\Sample.uproject";
    const source = {
      project: {
        name: "Sample",
        association: "5.9",
        plugin: connected,
        paired: connected,
        enabled: connected || null,
        wardrobe: true,
      },
      file,
      installation: "C:\\UE_5.9",
      notes: [],
      captures: connected
        ? people
            .slice(0, 3)
            .map((name, i) => ({ name, hash: name, clips: i ? [] : ["Walk"] }))
        : [],
    };
    const inventory = {
      native: !mismatch,
      engine: mismatch ? "5.8" : "5.9",
      shareVersion: "1",
      assets: [
        ...people.map((name) =>
          asset("MetaHumanCharacter", name, "Characters"),
        ),
        ...items.map((name) =>
          asset("MetaHumanWardrobeItem", name, "Characters/Wardrobe"),
        ),
        asset("SkeletalMesh", "SK_Suit", "Characters/Meshes"),
        asset("SkeletalMesh", "SK_Body", "Characters/Meshes"),
        ...["Walk", "Run"].map((name) => asset("AnimSequence", name, "Motion")),
      ],
    };
    inventory.count = inventory.assets.length;
    page = await open({
      name: "Sample",
      outfits: [],
      dirty: false,
      pieces: [{ name: "02_Jacket", fit: true, weighted: true }],
      fixture: {
        project: file,
        source,
        inventory,
        engine: "C:\\UE_5.9",
        projectParent: "C:\\Documents\\Unreal Projects",
        imported: items.map((name, i) => ({ name, weighted: i === 0 })),
      },
    });
    await page.locator(".layer").click();
    await click("Unreal Engine");
    await click("Open Unreal project");
    await page.locator(".projectBrowser .asset").first().waitFor();
  };
  const screen = async (id, rect, boxes) => {
    await measure(id, { ".py-dialog": rect, ...boxes });
    await capture(id);
  };
  const content = async (id, boxes) =>
    screen(id, [156, 100, 1128, 774], {
      ".projectSidebar": [179, 194, 284, 578],
      ".projectBrowser .fitEase": [487, 194, 774, 36],
      ".projectBrowser .py-field": [487, 242, 774, 40],
      ".projectActions": [157, 794, 1126, 79],
      ...boxes,
    });
  const tab = async (name) =>
    page
      .locator(".projectBrowser .fitEase button")
      .filter({ hasText: name })
      .click();
  const row = () => page.locator(".projectBrowser .asset").first();
  await setup();
  await row().getByText(people[0]).click();
  await content("08.01", {
    ".projectHeading button": [null, 120, null, 32],
    ".projectName": [195, 317, 252, 24],
    ".readOnly": [195, 471, 252, 95],
    ".projectLink": [195, 670, 252, 36],
    ".selectAssets": [487, 294, 774, 32],
    ".projectBrowser .asset": [487, 338, 774, 62],
    ".projectBrowser .assetPreview": [529, 348, 42, 42],
  });
  await tab("Wardrobe");
  await row().getByText(items[0]).click();
  await content("08.02", {
    ".projectBrowser .asset": [487, 338, 774, 62],
    ".asset+.asset": [487, 405, 774, 62],
  });
  await tab("Meshes");
  await row().getByText("SK_Suit").click();
  await content("08.03", {
    ".exportReference": [487, 338, 774, 32],
    ".projectBrowser .asset": [487, 382, 774, 62],
  });
  await tab("Motion");
  await click("Use clip");
  await tab("Motion");
  await content("08.04", {
    ".projectBrowser .asset": [487, 338, 774, 62],
    ".asset .tileIcon": [497, 351, 36, 36],
  });
  await tab("Characters");
  await page.getByLabel("Filter content").fill("missing");
  await content("08.05", { ".emptyAssets": [487, 294, 774, 478] });
  await click("Clear search");
  await tab("Wardrobe");
  await page.evaluate(() => (window.stub.hold = "index"));
  await click("Refresh");
  await page.getByText("Reading project content").waitFor();
  await content("08.06", { ".emptyAssets": [487, 294, 774, 478] });
  await click("Cancel");
  await page.waitForFunction(() => window.stub.stopped);
  await page.locator(".projectBrowser .asset").first().waitFor();
  await click("New project");
  await click("Choose parent folder");
  await screen("08.08", [442, 245, 556, 484], {
    ".projectField": [467, 381, 506, 24],
    ".projectPath": [467, 473, 506, 38],
    ".dialog .infoBox": [467, 577, 506, 56],
  });
  await page.getByLabel("Project name", { exact: true }).fill("../bad");
  assert(await button("Create project").isDisabled());
  await page.getByLabel("Project name", { exact: true }).fill("Sample_2");
  await click("Create project");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "createProject"),
  );
  assert.equal(
    await page.evaluate(
      () => window.actions.find((a) => a.type === "createProject").folder,
    ),
    "C:\\Documents\\Unreal Projects\\Sample_2",
  );
  await setup();
  await page.setViewportSize({ width: 970, height: 640 });
  await page.getByText(people[0], { exact: true }).click();
  await tab("Wardrobe");
  await page.getByText(items[0], { exact: true }).click();
  await tab("Motion");
  await click("Use clip");
  assert(
    await page
      .locator(".projectActions")
      .evaluate(
        (el) =>
          el.getBoundingClientRect().bottom <= innerHeight &&
          el.scrollWidth === el.clientWidth,
      ),
  );
  await click("Import selected");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "importProject"),
  );
  assert.deepEqual(
    await page.evaluate(() =>
      window.actions.find((a) => a.type === "importProject"),
    ),
    {
      type: "importProject",
      characters: ["/Game/Characters/MHC_01"],
      garments: ["/Game/Characters/Wardrobe/WI_Suit"],
      clip: "/Game/Motion/Walk",
      reference: false,
    },
  );
  await setup({ mismatch: true });
  await click("Change editor");
  await screen("08.09", [442, 284, 556, 406], {
    ".dialog .summaryProperty": [467, 420, 506, 22],
    ".dialog .infoBox": [467, 492, 506, 56],
  });
  await click("Use an FBX reference");
  await click("Use body");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "importProject" && a.reference),
  );
  await setup({ connected: true });
  await click("Captured bodies");
  await page.getByText(people[0], { exact: true }).click();
  await screen("08.10", [442, 238, 556, 498], {
    ".captureRow": [467, 374, 506, 56],
    ".captureRow .tileIcon": [477, 384, 36, 36],
    ".captureRow+.captureRow": [467, 444, 506, 56],
    ".dialog .infoBox": [467, 584, 506, 56],
  });
  await click("Import selected");
  await page.waitForFunction(() =>
    window.actions.some(
      (a) => a.type === "importCaptures" && a.indices[0] === 0,
    ),
  );
  await setup();
  await tab("Wardrobe");
  await page.getByText("Select visible wardrobe").click();
  await page
    .locator(".projectActions")
    .getByRole("button", { name: "Add to wardrobe" })
    .click();
  await button("Review garments").waitFor();
  await screen("08.11", [442, 281, 556, 412], {
    ".addedGarment": [467, 417, 506, 56],
    ".dialog .infoBox": [467, 557, 506, 40],
  });
  await page.keyboard.press("Control+z");
  assert(
    !(await page.evaluate(() =>
      window.actions.some((a) => a.type === "history"),
    )),
  );
  await click("Review garments");
  await page.locator(".layer.selected").getByText(items[1]).waitFor();
  await setup({ connected: true });
  await click("Build a wardrobe item");
  await screen("08.12", [442, 273, 556, 428], {
    ".projectField": [467, 409, 506, 24],
    ".dialog .summaryProperty": [467, 501, 506, 22],
  });
  await click("Prepare for Unreal");
  await page.waitForFunction(() =>
    window.actions.some((a) => a.type === "stage" && a.slug === "Jacket"),
  );
}
