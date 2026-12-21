import type { Asset, Session } from "./api";

export function exportLayers(
  session: Pick<Session, "pieces" | "outfits">,
  requested?: boolean,
) {
  const all = session.pieces;
  const visible = all.filter((p) => p.visible);
  const canChoose = visible.length > 0 && visible.length < all.length;
  const visibleOnly =
    canChoose && (requested ?? all.some((p) => !p.visible && !p.weighted));
  const layers = visibleOnly ? visible : all;
  const outfits = visibleOnly
    ? session.outfits.filter((o) => o.layers.every((i) => all[i]?.visible))
    : session.outfits;
  return { canChoose, visibleOnly, layers, outfits, visible };
}

export function countLabel(count: number, label: string) {
  return `${count} ${label}${count === 1 ? "" : "s"}`;
}

export function visibleSelection(
  results: Asset[],
  selected: string[],
  kinds: readonly string[],
) {
  const paths = new Set(
    results.filter((a) => kinds.includes(a.kind)).map((a) => a.path),
  );
  const current = new Set(selected);
  const all = paths.size > 0 && [...paths].every((p) => current.has(p));
  return {
    all,
    count: paths.size,
    toggle: () =>
      all
        ? selected.filter((p) => !paths.has(p))
        : [...new Set([...selected, ...paths])],
  };
}
