import assert from "node:assert/strict";
export async function checkLibraryScreens({ open, button, measure, capture }) {
  const cards = [
    "02_Jacket",
    "03_Shirt",
    "04_Trousers",
    "Shoes",
    "Tie",
    "Fedora",
  ].map((name, i) => ({
    name,
    key: String(i),
    category: i === 0 ? "Outerwear" : "Tops",
    character: "Jelena",
    body: i === 1 ? "other" : "sample",
    fitted: i !== 2,
    fabric: i === 0,
    thumbnail: null,
  }));
  const base = {
    name: "Jelena",
    dirty: false,
    pieces: [{ name: "02_Jacket", faces: 150000, fit: true, weighted: true }],
    outfits: [],
  };
  let page;
  const click = (name) => button(name).click();
  const inspect = async (id, boxes, one = false) => {
    const full = { ".panelFooter button": [one ? 786 : 746, 36], ...boxes };
    await measure(
      id,
      Object.fromEntries(
        Object.entries(full).map(([name, value]) => [
          name,
          value.length === 4 ? value : [1124, value[0], 296, value[1]],
        ]),
      ),
    );
    await capture(id);
  };
  const filters = {
    ".libraryBrowse .py-field": [153, 40],
    ".libraryBrowse .segments": [205, 36],
    ".libraryBrowse .py-select-trigger": [253, 38],
  };
  const empty = {
    ...filters,
    ".libraryBrowse h3": [303, 24],
    ".libraryBrowse p": [339, 40],
    ".libraryBrowse > button": [391, 32],
  };
  page = await open({ ...base, fixture: { libraryError: true } });
  await click("My garments");
  await inspect(
    "09.09",
    { ".libraryFault": [153, 79], ".libraryBrowse > button": [244, 32] },
    true,
  );
  await page.evaluate(() => (window.stub.libraryError = false));
  await click("Try again");
  await inspect("09.01", empty, true);
  await click("Back to inspector");
  await page.locator(".layer").click();
  await click("Save copy");
  const name = page.getByRole("textbox", { name: "Name in library" });
  await name.fill("Jacket");
  await inspect("09.03", {
    ".libraryBrowse .dialogItem": [153, 56],
    ".libraryBrowse h3": [221, 24],
    ".libraryBrowse .py-field": [257, 40],
    ".libraryBrowse .py-select-trigger": [345, 38],
    ".libraryBrowse .summaryProperty": [395, 22],
    ".libraryBrowse .infoBox": [497, 56],
  });
  await name.fill("  ");
  assert(await button("Save to library").isDisabled());
  await name.fill("Jacket");
  await click("Save to library");
  await page.locator(".garmentLibrary").waitFor({ state: "detached" });
  assert.equal(
    await page.evaluate(
      () => window.actions.find((a) => a.type === "saveToLibrary")?.layer.name,
    ),
    "Jacket",
  );
  page = await open({
    ...base,
    pieces: [{ ...base.pieces[0], visible: false }],
    fixture: {
      garments: cards,
      compatibility: { surface: true, skeleton: true },
    },
  });
  await click("My garments");
  await click("Library options");
  await click("Save copy");
  await inspect("09.10", {
    ".libraryBrowse .dialogItem": [153, 56],
    ".libraryBrowse .infoBox": [221, 40],
    ".libraryBrowse > button": [273, 32],
  });
  assert(await button("Save to library").isDisabled());
  await click("Show layer");
  await page.getByRole("textbox", { name: "Name in library" }).waitFor();
  await click("Cancel");
  await inspect("09.02", {
    ...filters,
    ".libraryCards": [303, 242],
    ".libraryCard .closetPreview": [1124, 303, 93, 93],
    ".libraryCard:last-child .closetPreview": [1327, 430, 93, 93],
    ".libraryBrowse .dialogItem": [557, 56],
    ".libraryActions": [625, 36],
  });
  assert(await button("Wear").isVisible());
  const search = page.getByRole("textbox", { name: "Search garments" });
  await search.fill("Winter coat");
  await inspect("09.08", empty, true);
  await click("Clear search and filters");
  await click("Favorite 02_Jacket");
  await page.locator(".libraryCard").nth(1).click();
  await click("Favorite 03_Shirt");
  await click("Favorites");
  await search.fill("Jelena");
  const rows = {
    ...filters,
    ".libraryBrowse .dialogItem": [303, 56],
    ".libraryBrowse .dialogItem + .dialogItem": [371, 56],
  };
  await inspect("09.04", { ...rows, ".libraryActions": [439, 36] });
  await click("Fit & wear");
  await page.locator("[data-match=true]").last().waitFor();
  await inspect("09.05", {
    ".libraryBrowse .dialogItem": [153, 56],
    ".libraryBrowse .summaryProperty": [221, 22],
    ".libraryBrowse .summaryRow": [255, 36],
    ".libraryBrowse .summaryRow + .summaryRow": [303, 36],
    ".libraryBrowse p": [351, 40],
    ".libraryBrowse > button": [403, 32],
  });
  assert(
    !(await page.evaluate(() =>
      window.actions.some((a) => a.type === "tryOn"),
    )),
  );
  await click("Cancel");
  await page.evaluate(() => (window.stub.compatibility.skeleton = false));
  await click("Fit & wear");
  await page.getByText("Different").waitFor();
  assert(!(await button("Fit & wear").isVisible()));
  await click("Cancel");
  await click("Clear search");
  for (let i = 0; i < 2; i++)
    await page
      .locator(".libraryActions")
      .getByRole("button", { name: "Archive" })
      .click();
  await page
    .locator(".segments")
    .getByRole("button", { name: "Archive" })
    .click();
  await inspect("09.07", { ...rows, ".libraryBrowse p": [439, 40] });
  await click("Restore");
  assert.equal(await page.locator(".libraryBrowse .dialogItem").count(), 1);
  await click("All");
  await page.locator(".libraryCard").filter({ hasText: "Trousers" }).click();
  await click("Set up");
  await inspect("09.06", {
    ".libraryBrowse .dialogItem": [153, 56],
    ".libraryBrowse .infoBox": [221, 56],
    ".libraryBrowse .summaryProperty": [289, 22],
  });
  await click("Fit from original mesh");
  assert.deepEqual(
    await page.evaluate(() => window.actions.find((a) => a.type === "tryOn")),
    { type: "tryOn", key: "2", source: true },
  );
}
