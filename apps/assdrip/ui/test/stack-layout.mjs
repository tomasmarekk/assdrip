import assert from "node:assert/strict";

export async function checkStackScreens({ open, button }) {
  const face = (x) => [
    [x, 1.1, 0.02],
    [x + 0.02, 1.1, 0.02],
    [x, 1.12, 0.02],
  ];
  const page = await open({
    name: "Layer checks",
    pieces: [
      { name: "Shirt", fit: true, revision: 2 },
      { name: "Hidden", visible: false, fit: true },
      { name: "Scarf" },
      { name: "Jacket", fit: true, revision: 5 },
    ],
    outfits: [],
    dirty: false,
    fixture: {
      stackContacts: [
        { outer: 0, inner: null, count: 1, marks: [face(0)] },
        { outer: 1, inner: 0, count: 26, marks: [face(-0.15), face(0.15)] },
      ],
    },
  });
  const click = (name) => button(name).click();
  await page.locator(".layer-main").filter({ hasText: "Jacket" }).click();
  assert(await button("Scan motion").isDisabled());
  await click("Check outfit");
  await page.getByText("Crossings in 2 of 3 checks.").waitFor();
  await page.getByText("1 unfitted layer skipped.").waitFor();
  assert.deepEqual(await page.evaluate(() => window.actions.at(-1)), {
    type: "checkOutfit",
    profile: "sample",
    pieces: [
      ["piece-0", 2],
      ["piece-3", 5],
    ],
  });
  const target = page.getByRole("button", { name: /Jacket × Shirt/ });
  await target.click();
  await page.locator(".scanLocation").getByText("Outfit crossing").waitFor();
  await page.getByText("Showing 2 sampled triangles.").waitFor();
  await click("Next spot");
  await page.getByText("Spot 2 of 2").waitFor();
  assert.equal(await button("Spacing on").getAttribute("aria-pressed"), "true");
  await click("Spacing on");
  await page.locator(".scanLocation").waitFor({ state: "hidden" });
  assert(await target.isDisabled());
  await click("Enable spacing to locate");
  await target.click();
  await page.locator(".scanLocation").waitFor();
  await click("Hide Shirt");
  await page.locator(".scanLocation").waitFor({ state: "hidden" });
  await target.waitFor({ state: "detached" });
  await page.evaluate(() => {
    window.stub.stackContacts = [];
  });
  await click("Check outfit");
  await page.getByText("No triangle crossings found in 1 check.").waitFor();
  await page.evaluate(() => {
    window.stub.hold = "checkOutfit";
  });
  await click("Check again");
  await page.getByText("Checking intersections…").waitFor();
  await click("Cancel");
  await button("Check outfit").waitFor();
  assert(await page.evaluate(() => window.stub.stopped));
  await click("Back to inspector");
  await button("Scan motion").waitFor();
}
