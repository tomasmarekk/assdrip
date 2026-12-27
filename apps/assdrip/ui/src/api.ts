import { invoke } from "@tauri-apps/api/core";

export type Triple = [number, number, number];
export type Placement = {
  translation_mm: Triple;
  degrees: Triple;
  scale: number;
  factors?: Triple;
};
export type Finish = { color: Triple; roughness: number; metallic: number };
export type Textures = Finish & {
  name: string;
  original?: Finish | null;
  base: number | null;
  normal: number | null;
  orm: number | null;
};
export type Layering = {
  enabled: boolean;
  thicknessMm: number;
  pushOut: boolean;
  tuckIn: boolean;
  tuckStrength?: number;
  underCollar?: boolean;
  outward: number;
  inward: number;
};
export type Piece = {
  clearance?: number;
  sourceName?: string;
  pairPossible?: boolean;
  canSeparate?: boolean;
  canUndo?: boolean;
  canRedo?: boolean;
  layering?: Layering;
  id: string;
  name: string;
  visible: boolean;
  revision: number;
  fit: boolean;
  dress?: boolean;
  neckline?: boolean;
  weighted: boolean;
  frozen: number;
  movement?: number;
  faces: number;
  gravity?: number;
  response?: import("./movement").FabricResponse;
  detail?: number;
  placement: Placement;
  warnings: string[];
  opacityReview?: boolean;
  masked?: boolean;
  materials: Textures[];
};
export type Clip = {
  identity: string;
  name: string;
  frames: number;
  fps: number;
};
export type Profile = {
  skin: boolean;
  hair?: boolean;
  canRefreshAppearance?: boolean;
  canConnect: boolean;
  project: string | null;
  hash: string;
  name: string;
  bones: number;
  arms?: import("./bind-pose").ArmRig | null;
  boneNames: string[];
  jointPositions?: Record<string, Triple>;
  faces: number;
};
export type Card = {
  thumbnail?: string | null;
  studio: boolean;
  reference: boolean;
  name: string;
  hash: string;
  height_cm: number;
  engine: string;
  origin: string;
};
export type Session = {
  brushing?: string | null;
  previewKey: string | null;
  starter: { installation: string; names: string[] } | null;
  name: string;
  profile: Profile | null;
  pieces: Piece[];
  outfits: { name: string; layers: number[] }[];
  cards: Card[];
  peers: { hash: string; asset: string }[];
  clips: { name: string; path: string; frames: number }[];
  saved: string | null;
  dirty: boolean;
  clip: Clip | null;
  message: string;
  result: unknown;
};
export type Capture = { hash: string; name: string; clips: string[] };
export type Project = {
  project: {
    name: string;
    associated?: string;
    association: string;
    enabled: boolean | null;
    plugin: boolean;
    paired: boolean;
    wardrobe: boolean | null;
  };
  file: string;
  installation: string | null;
  captures: Capture[];
  notes: string[];
};
export type Asset = {
  thumbnail?: string;
  name: string;
  path: string;
  kind: string;
};
export type Inventory = {
  shareVersion: string | null;
  other?: { file: string; assets: Asset[] };
  engine: string;
  count: number;
  assets: Asset[];
  native: boolean;
};
export type Report = {
  frames: {
    crossings: number;
    self: number;
    depth: number;
    min: number;
    stretch: number;
    unknown: number;
    touches: number;
    focus: Triple | null;
    marks: Triple[];
    partial: boolean;
    fold: [Triple, Triple] | null;
    edge: [number, number] | null;
  }[];
  worst: number;
  fold: number;
  peak: number;
};
export type Action = { type: string; [k: string]: unknown };
// Some commands (save, publish, brush, review) consume the reply without
// showing its general-purpose message. Always deliver the library status
// before handing the result to the command-specific UI.
export async function send(action: Action, listing: (warning: string, reply: Session) => void) {
  const reply = await invoke<Session & {
    libraryWarning?: string;
    actionMessage?: string;
  }>("dispatch", { action });
  reply.message = reply.actionMessage ?? reply.message;
  listing(reply.libraryWarning ?? "", reply);
  return reply;
}
export const buffer = (id: string, image: number | null = null) =>
  invoke<ArrayBuffer>("scene_data", { id, image });
export const pick = (kind: string) => invoke<string | null>("pick", { kind });
export const cancel = () => invoke<void>("stop_task");
export const progress = () =>
  invoke<{ stage: string; count: number }>("progress");
