import { Vector3 } from "three";
import type { Piece, Triple } from "./api";

export type StackContact = {
  outer: number;
  inner: number | null;
  count: number;
  marks: [Triple, Triple, Triple][];
};
export type StackReport = {
  profile: string;
  pieces: [string, number][];
  checks: number;
  contacts: StackContact[];
};

export const fittedStack = (pieces: Piece[]) =>
  pieces.filter((p) => p.visible && p.fit);

export function currentStack(
  report: StackReport,
  profile: string | undefined,
  pieces: Piece[],
) {
  const fitted = fittedStack(pieces);
  return (
    report.profile === profile &&
    report.pieces.length === fitted.length &&
    report.pieces.every(
      ([id, revision], i) =>
        id === fitted[i].id && revision === fitted[i].revision,
    )
  );
}

// Sampled triangles are already in world space after native layer spacing.
// Group nearby centres for navigation only. Counts always come from Rust.
export function stackSpots(contact: StackContact) {
  const spots: { center: Vector3; lines: Vector3[] }[] = [];
  const faces = contact.marks.map((tri) =>
    tri.map((xyz) => new Vector3(...xyz)),
  );
  for (const [a, b, c] of faces) {
    const center = a.clone().add(b).add(c).divideScalar(3);
    if (spots.every((p) => p.center.distanceToSquared(center) > 0.06 ** 2))
      spots.push({ center, lines: [a, b, c, a] });
  }
  const all = faces.flat();
  return spots.map((spot) => ({ ...spot, faces: all }));
}
