import type { Action } from "./api";

// Match Workspace::apply. Ending a brush group commits the edit and
// changes the revision, so do not finish it before a local gesture.
export function continuesBrush(active: string, action: Action) {
  return (
    action.id === active &&
    ["brush", "fabric", "gravity", "history", "endBrush"].includes(action.type)
  );
}

export function quickAction(type: string) {
  return [
    "brush",
    "beginBrush",
    "endBrush",
    "gravity",
    "reorder",
    "show",
    "moveLayer",
    "history",
  ].includes(type);
}
