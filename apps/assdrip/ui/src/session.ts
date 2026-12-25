import type { Action } from "./api";

// Some Windows input paths supply the letter without a physical key
// code. Prefer the actual shortcut letter on a different keyboard layout.
export function shortcut(
  event: Pick<KeyboardEvent, "key" | "code" | "isComposing">,
  letter: string,
) {
  if (event.isComposing) return false;
  if (event.key.length === 1 && /^[a-z]$/i.test(event.key))
    return event.key.toLowerCase() === letter;
  return event.code === "Key" + letter.toUpperCase();
}

// React Aria keeps focus on a range input after scrubbing. Preserve its own
// cursor keys while routing explicit document commands to Studio.
export function sliderCommand(
  e: Pick<KeyboardEvent, "ctrlKey" | "altKey" | "key" | "code" | "isComposing">,
  target: EventTarget | null,
) {
  return (
    e.ctrlKey &&
    !e.altKey &&
    (target as HTMLInputElement | null)?.type === "range" &&
    ["s", "o", "z", "y"].some((letter) => shortcut(e, letter))
  );
}

export function clipFrame(text: string, last: number) {
  const value = Number(text);
  return /^\d+$/.test(text) && Number.isSafeInteger(value) && value <= last
    ? value
    : null;
}

// Match Workspace::apply. Ending a brush group commits the edit and
// changes the revision, so do not finish it before a local gesture.
export function continuesBrush(active: string, action: Action) {
  return (
    action.id === active &&
    [
      "brush",
      "fabric",
      "gravity",
      "setFabricResponse",
      "history",
      "endBrush",
    ].includes(action.type)
  );
}

// Reuse a surface only when its vertices, skin weights, materials and
// freeze flags are intact. History and Discard can cross tools.
export function brushRefresh(
  action: Action,
  active?: string | null,
  revision?: number,
) {
  if (!active || active !== action.id || revision === undefined) return;
  // Finishing a group advances the outer history without editing the mesh.
  if (action.type === "endBrush" && action.discard === false)
    return { id: active, revision, fabric: false };
  if (action.type === "brush") {
    const stroke = action.stroke as
      { tool?: string; revision?: number } | undefined;
    if (
      stroke?.revision !== revision ||
      ![
        "pin",
        "loosen",
        "cord",
        "fixCord",
        "pair",
        "fixPair",
        "hem",
        "fixHem",
      ].includes(stroke.tool ?? "")
    )
      return;
  } else if (action.type !== "fabric") return;
  return { id: active, revision, fabric: true };
}

export function quickAction(type: string) {
  return [
    "brush",
    "beginBrush",
    "endBrush",
    "gravity",
    "setFabricResponse",
    "reorder",
    "show",
    "moveLayer",
    "history",
  ].includes(type);
}
