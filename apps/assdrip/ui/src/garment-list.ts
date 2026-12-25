import { garmentKind } from "./categories.ts";

export type Card = {
  key: string;
  name: string;
  category: string;
  created: number;
  body: string | null;
  character: string | null;
  fitted: boolean;
  fabric: boolean;
  thumbnail: string | null;
};
export const categories = [
  "Tops",
  "Outerwear",
  "Dresses",
  "Bottoms",
  "Footwear",
  "Accessories",
  "Other",
] as const;
export type Filter = "All" | "Favorites" | "Archive";
export function suggestedCategory(name: string) {
  const kind = garmentKind(name);
  if (!kind || kind === "Full body") return "Other";
  if (kind === "Dress") return "Dresses";
  if (kind === "Skirt" || kind === "Pants") return "Bottoms";
  if (kind === "Jacket") return "Outerwear";
  if (kind === "Footwear") return kind;
  if (kind === "Top" || kind === "Shirt" || kind === "Vest") return "Tops";
  return "Accessories";
}
const normalize = (value: string) =>
  value
    .toLowerCase()
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[_-]/g, " ");
export function browse(
  cards: Card[],
  options: {
    query: string;
    filter: Filter;
    category: string;
    favorites: ReadonlySet<string>;
    archived: ReadonlySet<string>;
  },
) {
  const { query, filter, category, favorites, archived } = options;
  const words = normalize(query).trim().split(/\s+/);
  return cards.filter((c) => {
    if (archived.has(c.key) !== (filter === "Archive")) return false;
    if (filter === "Favorites" && !favorites.has(c.key)) return false;
    if (category && category !== c.category) return false;
    const text = normalize(
      [c.name, c.category, c.character, c.fabric ? "cloth" : ""].join(" "),
    );
    return words.every((w) => text.includes(w));
  });
}
