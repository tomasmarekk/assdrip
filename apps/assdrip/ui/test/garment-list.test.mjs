import test from "node:test";
import assert from "node:assert/strict";
import { browse, suggestedCategory } from "../src/garment-list.ts";
const sample = [
  {
    name: "Léa_long hoodie",
    character: "Jelena",
    category: "Tops",
    key: "hoodie",
    fabric: true,
  },
  {
    name: "Skirt",
    character: "Ada",
    category: "Bottoms",
    key: "skirt",
    fabric: true,
  },
  {
    name: "Other shirt",
    character: "Jelena",
    category: "Tops",
    key: "shirt",
    fabric: false,
  },
];
const options = {
  query: "",
  category: "",
  filter: "All",
  favorites: new Set(["hoodie", "skirt"]),
  archived: new Set(["skirt"]),
};
test("favorites stay filtered and archived cards never leak into search", () => {
  const keys = (overrides) =>
    browse(sample, { ...options, ...overrides }).map((x) => x.key);
  assert.deepEqual(keys({}), ["hoodie", "shirt"]);
  assert.deepEqual(keys({ query: "JELENA lea cloth" }), ["hoodie"]);
  assert.deepEqual(keys({ category: "Tops", filter: "Favorites" }), ["hoodie"]);
  assert.deepEqual(keys({ query: "Ada" }), []);
  assert.deepEqual(keys({ filter: "Archive", query: "ada" }), ["skirt"]);
});
test("category defaults are editable hints from filename tokens", () => {
  assert.equal(suggestedCategory("gothic dress 3d model"), "Dresses");
  assert.equal(suggestedCategory("revice_camo_jeans"), "Bottoms");
  assert.equal(suggestedCategory("Black_Jacket"), "Outerwear");
  assert.equal(suggestedCategory("address"), "Other");
  assert.equal(suggestedCategory("Dress shoe"), "Footwear");
  assert.equal(suggestedCategory("Hiking boots"), "Footwear");
  assert.equal(suggestedCategory("Back pack"), "Accessories");
  assert.equal(suggestedCategory("Ring"), "Accessories");
  assert.equal(suggestedCategory("Necklace"), "Accessories");
});
