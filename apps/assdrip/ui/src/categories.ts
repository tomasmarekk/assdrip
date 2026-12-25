// Importers can give the same item a display name and a numbered file stem.
// Read the same words for the library, fitting zones, side and sleeve length.
export function garmentWords(name: string) {
  return name
    .replace(/([A-Z])([A-Z][a-z])/g, "$1 $2")
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/([a-zA-Z])(\d)/g, "$1 $2")
    .toLowerCase()
    .replace(/[&+]/g, " and ")
    .replace(/[_\s.-]+/g, " ");
}

// Labels are suggestions. Never use a filename to edit or split a mesh.
export function garmentKind(name: string) {
  const text = garmentWords(name);
  if (
    /\b(outfits?|full ?body|bodysuit|jumpsuit|coveralls?|hoodie and skirt)\b/.test(
      text,
    ) ||
    (/\b(pants|trousers|jeans|leggings|shorts)\b/.test(text) &&
      /\b(tank|shirt|tshirt|blouse|hoodie|crop top|(?:with|and|w) (?:top|jacket))\b/.test(
        text,
      ))
  )
    return "Full body";
  if (
    /\b(pants|trousers|jeans|leggings) (and|with) (boots?|shoes?)\b/.test(text)
  )
    return "Pants";
  // A single item may be labelled "dress shoes" or "armour gloves".
  if (
    /\b(oxfords?|shoes?|boots?|footwear|sneakers?|trainers?|loafers?|sandals?|heels|jordan|new balance)\b/.test(
      text,
    )
  )
    return "Footwear";
  if (/\b(gloves?|mittens?|gauntlets?)\b/.test(text)) return "Gloves";
  if (
    /\b(dress|sundress|gown)\b/.test(text) &&
    !/\bdress (shirt|pants|trousers)\b/.test(text)
  )
    return "Dress";
  if (/\b(vest|waistcoat)\b/.test(text))
    return /\bshirt\b/.test(text) ? "Shirt" : "Vest";
  if (/\b(skirt|miniskirt|sarong)\b/.test(text)) return "Skirt";
  if (/\b(jacket|blazer|sweater|coat|hoodie|parka|outerwear)\b/.test(text))
    return "Jacket";
  if (/\b(jeans|pants|trousers|leggings|shorts)\b/.test(text)) return "Pants";
  if (/\b(tank top|crop top|t ?shirt|tee|tube top|halter top)\b/.test(text))
    return "Top";
  if (/\b(shirt|blouse)\b/.test(text)) return "Shirt";
  if (
    /\b(top|tank|bustier|corset|jumper)\b/.test(text) &&
    !/\btop hat\b/.test(text)
  )
    return "Top";
  if (/\b(back ?pack|rucksack)\b/.test(text)) return "Backpack";
  if (/\b(glasses|sunglasses|goggles|eyewear)\b/.test(text)) return "Glasses";
  if (/\b(hood|cowl|balaclava)\b/.test(text)) return "Hood";
  if (/\b(fedora|cap|hat|trilby|beanie|helmet)\b/.test(text)) return "Hat";
  if (/\b(belt|sash|cinto|cinturón|ceinture)\b/.test(text)) return "Belt";
  if (/\b(necktie|tie|cravat)\b/.test(text)) return "Tie";
  if (
    /\b(accessor(?:y|ies)|choker|pendant|necklace|neckless|collar|scarf|bag|handbag|purse|ring|earrings?|bracelet|bangle|wristband|watch|jewel(?:le)?ry)\b/.test(
      text,
    )
  )
    return "Accessories";
  if (/\b(armor|armour|costume)\b/.test(text)) return "Full body";
  if (/\blong sleeve\b/.test(text)) return "Jacket";
  return undefined;
}
