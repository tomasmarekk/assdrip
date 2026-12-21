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
  const text = name.replaceAll("_", " ");
  if (/\b(dress|gown|sundress)\b/i.test(text)) return "Dresses";
  if (
    /\b(sweater|shirt|top|blouse|tshirt|tank|hoodie|jumper|vest)\b/i.test(text)
  )
    return "Tops";
  if (/\b(jacket|blazer|coat|parka|outerwear)\b/i.test(text))
    return "Outerwear";
  if (/\b(pants|jeans|trousers|skirt|shorts|leggings)\b/i.test(text))
    return "Bottoms";
  if (/\b(shoes?|boots?|sneakers?|sandals?)\b/i.test(text)) return "Footwear";
  if (/\b(choker|tie|gloves?|scarf|bag|belt|hat|cap)\b/i.test(text))
    return "Accessories";
  return "Other";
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
