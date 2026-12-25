import { Box3, Vector3 } from "three";

export type OpeningReview = {
  count: number;
  regions: string[];
  percent?: number;
  triangles: number[][];
};

// The native scan returns point IDs, not indices into the split UV buffer.
export function accessoryReview(
  faces: number[][],
  points: Float32Array,
  gloves: boolean,
): OpeningReview | undefined {
  if (!faces.length) return;
  const triangles: number[][] = [];
  for (const face of faces) {
    if (face.length !== 3) return;
    for (const id of face) {
      if (!Number.isInteger(id) || id < 0 || 3 * id + 2 >= points.length)
        return;
      const xyz = [points[3 * id], points[3 * id + 1], points[3 * id + 2]];
      if (!xyz.every(Number.isFinite)) return;
      triangles.push(xyz);
    }
  }
  return {
    count: faces.length,
    regions: [gloves ? "Wrist openings" : "Shoe lining"],
    triangles,
  };
}

// Group by shared fitted corners, including exact copies across UV seams.
// The dominant triangle gives a direction even on a double-sided lining.
export function openingViews(triangles: number[][]) {
  const groups = new Map<number, { bounds: Box3; normal: Vector3 }>();
  const owner = new Map<string, number>();
  const parent: number[] = [];
  function root(i: number) {
    while (parent[i] !== i) {
      parent[i] = parent[parent[i]];
      i = parent[i];
    }
    return i;
  }
  for (let i = 0; i + 2 < triangles.length; i += 3) {
    parent[i] = i;
    for (let j = i; j < i + 3; j++) {
      const key = triangles[j].join(",");
      const other = owner.get(key);
      if (other === undefined) owner.set(key, i);
      else parent[root(i)] = root(other);
    }
  }
  for (let i = 0; i + 2 < triangles.length; i += 3) {
    const id = root(i);
    const area = groups.get(id) ?? {
      bounds: new Box3(),
      normal: new Vector3(),
    };
    const a = new Vector3().fromArray(triangles[i]);
    const b = new Vector3().fromArray(triangles[i + 1]);
    const c = new Vector3().fromArray(triangles[i + 2]);
    area.bounds.expandByPoint(a).expandByPoint(b).expandByPoint(c);
    const normal = b.sub(a).cross(c.sub(a));
    if (normal.lengthSq() > area.normal.lengthSq()) area.normal.copy(normal);
    groups.set(id, area);
  }
  return Array.from(groups.values(), ({ bounds, normal }) => {
    const center = bounds.getCenter(new Vector3());
    const span = bounds.getSize(new Vector3()).length();
    return { center, span, normal: normal.normalize() };
  }).sort((a, b) => b.span - a.span);
}
