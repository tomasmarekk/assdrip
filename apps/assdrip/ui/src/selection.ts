import type { Asset } from "./api";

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
