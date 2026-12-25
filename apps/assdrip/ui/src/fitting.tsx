import {
  Direction,
  Clearance,
  DressLength,
  Option,
  LimbPlacement,
  RigidMount,
} from "./area-settings";
import { PlacementFields, PlacementIcon } from "./placement-fields";
import "./placement-fields.css";
import { FitCheck } from "./fit-check";
import { MeshReview, PartReview } from "./mesh-review";
import { accessoryReview, type OpeningReview } from "./opening-review";
import { PanelHeading } from "./panels";
import { Badge, Progress } from "@assdrip/ui";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  neutralArms,
  presetArms,
  type ArmPose,
  type ArmRig,
} from "./bind-pose";
import { shortcut } from "./session";
import { MaterialEditor, useMaterials } from "./material-editor";
import { Button, Spinner } from "@assdrip/ui";
import {
  Move3D,
  Sun,
  Snowflake,
  Info,
  Pin,
  CircleDot,
  CircleDashed,
  Bone,
  PersonStanding,
  UserRound,
  TriangleAlert,
  Ellipsis,
  X,
  ScanLine,
  Box,
  FileBox,
  Shirt,
  ChevronDown,
  RotateCcw,
  Move,
  Accessibility,
  Check,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { Tool, Range } from "./controls";
import {
  editPlacement,
  isIdentityPlacement,
  placementDraft,
  recallPlacement,
  validPlacement,
  type Mode,
  type PlacementDraft,
} from "./placement";
import { stretchLimit } from "./fit-strain";
import { attachmentJoints, suggestedMount, type Joints } from "./attachment";
import type { Piece, Placement, Action } from "./api";
import type { Viewport } from "./viewport";
import {
  presets,
  initialSelection,
  selectionFor,
  switchZone,
  keysFor,
  zones,
  dressHem,
  defaultAnchor,
  patternFor,
  identity,
  type Foot,
} from "./zones";

const mountAnchors = ["head", "neck_01", "spine_05", "spine_03", "pelvis"];
const accessories: Record<string, string> = {
  Backpack: "backpack",
  Glasses: "glasses",
  Hat: "hat",
  Tie: "tie",
  Belt: "belt",
  Hood: "hood",
};
const gloveKinds = { left: "gloveLeft", right: "gloveRight", pair: "gloves" };
const steps = ["Review mesh", "Body area", "Position & fit"];
const silhouettes: Record<string, string> = {
  Dress:
    "M9 3Q12 6 15 3L17 4 15 9Q14 11 20 20Q12 23 4 20Q10 11 9 9L7 4Z M9 10H15",
  Top: "M8 3Q12 7 16 3L22 7 19 11 17 10V21H7V10L5 11 2 7Z",
  Shirt:
    "M8 3L12 6 16 3 19 5 22 17 19 18 17 11V21H7V11L5 18 2 17 5 5Z M12 6V21 M8 4L9 8 12 6 15 8 16 4",
  Tie: "M9 3H15L14 7H10L9 3Z M10 7L8 18L12 22L16 18L14 7",
  Jacket:
    "M9 3L12 6 15 3 19 5 22 17 19 18 17 11V21H7V11L5 18 2 17 5 5Z M12 6V21 M8 4L9 8 12 11 15 8 16 4",
  Vest: "M8 3L12 9 16 3 19 4Q16 10 19 11V20L14 21 12 19 10 21 5 20V11Q8 10 5 4Z M12 9V19",
  Skirt: "M7 5H17L21 19Q12 22 3 19Z M7 8H17 M10 9L8 20 M14 9L16 20",
  Pants: "M6 3H18L19 21H14L12 10 10 21H5Z M6 6H18 M12 6V8",
  Belt: "M2 9Q12 11 22 9V15Q12 17 2 15Z M9 10V16H15V10Z M13 13H16",
  Accessories: "M4 3Q4 14 12 15Q20 14 20 3 M8 15L12 11 16 15 12 21Z",
  Footwear:
    "M3 11Q7 14 10 7L15 12 21 14Q23 15 21 18H3Q1 14 3 11Z M3 15H21 M12 10L10 12",
  Gloves:
    "M8 21L7 17 3 11Q3 8 7 11V5Q8 3 10 5V3Q11 1 13 3V5Q15 3 16 5V7Q19 5 19 8V13L17 18V21Z M8 18H17",
  Hat: "M6 13L7 6Q8 4 12 6Q16 4 17 6L18 13Q23 13 22 16Q12 20 2 16Q1 13 6 13Z M6 13Q12 15 18 13",
  Hood: "M4 20V10C4 0 20 0 20 10V20L15 17V10C15 5 9 5 9 10V17Z",
  Backpack: "M9 5V3H15V5 M5 10Q5 5 12 5Q19 5 19 10V21H5Z M8 21V14H16V21",
  Glasses: "M2 9H9V15H2Z M15 9H22V15H15Z M9 11H15 M2 9L5 5 M22 9L19 5",
  "Full body":
    "M9 3L12 5 15 3 19 5 22 12 19 13 16 9 18 21H14L12 14 10 21H6L8 9 5 13 2 12 5 5Z M8 11H16",
};
function CutIcon({ name }: { name: string }) {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.55"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={silhouettes[name]} />
    </svg>
  );
}

function Areas({
  selectable,
  selection,
  onToggle,
}: {
  selectable: (id: number) => boolean;
  selection: Set<number>;
  onToggle: (id: number) => void;
}) {
  return (
    <svg
      className="areas"
      viewBox="0 0 140 332"
      role="group"
      aria-label="Select body areas"
    >
      {zones.flatMap(([label, , , , , d], index) =>
        keysFor(index).map((id) => {
          const text =
            (index < 5 ? "" : id < 0 ? "Screen left " : "Screen right ") +
            label;
          return (
            <path
              key={id}
              role="button"
              aria-disabled={!selectable(id)}
              style={selectable(id) ? undefined : { pointerEvents: "none" }}
              aria-pressed={selection.has(id)}
              tabIndex={selectable(id) ? 0 : -1}
              aria-label={text}
              transform={
                (index >= 5 && index < 8 ? id < 0 : id > 0)
                  ? "translate(140 0) scale(-1 1)"
                  : undefined
              }
              d={d}
              onClick={() => onToggle(id)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  onToggle(id);
                }
              }}
            >
              <title>{text}</title>
            </path>
          );
        }),
      )}
    </svg>
  );
}

type FitOptions = {
  correct: boolean;
  ease: number;
  keep: boolean;
  weightRange?: number;
};

// Extra setup choices are local to the open workspace. The saved source
// transform always comes from the native layer, including after an undo.
export type ManualSetup = {
  kind: string;
  side: Foot;
  areas: number[];
  anchor?: string;
  options: FitOptions;
};

type Props = {
  hair?: { tuck: boolean; change: (on: boolean) => void };
  unfreeze: () => void;
  run: (a: Action) => Promise<boolean | undefined>;
  item: Piece;
  pieces: Piece[];
  view: Viewport;
  busy: boolean;
  added: boolean;
  arms?: ArmRig | null;
  bones: string[];
  positions?: Joints;
  clipName?: string;
  chooseCharacter?: () => void;
  saved?: ManualSetup;
  finish: (a?: Action, setup?: ManualSetup) => void;
};
function FitFeedback({ label }: { label: string }) {
  const [seconds, elapsed] = useState<number>();
  useEffect(() => {
    const start = performance.now();
    const update = () =>
      elapsed(Math.floor((performance.now() - start) / 1000));
    const show = setTimeout(update, 160);
    const timer = setInterval(update, 1000);
    return () => {
      clearTimeout(show);
      clearInterval(timer);
    };
  }, []);
  return seconds === undefined ? null : (
    <div className="fitFeedback row">
      <Spinner />
      <span className="grow" role="status">
        {label}
      </span>
      {seconds > 0 && <small>{seconds} s</small>}
    </div>
  );
}

export function Fitting({
  hair,
  unfreeze,
  item,
  pieces,
  view,
  busy,
  added,
  bones,
  positions,
  arms,
  clipName,
  chooseCharacter,
  saved,
  finish,
  run,
}: Props) {
  const materials = useMaterials(item, view);
  const adjusting = item.fit;
  const [protect, setProtect] = useState(true);
  const [step, go] = useState(adjusting ? 2 : added ? 0 : 1);
  const [hint] = useState(() => view.setupHint(item));
  const [kind, pick] = useState<string>(saved?.kind ?? hint.kind);
  const splitAxis =
    item.canSeparate && !item.weighted && !item.frozen ? hint.split : undefined;
  const [partCounts] = useState(() => view.materialFaces(item.id));
  const canChooseParts =
    item.canSeparate &&
    !item.weighted &&
    !item.frozen &&
    partCounts.length === item.materials.length &&
    partCounts.filter(Boolean).length > 1;
  const label = item.name + " " + (item.sourceName ?? "");
  const [selection, select] = useState(() =>
    saved ? new Set(saved.areas) : initialSelection(kind, hint.side, label),
  );
  const [anchor, chooseAnchor] = useState(saved?.anchor);
  const [mirror, reflect] = useState(true);
  const [mode, choose] = useState<Mode>("translate");
  const initial = adjusting ? identity : item.placement;
  const [draft, setDraft] = useState(() => placementDraft(initial));
  const placement = draft.value;
  const savedEase = item.clearance ?? 3;
  const autoOptions = useState<FitOptions>({
    correct: true,
    ease: adjusting ? savedEase : 3,
    keep: false,
  });
  const manualOptions = useState<FitOptions>(
    saved?.options ?? { correct: true, ease: 3, keep: false },
  );
  const locked = adjusting && !!item.frozen;
  const [confirming, confirmFit] = useState(false);
  const [showStraighten, enableStraighten] = useState(kind === "Shirt");
  const [matchRise, setMatchRise] = useState(true);
  const [review, reviewMesh] = useState<"split" | "open" | "parts">();
  const [areaStep, showAreas] = useState(false);
  const [options, showOptions] = useState(false);
  const [turns, setTurns] = useState(0);
  const [straighten, align] = useState(0);
  const [side, foot] = useState<Foot>(saved?.side ?? hint.side);
  const [duplicate, mirrorShoe] = useState(false);
  const [underCollar, tuck] = useState(true);
  const shoe = kind === "Footwear";
  const gloves = kind === "Gloves";
  const custom = kind === "Accessories";
  const joints = attachmentJoints(bones);
  const attach = shoe ? side : gloves ? gloveKinds[side] : accessories[kind];
  const [mountJoint, setMountJoint] = useState<string>();
  const [correctMount, setCorrectMount] = useState<boolean>();
  const rigid = kind === "Hat" || kind === "Glasses" || kind === "Backpack";
  const mountJoints = rigid
    ? mountAnchors.filter((b) => bones.includes(b))
    : [];
  const preferred = kind === "Backpack" ? ["spine_03", "spine_05"] : ["head"];
  const attachment =
    mountJoint ?? preferred.find((b) => mountJoints.includes(b));
  const mount =
    rigid && attachment
      ? { joint: attachment, correct: correctMount ?? kind === "Backpack" }
      : undefined;
  const [positionFirst, preferManual] = useState(
    () => !adjusting && (!!saved || !isIdentityPlacement(item.placement)),
  );
  const style = adjusting
    ? null
    : patternFor(selection, kind, false, matchRise, turns);
  const skirtHem = adjusting ? null : dressHem(selection, kind, false);
  const suggestedJoint = custom
    ? suggestedMount(label, bones)
    : defaultAnchor(kind, selection, bones);
  const selectedJoint =
    anchor ??
    (suggestedJoint && bones.includes(suggestedJoint) ? suggestedJoint : "");
  const hasPreset =
    !!attach ||
    !!style ||
    skirtHem !== null ||
    (custom && !!positions?.[selectedJoint]);
  const missingBody = !!chooseCharacter;
  const manual = !adjusting && (missingBody || positionFirst || !hasPreset);
  // Editing a custom area may force Self-position. Once there, stay in
  // source coordinates until the user explicitly requests Auto fit.
  useEffect(() => {
    if (manual && !missingBody) preferManual(true);
  }, [manual, missingBody]);
  const [preferences, configure] = manual ? manualOptions : autoOptions;
  const { correct, ease, keep, weightRange } = preferences;
  const correctContact = (correct: boolean) =>
    configure({ ...preferences, correct });
  const allow = (ease: number) => configure({ ...preferences, ease });
  const range = (weightRange?: number) =>
    configure({ ...preferences, weightRange });
  const choosing = step === 1 && !manual && !areaStep;
  const targeting = step === 1 && !manual && areaStep;
  const joint = !adjusting && (manual || custom) ? selectedJoint : "";
  const reviewing = !missingBody && manual && step === 2;
  const [pose, setPose] = useState<ArmPose>(neutralArms);
  const [poseStart, editPose] = useState<ArmPose>();
  const [mirrorArms, setMirrorArms] = useState(true);
  const matching = !!poseStart && step === 1 && manual && !joint;
  const posed = manual && !joint && pose.some((q) => q[3] !== 1);
  const matched = posed && !matching && step === 1;
  const posePanel = matching || matched;
  function cancelPose() {
    if (poseStart) setPose(poseStart);
    editPose(undefined);
    showOptions(false);
  }
  function resetPose() {
    editPose(undefined);
    setPose(neutralArms());
  }
  const editing =
    !locked &&
    !confirming &&
    !review &&
    (manual && !missingBody ? step === 1 && !matching : step === 2);
  const distance =
    weightRange ??
    (manual || style?.cut === "outfit"
      ? 250
      : style?.cut === "sleeves"
        ? 150
        : 85);
  const accessory =
    !adjusting && !manual && attach
      ? {
          kind: attach,
          mount,
          turns,
          keep,
          underCollar: kind === "Tie" && underCollar,
        }
      : undefined;
  const [automatic, setAutomatic] = useState(true);
  const [status, report] = useState("");
  const [contact, prepared] = useState<boolean>();
  useEffect(() => {
    let current = true;
    void view.prepareContact().then((ok) => {
      if (current) prepared(ok);
    });
    return () => {
      current = false;
    };
  }, [view, item.id]);
  const [pattern, received] = useState<{
    key: string;
    shape: string;
    ease: number;
    points: Float32Array;
    stretched?: number;
  }>();
  const [failed, fail] = useState<{ key: string; error: string }>();
  const hem = manual ? null : skirtHem;
  const autoReview =
    step === 2 && !manual && !accessory && !!style && style.cut !== "skirt";
  const inspecting = confirming || (reviewing && !joint);
  const unavailable = autoReview && !inspecting && contact === false;
  const cut = manual
    ? {
        cut: correct ? "placed" : "exact",
        low: 0,
        high: 0.9,
        cuff: 0.58,
        pose: posed ? pose : undefined,
        sleeveWeights: style?.cut === "sleeves",
      }
    : style && style.cut !== "skirt"
      ? {
          ...style,
          ...(style.cut === "sleeves" ? { straighten } : {}),
          skipCorrection: !correct,
        }
      : style;
  const shape = JSON.stringify({
    revision: item.revision,
    hem,
    pattern: manual ? cut : style,
    accessory,
    placement: manual ? placement : undefined,
  });
  const scanGarment =
    !!cut &&
    !accessory &&
    correct &&
    ["placed", "upper", "sleeves", "legs", "outfit"].includes(cut.cut);
  const isolated = step === 0 || review === "split" || review === "parts";
  useLayoutEffect(() => {
    if (kind === "Hat" && !isolated) return view.previewHat(item.id);
  }, [kind, isolated, view, item.id]);
  const key =
    locked || isolated
      ? null
      : adjusting
        ? JSON.stringify({
            revision: item.revision,
            ease: ease === savedEase ? undefined : ease,
          })
        : manual
          ? reviewing && !joint
            ? JSON.stringify({
                revision: item.revision,
                hem,
                pattern: cut,
                ease,
                placement,
              })
            : null
          : accessory
            ? shape
            : hem === null && !cut
              ? null
              : JSON.stringify({
                  revision: item.revision,
                  hem,
                  pattern: cut,
                  ease,
                });
  const memo = useRef(new Map<string, Float32Array>());
  const activeDraft = useRef(draft);
  const drafts = useRef(new Map<string, PlacementDraft>());
  const numericEdit = useRef<symbol>(undefined);
  const tool = useRef<ReturnType<Viewport["manipulate"]>>(undefined);
  // A clearance change keeps the same coordinate system. Continue showing
  // the last compatible registration while the replacement is being solved.
  const points =
    key !== null && pattern?.shape === shape ? pattern.points : undefined;
  const error = key !== null && failed?.key === key ? failed.error : undefined;
  const session = useRef<string>(undefined);
  // Source coordinates are common to every manual garment type. An offset
  // on a registered mesh is only meaningful for that same registration.
  const scope = manual
    ? "manual"
    : adjusting || points
      ? kind + shape
      : JSON.stringify([item.revision, kind, joint, keep, ...selection]);
  useLayoutEffect(() => {
    if (
      !manual &&
      !accessory &&
      !locked &&
      !confirming &&
      contact &&
      step === 2 &&
      automatic &&
      !busy &&
      (points || adjusting)
    )
      return view.liveContact(item.id);
  }, [
    manual,
    locked,
    confirming,
    contact,
    step,
    automatic,
    busy,
    view,
    item.id,
    points,
    adjusting,
    !!accessory,
  ]);
  const pending = key !== null && pattern?.key !== key && !error;
  const ready =
    !locked &&
    (adjusting
      ? placement !== identity || ease !== savedEase
      : !!selection.size) &&
    !pending &&
    !error &&
    !busy &&
    validPlacement(placement);
  const [hover, read] = useState<Placement>();
  function displayDraft(next: PlacementDraft) {
    activeDraft.current = next;
    read(undefined);
    setDraft(next);
  }
  function change(p: Placement, field?: symbol) {
    displayDraft(
      editPlacement(
        activeDraft.current,
        isIdentityPlacement(p) ? identity : p,
        field,
      ),
    );
  }
  function history(redo: boolean) {
    displayDraft(recallPlacement(activeDraft.current, redo));
  }
  useLayoutEffect(
    () => view.fittingView(item.id, isolated),
    [isolated, item.id, view, pieces],
  );
  useLayoutEffect(() => {
    if (arms && step === 1 && (matching || posed)) {
      return view.fittingPose(
        arms,
        pose,
        mirrorArms,
        matching && !busy ? setPose : undefined,
      );
    }
  }, [arms, step, matching, posed, pose, mirrorArms, busy, view, pieces]);
  useEffect(() => {
    if (key === null) return;
    fail(undefined);
    // The openings scan needs the same cached mesh in the native worker.
    const known =
      scanGarment || manual || autoReview ? undefined : memo.current.get(key);
    let current = true,
      frame = 0;
    function accept(points: Float32Array) {
      if (!current || !key) return;
      if (tool.current?.dragging()) {
        frame = requestAnimationFrame(() => accept(points));
        return;
      }
      const stretched =
        manual || adjusting
          ? undefined
          : view.fitStretch(
              item,
              points,
              accessory?.kind === "gloves" ? positions : undefined,
            );
      received({ key, shape, points, stretched, ease });
    }
    if (known) {
      accept(known);
      return () => {
        current = false;
        cancelAnimationFrame(frame);
      };
    }
    const timer = setTimeout(
      () =>
        void invoke<ArrayBuffer>(
          accessory ? "accessory_preview" : "dress_preview",
          {
            id: item.id,
            revision: item.revision,
            ...JSON.parse(key),
          },
        ).then(
          (data) => {
            if (!current) return;
            const points = new Float32Array(data);
            if (memo.current.size >= 4)
              memo.current.delete(memo.current.keys().next().value!);
            if (!manual && !scanGarment && !autoReview)
              memo.current.set(key, points);
            accept(points);
          },
          (e) => {
            if (current) fail({ key, error: String(e) });
          },
        ),
      adjusting ? 32 : 60,
    );
    return () => {
      current = false;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, [key, shape, item.id, item.revision, adjusting]);
  // Keep the disposable preview and its GPU buffers for compatible solves.
  // Position changes and clearance edits must not replace the source mesh.
  useLayoutEffect(() => {
    if (!isolated && points) return view.pattern(item.id, points);
  }, [view, item.id, item.revision, isolated, !!points, shape]);
  useLayoutEffect(() => {
    if (!isolated && points) view.refitted(item.id, points, identity);
  }, [view, item.id, isolated, points]);
  useLayoutEffect(() => {
    const delta =
      points && pending && !manual && !accessory && automatic && contact
        ? ease - pattern!.ease
        : 0;
    view.previewClearance(delta);
  }, [view, points, pending, manual, !!accessory, automatic, contact, ease]);
  useLayoutEffect(() => {
    if (isolated || session.current === scope) return;
    if (
      session.current &&
      (activeDraft.current.undo.length || activeDraft.current.redo.length)
    )
      drafts.current.set(session.current, activeDraft.current);
    session.current = scope;
    const restored = drafts.current.get(scope);
    displayDraft(
      restored ??
        placementDraft(
          manual || adjusting
            ? initial
            : points
              ? identity
              : view.placementFor(
                  item.id,
                  selection,
                  keep,
                  kind,
                  initial,
                  joint,
                  positions,
                ),
        ),
    );
  }, [
    scope,
    item.id,
    view,
    selection,
    points,
    keep,
    isolated,
    adjusting,
    missingBody,
  ]);
  useLayoutEffect(() => {
    if (isolated) return;
    if (!editing || busy) {
      return view.showPlacement(
        item.id,
        points ? identity : initial,
        (reviewing && points) || !validPlacement(activeDraft.current.value)
          ? identity
          : activeDraft.current.value,
      );
    }
    const handles = view.manipulate(
      item,
      mode,
      read,
      change,
      points ? identity : initial,
    );
    if (validPlacement(activeDraft.current.value))
      handles?.update(activeDraft.current.value);
    tool.current = handles;
    return () => {
      tool.current = undefined;
      handles?.dispose();
    };
  }, [view, item, mode, step, editing, busy, points, selection, keep, scope]);
  useLayoutEffect(() => {
    if (validPlacement(placement)) tool.current?.update(placement);
  }, [placement]);
  useEffect(() => {
    report("");
    if (manual || !key || !points || busy || isolated || pending || error)
      return;
    if (
      accessory ||
      ((!automatic || unavailable) && !confirming) ||
      placement === identity
    ) {
      view.refitted(item.id, points, identity);
      return;
    }
    if (!validPlacement(placement)) return;
    const p = placement;
    let active = true,
      frame = 0;
    const current = () => active && p === activeDraft.current.value;
    // Never rebind the handles or replace geometry underneath a new drag.
    function show(data: Float32Array, failure?: string) {
      if (!current()) return;
      if (tool.current?.dragging()) {
        frame = requestAnimationFrame(() => show(data, failure));
        return;
      }
      view.refitted(item.id, data, failure === undefined ? p : identity);
      report(failure ?? "Fit updated");
    }
    const timer = setTimeout(function recalc() {
      if (!current()) return;
      if (tool.current?.dragging()) {
        frame = requestAnimationFrame(recalc);
        return;
      }
      report("Updating fit…");
      void invoke<ArrayBuffer>("dress_preview", {
        id: item.id,
        revision: item.revision,
        ...JSON.parse(key),
        placement: p,
      })
        .then((data) => show(new Float32Array(data)))
        .catch((e) => show(points, String(e)));
    }, 42);
    return () => {
      active = false;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, [
    key,
    points,
    placement,
    confirming,
    unavailable,
    automatic,
    pending,
    error,
    isolated,
    busy,
    view,
    item.id,
    item.revision,
  ]);
  useEffect(() => {
    if (!editing || busy) return;
    const key = (e: KeyboardEvent) => {
      if (
        e.defaultPrevented ||
        e.altKey ||
        e.metaKey ||
        (e.target as HTMLElement)?.closest(
          "input,textarea,select,[contenteditable=true]",
        )
      )
        return;
      if (e.ctrlKey) {
        if (shortcut(e, "z") || shortcut(e, "y")) {
          e.preventDefault();
          history(e.shiftKey || shortcut(e, "y"));
        }
        return;
      }
      if (shortcut(e, "w")) choose("translate");
      if (shortcut(e, "e")) choose("rotate");
      if (shortcut(e, "r")) choose("scale");
      if (e.key === "Escape") change(activeDraft.current.base);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [editing, busy]);
  useEffect(() => {
    if (
      isolated ||
      (manual && !reviewing) ||
      busy ||
      error ||
      pending ||
      !validPlacement(placement)
    )
      return;
    if (
      !manual &&
      !accessory &&
      ((automatic && !unavailable) || confirming) &&
      points &&
      placement !== identity &&
      status !== "Fit updated"
    )
      return;
    // A second drag can overlap the settlement timer. Escape or a click
    // without motion will not change placement, so retry after release.
    let frame = 0;
    const timer = setTimeout(function settle() {
      if (tool.current?.dragging()) frame = requestAnimationFrame(settle);
      else view.setupSpacing(item.id, accessory, !!joint);
    }, 75);
    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, [
    manual,
    reviewing,
    joint,
    isolated,
    busy,
    error,
    pending,
    placement,
    confirming,
    unavailable,
    automatic,
    points,
    status,
    view,
    item.id,
    pieces,
  ]);
  useLayoutEffect(
    () => () => view.endSetup(),
    [view, item.id, isolated, manual, reviewing],
  );
  // Inspect the exact preview only after the user stops moving. The normal
  // Fit & wear path never edits topology, even if an opening looks sealed.
  const scanAccessory =
    !!accessory &&
    ((gloves && side === "pair") || shoe) &&
    !keep &&
    turns === 0 &&
    placement === identity;
  const scanKey =
    step === 2 &&
    !busy &&
    !pending &&
    !error &&
    points &&
    ready &&
    (scanAccessory ||
      (scanGarment &&
        (reviewing || placement === identity || status === "Fit updated")))
      ? JSON.stringify({
          id: item.id,
          revision: item.revision,
          ...(scanAccessory
            ? { accessory }
            : {
                placement,
                pattern: cut,
                ease,
                autoRange: !manual && weightRange === undefined,
              }),
        })
      : null;
  const checkKey =
    inspecting &&
    step === 2 &&
    !review &&
    !accessory &&
    !busy &&
    !hover &&
    key &&
    points &&
    !pending &&
    !error &&
    !adjusting &&
    (reviewing || placement === identity || status === "Fit updated")
      ? JSON.stringify({ ...JSON.parse(key), id: item.id, placement })
      : null;
  const [blocked, found] = useState<{
    key: string;
    count: number;
    proposal?: OpeningReview;
  }>();
  useEffect(() => {
    if (!scanKey || !points) return;
    let active = true;
    const timer = setTimeout(() => {
      void invoke<number | OpeningReview | number[][]>(
        scanAccessory ? "blocked_accessory" : "blocked_openings",
        { request: JSON.parse(scanKey) },
      )
        .then((result) => {
          if (!active) return;
          if (typeof result === "number") {
            found({ key: scanKey, count: result });
            return;
          }
          const proposal = Array.isArray(result)
            ? accessoryReview(result, points, gloves)
            : result;
          found({ key: scanKey, count: proposal?.count ?? 0, proposal });
        })
        .catch(() => {
          if (active) found(undefined);
        });
    }, 180);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [scanKey, scanAccessory, points, gloves]);
  const openings = scanKey && blocked?.key === scanKey ? blocked.count : 0;
  useEffect(() => {
    if (!busy && review === "open" && !openings) reviewMesh(undefined);
  }, [review, busy, openings]);
  function toggleStraighten(on: boolean) {
    enableStraighten(on);
    if (!on) align(0);
  }
  const advanced =
    options ||
    ![
      "Pants",
      "Tie",
      "Footwear",
      "Gloves",
      "Hat",
      "Glasses",
      "Backpack",
      "Dress",
      "Shirt",
      "Belt",
      "Hood",
      "Accessories",
    ].includes(kind);
  const areaMap = (
    <Areas
      selectable={(id) => (shoe ? Math.abs(id) >= 10 : !accessory)}
      selection={
        shoe && duplicate && !manual ? selectionFor(kind, "pair") : selection
      }
      onToggle={(id) => {
        resetPose();
        chooseAnchor(undefined);
        if (shoe) {
          if (Math.abs(id) >= 10) {
            const footSide = id > 0 ? "left" : "right";
            if (item.pairPossible === false) mirrorShoe(false);
            foot(footSide);
            select(selectionFor(kind, footSide));
          }
        } else if (!accessory) select(switchZone(selection, id, mirror));
      }}
    />
  );
  const shown = hover ?? placement;
  function chooseKind(name: string) {
    setTurns(0);
    align(0);
    enableStraighten(name === "Shirt");
    setMountJoint(undefined);
    setCorrectMount(undefined);
    resetPose();
    chooseAnchor(undefined);
    showAreas(false);
    showOptions(false);
    mirrorShoe(false);
    pick(name);
    const nextSide =
      name === hint.kind
        ? hint.side
        : item.pairPossible ||
            (item.pairPossible === undefined && name === "Gloves")
          ? "pair"
          : "right";
    foot(nextSide);
    select(initialSelection(name, nextSide, label));
  }
  function manualSetup(): ManualSetup {
    return {
      kind,
      side,
      areas: [...selection],
      anchor: missingBody ? undefined : joint,
      options: preferences,
    };
  }
  function savePlacement() {
    finish({ type: "place", id: item.id, placement }, manualSetup());
  }
  async function next(placementOnly = false) {
    showOptions(false);
    if (matching) {
      editPose(undefined);
      return;
    }
    if (step === 0 && materials.invalid !== undefined) return;
    if (step === 0 && materials.dirty && !(await run(materials.command())))
      return;
    if (step !== 2) {
      editPose(undefined);
      go(step + 1);
      return;
    }
    if (missingBody) {
      savePlacement();
      return;
    }
    if (joint) {
      finish(
        {
          type: "attachRigid",
          id: item.id,
          revision: item.revision,
          joint,
          placement,
        },
        manualSetup(),
      );
      return;
    }
    if (accessory) {
      finish({
        type: "wearAccessory",
        id: item.id,
        revision: item.revision,
        accessory,
        placement,
        duplicate: shoe && side !== "pair" && duplicate,
      });
      return;
    }
    if (adjusting) {
      finish({
        type: "adjustFit",
        ease: ease === savedEase ? undefined : ease,
        protect: !!clipName && protect,
        id: item.id,
        revision: item.revision,
        placement,
      });
      return;
    }
    if (autoReview && !confirming) {
      confirmFit(true);
      return;
    }
    finish(
      {
        type: "tailor",
        ...(placementOnly ? { placementOnly: true } : {}),
        id: item.id,
        revision: item.revision,
        placement,
        hem,
        pattern: cut,
        ease: key === null ? null : ease,
        dress: !manual && kind === "Dress",
        distance,
        ...(!manual && weightRange === undefined && cut && cut.cut !== "skirt"
          ? { autoRange: true }
          : {}),
      },
      manual ? manualSetup() : undefined,
    );
  }
  const placementControls = (
    <div
      className="section poseControls"
      onFocusCapture={(e) => {
        numericEdit.current =
          e.target instanceof HTMLInputElement ? Symbol() : undefined;
      }}
    >
      {locked && (
        <>
          <div className="infoBox caution frozenNotice">
            <TriangleAlert />
            <div>
              <strong>
                {item.frozen.toLocaleString("en-US")} frozen points
              </strong>
              Unfreeze protected points before moving the entire garment.
            </div>
          </div>
          <Button
            size="sm"
            isDisabled={busy}
            variant="secondary"
            onPress={unfreeze}
          >
            <Sun />
            Open Unfreeze brush
          </Button>
        </>
      )}
      {matched && (
        <div className="row previewStatus">
          <Badge tone="success">Arms matched</Badge>
          <small>Mirror X {mirrorArms ? "enabled" : "disabled"}</small>
        </div>
      )}
      <PlacementFields
        modesOnly={matched && !options}
        mode={mode}
        choose={choose}
        placement={placement}
        shown={shown}
        change={(p) =>
          change(tool.current?.numeric(p) ?? p, numericEdit.current)
        }
        disabled={busy || locked}
        compact={adjusting || unavailable || (manual && !matched)}
        extra={options || (manual && mode === "scale") || !!accessory}
        unavailable={unavailable}
      />
      {matched && (
        <>
          <Option
            checked={correct}
            change={correctContact}
            label="Correct clipping on preview"
          />
          <div className="infoBox">
            <Info />
            Preview fit returns the arms and sleeves to the original pose.
          </div>
          <Button variant="secondary" size="sm" onPress={resetPose}>
            <RotateCcw />
            Reset pose
          </Button>
          {correct && (
            <>
              <h3>Fabric clearance</h3>
              <Clearance ease={ease} allow={allow} />
            </>
          )}
          {options && (
            <Button
              size="sm"
              variant="secondary"
              onPress={() => {
                editPose(pose);
                showOptions(false);
              }}
            >
              Edit arm pose
            </Button>
          )}
        </>
      )}
      {(!matched || options) && !locked && validPlacement(placement) && (
        <>
          {adjusting && (
            <>
              <h3>Fabric clearance</h3>
              <Clearance ease={ease} allow={allow} />
            </>
          )}
          {hair && kind === "Hat" && (
            <>
              <Option
                label="Tuck hair under hat"
                checked={hair.tuck}
                change={hair.change}
              />
              <small>
                Preview only. Keeps sideburns and facial hair visible.
              </small>
            </>
          )}
          {!accessory && !manual && !unavailable && (points || adjusting) && (
            <Option
              label="Follow body while moving"
              checked={automatic}
              change={setAutomatic}
            />
          )}
          {adjusting && clipName && (
            <Option
              label="Check poses on Apply"
              checked={protect}
              change={setProtect}
            />
          )}
          {adjusting && (
            <div className="infoBox">
              <Info />
              Keep the current shape, weights and fabric map.
              {item.masked ? " Check the existing body mask after moving." : ""}
            </div>
          )}
        </>
      )}
      {!locked && (!matched || options || !validPlacement(placement)) && (
        <>
          <div className="row equal poseActions">
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy || !draft.undo.length}
              onPress={() => history(false)}
            >
              Undo
            </Button>
            {draft.redo.length > 0 && (
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy}
                onPress={() => history(true)}
              >
                Redo
              </Button>
            )}
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => change(draft.base)}
            >
              Reset
            </Button>
          </div>
          {error && <p role="alert">{error}</p>}
          {status && status !== "Fit updated" && status !== "Updating fit…" && (
            <small role="status">{status}</small>
          )}
          {options && adjusting && clipName && (
            <small>
              {protect
                ? "Uses poses from " +
                  clipName +
                  " to adjust the resting shape. Fabric stays as painted."
                : "Only the reference pose will be checked."}
            </small>
          )}
        </>
      )}
    </div>
  );
  const method = (
    <div
      className="fitEase fitMethod"
      role="group"
      aria-label="Placement method"
    >
      <Button
        size="sm"
        variant="ghost"
        aria-pressed={!manual}
        isDisabled={
          busy || (custom && !hasPreset && !positions?.[suggestedJoint ?? ""])
        }
        onPress={() => {
          if (!manual) return;
          resetPose();
          showOptions(false);
          if (
            !hasPreset ||
            ((shoe || gloves) && side === "pair" && item.pairPossible === false)
          )
            chooseKind(kind);
          preferManual(false);
        }}
      >
        Auto fit
      </Button>
      <Button
        size="sm"
        variant="ghost"
        aria-pressed={manual}
        isDisabled={busy}
        onPress={() => {
          showOptions(false);
          preferManual(true);
        }}
      >
        Self-position
      </Button>
    </div>
  );
  const armControls = arms &&
    (selection.has(2) || selection.has(5) || selection.has(-5)) &&
    !joint && (
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={() => {
          preferManual(true);
          chooseAnchor("");
          showOptions(false);
          editPose(pose);
        }}
      >
        <Move3D />
        Match arm pose
      </Button>
    );
  const showMenu =
    posePanel ||
    choosing ||
    targeting ||
    (step === 1 && missingBody) ||
    step === 2;
  const reviewProps = { item, view, busy, back: () => reviewMesh(undefined) };
  if (review === "parts" && canChooseParts)
    return (
      <PartReview
        {...reviewProps}
        counts={partCounts}
        accept={(slots) =>
          void run({
            type: "extractItem",
            id: item.id,
            revision: item.revision,
            slots,
          })
        }
      />
    );
  if (review === "open" && openings > 0 && scanKey)
    return (
      <MeshReview
        {...reviewProps}
        kind="open"
        count={openings}
        proposal={blocked?.proposal}
        accept={() =>
          finish({
            type: scanAccessory ? "openAccessory" : "openCopy",
            request: JSON.parse(scanKey),
            expected: openings,
            ...(scanAccessory
              ? { duplicate: shoe && side !== "pair" && duplicate }
              : { distance }),
          })
        }
      />
    );
  if (review === "split" && splitAxis !== undefined)
    return (
      <MeshReview
        {...reviewProps}
        kind="split"
        axis={splitAxis}
        accept={(positive) => {
          if (positive === undefined) {
            reviewMesh(undefined);
            if (step === 0) go(1);
          } else
            void run({
              type: "extractItem",
              id: item.id,
              revision: item.revision,
              axis: splitAxis,
              positive,
            });
        }}
      />
    );
  return (
    <>
      <aside className="right fitting dock">
        <PanelHeading
          icon={
            step === 0 ? (
              <FileBox />
            ) : step === 1 && !missingBody ? (
              matching ? (
                <Accessibility className="armPoseIcon" />
              ) : matched ? (
                <PlacementIcon mode={mode} />
              ) : targeting ? (
                <PersonStanding />
              ) : (
                <Shirt />
              )
            ) : locked ? (
              <Snowflake />
            ) : confirming ? (
              <Shirt />
            ) : reviewing ? (
              <Bone />
            ) : (
              <PlacementIcon mode={mode} />
            )
          }
          title={
            matching
              ? "Match arm pose"
              : matched
                ? steps[2]
                : adjusting
                  ? "Adjust the fit"
                  : confirming
                    ? "Review auto fit"
                    : reviewing
                      ? joint
                        ? "Review attachment"
                        : "Review manual fit"
                      : choosing
                        ? "Choose garment"
                        : step === 1 && manual && !missingBody
                          ? "Self-position"
                          : steps[step]
          }
          subtitle={
            matching
              ? "2 / 3    ·    " + item.name
              : matched
                ? "3 / 3    ·    Matched pose"
                : adjusting
                  ? item.name +
                    "  /  " +
                    (item.weighted ? "Weighted" : "Fitted")
                  : step +
                    1 +
                    " / 3    ·    " +
                    (step === 1
                      ? missingBody
                        ? "Select a character"
                        : choosing
                          ? item.name
                          : kind
                      : step === 0
                        ? item.name
                        : missingBody
                          ? "Self-position"
                          : (manual ? "Self-position" : "Auto fit") +
                            " · " +
                            kind)
          }
        >
          {showMenu ? (
            <Tool
              label={step === 2 ? "Placement options" : "Setup options"}
              active={options}
              onPress={() => showOptions(!options)}
            >
              <Ellipsis />
            </Tool>
          ) : (
            <Tool
              label={added ? "Keep original and exit" : "Exit setup"}
              disabled={busy}
              onPress={() => finish(undefined)}
            >
              <X />
            </Tool>
          )}
        </PanelHeading>
        <div className="panelScroll" data-step={step}>
          {!adjusting && !confirming && !unavailable && !matched && (
            <Progress
              aria-label="Garment setup"
              value={[33, 66, 100][step]}
              maxValue={100}
            />
          )}
          {options && showMenu && (
            <div className="section">
              {key !== null && !accessory && !adjusting && !inspecting && (
                <Clearance ease={ease} allow={allow} />
              )}
              <Button
                size="sm"
                isDisabled={busy}
                variant="secondary"
                onPress={() => finish(undefined)}
              >
                {added ? "Keep original and exit" : "Exit setup"}
              </Button>
            </div>
          )}
          <div className="section setupIntro">
            {step === 2 &&
              !manual &&
              !adjusting &&
              !pending &&
              !error &&
              !hover &&
              placement === identity &&
              points &&
              pattern?.stretched !== undefined && (
                <div className="infoBox caution" role="status">
                  <TriangleAlert />
                  <span>
                    Auto fit stretched {pattern.stretched}% of sampled edges by
                    more than {stretchLimit}× the typical scale. Check the seams
                    or try Self-position.
                  </span>
                </div>
              )}
            {!adjusting && (
              <>
                {openings > 0 && scanKey && (
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={!ready}
                    onPress={() => reviewMesh("open")}
                  >
                    <TriangleAlert />
                    Review blocked openings
                  </Button>
                )}
                {step < 2 && splitAxis !== undefined && (
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={busy || materials.invalid !== undefined}
                    onPress={async () => {
                      if (materials.dirty && !(await run(materials.command())))
                        return;
                      reviewMesh("split");
                    }}
                  >
                    Separate items
                  </Button>
                )}
                {step === 0 && canChooseParts && (
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={busy || materials.invalid !== undefined}
                    onPress={async () => {
                      if (materials.dirty && !(await run(materials.command())))
                        return;
                      reviewMesh("parts");
                    }}
                  >
                    <Box />
                    Choose parts by material
                  </Button>
                )}
                {!posePanel &&
                  !missingBody &&
                  step === 2 &&
                  !!joint &&
                  manual && (
                    <p>
                      Check the position from each side. The whole accessory
                      will follow one joint without reshaping.
                    </p>
                  )}
              </>
            )}
          </div>
          {step === 0 ? (
            <>
              <div className="section">
                <div className="dialogItem row">
                  <span className="tileIcon">
                    <Box />
                  </span>
                  <span className="grow">
                    <strong>{item.name}</strong>
                    <small>
                      {item.faces.toLocaleString("en")} triangles ·{" "}
                      {item.materials.length}{" "}
                      {item.materials.length === 1 ? "slot" : "slots"}
                    </small>
                  </span>
                </div>
                {item.warnings.map((x) => (
                  <p key={x}>{x}</p>
                ))}
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => view.frame(item.id, 0)}
                >
                  <ScanLine />
                  Frame mesh
                </Button>
              </div>
              <hr />
              <div className="section">
                <div className="row between">
                  <h3>Materials</h3>
                  <small>
                    {item.materials.length}{" "}
                    {item.materials.length === 1 ? "slot" : "slots"}
                  </small>
                </div>
                <MaterialEditor review edit={materials} disabled={busy} />
              </div>
            </>
          ) : chooseCharacter ? (
            step === 1 ? (
              <div className="section missingTarget">
                <div
                  className="fitEase fitMethod"
                  role="group"
                  aria-label="Placement method"
                >
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-pressed={false}
                    isDisabled
                  >
                    Auto fit
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-pressed={true}
                    onPress={() => void next()}
                  >
                    Self-position
                  </Button>
                </div>
                <div className="infoBox caution">
                  <TriangleAlert />
                  Choose a body to enable automatic fitting and weight transfer.
                </div>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={busy}
                  onPress={chooseCharacter}
                >
                  <UserRound />
                  Choose a character
                </Button>
                <h3>Manual setup</h3>
                <p>
                  Place the garment and save its position until you are ready to
                  fit.
                </p>
              </div>
            ) : (
              placementControls
            )
          ) : matching && arms ? (
            <div className="section poseControls fitReview">
              {method}
              <Option
                label="Mirror X"
                checked={mirrorArms}
                change={setMirrorArms}
              />
              {["Elbows", "Wrists"].map((name, i) => (
                <div key={name} className="panelAction">
                  <span className="tileIcon">
                    <Move />
                  </span>
                  <div className="grow">
                    <strong>{name}</strong>
                    <small>Drag {i ? "teal" : "orange"} handles</small>
                  </div>
                  {pose.some((q, index) => index % 2 === i && q[3] !== 1) && (
                    <Check />
                  )}
                </div>
              ))}
              <p>
                Orbit to adjust depth. Align the arms with the sleeves, then
                move the garment into place.
              </p>
              <div className="row equal poseActions">
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => setPose(neutralArms())}
                >
                  Reset
                </Button>
                <Button size="sm" variant="secondary" onPress={cancelPose}>
                  Cancel pose
                </Button>
              </div>
              <div className="row equal">
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => setPose(presetArms(arms, 0))}
                >
                  T-pose
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => setPose(presetArms(arms, 45))}
                >
                  A-pose
                </Button>
              </div>
            </div>
          ) : matched ? (
            placementControls
          ) : step === 1 ? (
            <>
              <div className="section">
                {method}
                {error && (
                  <p role="alert">
                    {error} Try Self-position to keep the original shape.
                  </p>
                )}
                {manual && (
                  <small>
                    {armControls && style?.cut === "sleeves"
                      ? "Place the garment, then match the arms to the sleeves before fitting."
                      : "Move the original mesh or start with a suggested position. Preview the fit or save just the placement."}
                  </small>
                )}
                {manual && (
                  <label className="attachMode">
                    Garment type
                    <select
                      value={kind}
                      onChange={(e) => chooseKind(e.target.value)}
                    >
                      {Object.keys(presets).map((name) => (
                        <option key={name}>{name}</option>
                      ))}
                    </select>
                  </label>
                )}
                {manual && !hasPreset && (
                  <small>
                    {custom
                      ? "Choose an attachment joint with a bind position to enable Auto fit."
                      : "This area combination needs Self-position. Auto fit restores the default areas."}
                  </small>
                )}
                {(manual || custom) && joints.length > 0 && (
                  <label className="attachMode">
                    {custom ? "Attach to" : "Movement after fitting"}
                    <select
                      value={joint}
                      onChange={(e) => {
                        resetPose();
                        chooseAnchor(e.target.value);
                        if (!e.target.value) preferManual(true);
                      }}
                    >
                      <option value="">Fit to body · skin weights</option>
                      <optgroup label="Rigid attachment">
                        {joints.map(([id, name]) => (
                          <option key={id} value={id}>
                            {name} · {id}
                          </option>
                        ))}
                      </optgroup>
                    </select>
                  </label>
                )}
                {manual && (
                  <div className="row equal">
                    <Button
                      size="sm"
                      variant="secondary"
                      isDisabled={busy || !selection.size}
                      onPress={() =>
                        change(
                          view.placementFor(
                            item.id,
                            selection,
                            keep,
                            kind,
                            initial,
                            joint,
                            positions,
                          ),
                        )
                      }
                    >
                      <ScanLine />
                      {joint && positions?.[joint]
                        ? "Place at joint"
                        : "Place on area"}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onPress={() => view.frame(item.id, 0)}
                    >
                      Frame mesh
                    </Button>
                  </div>
                )}
                {manual && armControls}
              </div>
              {manual && placementControls}
              <div className="section">
                {manual && (
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={busy || !validPlacement(placement)}
                    onPress={savePlacement}
                  >
                    <Pin />
                    Save placement
                  </Button>
                )}
                {targeting ? (
                  <div className="areaSummary">
                    {areaMap}
                    <div className="areaTarget">
                      <Button
                        variant="ghost"
                        size="sm"
                        aria-label="Change garment type"
                        onPress={() => {
                          showAreas(false);
                          showOptions(false);
                        }}
                      >
                        <CutIcon name={kind} />
                        {kind}
                      </Button>
                      <small>
                        {zones
                          .filter((_, index) =>
                            keysFor(index).some((id) => selection.has(id)),
                          )
                          .map(([name]) => name)
                          .join("  ·  ")}
                      </small>
                      <hr />
                      <small>
                        <CircleDot />
                        Selected
                      </small>
                      <small>
                        <CircleDashed />
                        Available
                      </small>
                    </div>
                  </div>
                ) : (
                  <div className="areaGrid">
                    {manual ? (
                      <details className="areaPicker">
                        <summary>
                          Body areas · {selection.size} selected
                        </summary>
                        {areaMap}
                      </details>
                    ) : (
                      <div
                        className="areaChoices"
                        role="group"
                        aria-label="Garment type"
                      >
                        {Object.keys(presets).map((name) => (
                          <Button
                            size="sm"
                            key={name}
                            variant="secondary"
                            aria-pressed={kind === name}
                            onPress={() => {
                              if (kind !== name) chooseKind(name);
                            }}
                          >
                            <CutIcon name={name} />
                            {name}
                          </Button>
                        ))}
                      </div>
                    )}
                    {choosing && !custom && (
                      <Button
                        className="customizeFit"
                        variant="secondary"
                        size="sm"
                        onPress={() => showAreas(true)}
                      >
                        <PersonStanding />
                        Body areas & options
                      </Button>
                    )}
                  </div>
                )}
                {choosing && (
                  <small className="areaHelp">
                    {custom
                      ? "Check the size and position before attaching. The accessory moves with the selected joint."
                      : "Auto fit sizes and shapes the garment for this body. You can adjust the result before wearing."}
                  </small>
                )}
                {!manual && options && armControls}

                {(shoe || gloves) && (
                  <LimbPlacement
                    shoe={shoe}
                    pairPossible={item.pairPossible}
                    manual={manual}
                    side={side}
                    duplicate={duplicate}
                    mirror={mirrorShoe}
                    change={(s) => {
                      chooseAnchor(undefined);
                      foot(s);
                      select(selectionFor(kind, s));
                    }}
                  />
                )}
                {targeting && mount && (
                  <RigidMount
                    kind={kind}
                    joint={mount.joint}
                    joints={mountJoints}
                    change={setMountJoint}
                    correct={mount.correct}
                    toggle={setCorrectMount}
                    keep={keep}
                  />
                )}
                {targeting && kind === "Tie" && (
                  <>
                    <Option
                      checked={underCollar}
                      label="Under shirt collar"
                      change={tuck}
                    />
                    <small className="areaHelp">
                      Keep the tie above the shirt. Reduce pressure on the neck
                      band and let the blade follow the front.
                    </small>
                  </>
                )}
                {targeting && kind === "Dress" && (
                  <DressLength
                    selection={selection}
                    select={select}
                    manual={() => preferManual(true)}
                  />
                )}
                {targeting && cut?.cut === "legs" && cut.high <= 0.62 && (
                  <Option
                    checked={matchRise}
                    label="Preserve trouser rise"
                    change={setMatchRise}
                  />
                )}
                {targeting && kind === "Shirt" && cut?.cut === "sleeves" && (
                  <Option
                    label="Straighten front"
                    checked={showStraighten}
                    change={toggleStraighten}
                  />
                )}
                {!choosing &&
                  !shoe &&
                  !accessory &&
                  (manual ||
                    options ||
                    !["Skirt", "Pants", "Dress"].includes(kind)) && (
                    <Option
                      checked={mirror}
                      label="Mirror selection"
                      change={reflect}
                    />
                  )}
                {targeting &&
                  (cut || accessory) &&
                  (advanced || kind === "Pants") && (
                    <>
                      {kind !== "Pants" && kind !== "Vest" && (
                        <h3 className="directionTitle">Garment direction</h3>
                      )}
                      <Direction turns={turns} setTurns={setTurns} />
                    </>
                  )}
                {targeting &&
                  kind === "Pants" &&
                  cut?.cut === "legs" &&
                  cut.high <= 0.62 && (
                    <small className="areaHelp">
                      {matchRise
                        ? "Keep back pockets and labels in proportion. The waistband may move slightly."
                        : "The waistband follows the selected area."}
                    </small>
                  )}
                {targeting && kind === "Shirt" && cut?.cut === "sleeves" && (
                  <small className="areaHelp">
                    Keep the sleeves in place while aligning the placket.
                  </small>
                )}
                {targeting &&
                  options &&
                  cut?.cut === "sleeves" &&
                  (kind !== "Shirt" || showStraighten) && (
                    <>
                      <Range
                        label={"Straighten front · " + straighten + "°"}
                        value={straighten}
                        change={align}
                        min={-10}
                        max={10}
                        step={0.25}
                      />
                      <small>
                        Align the button line without turning the sleeves.
                      </small>
                    </>
                  )}
                {!choosing && (manual || advanced) && (
                  <Option
                    checked={keep}
                    label={
                      manual
                        ? "Keep source size when placing"
                        : "Keep source size"
                    }
                    change={(v) => {
                      if (v && !manual && !accessory) {
                        manualOptions[1]((prev) => ({ ...prev, keep: true }));
                        preferManual(true);
                      } else configure({ ...preferences, keep: v });
                    }}
                  />
                )}
                {targeting && kind === "Skirt" && (
                  <small className="areaHelp">
                    Check the waistband and hem in motion.
                  </small>
                )}
                {!selection.size && <p>Select at least one body area.</p>}
                {targeting && options && cut && (
                  <p>
                    {cut.cut === "sleeves"
                      ? "Shoulders, elbows and cuffs follow the reference pose."
                      : cut.cut === "outfit"
                        ? "Follow the shoulders and preserve the lower outfit. Select the lowest area covered by the hem."
                        : cut.cut === "legs"
                          ? style?.matchRise
                            ? "The waistband can move up to keep the seat and pockets in proportion."
                            : "Each leg follows its own thigh and calf. The waistband follows the selected area."
                          : cut.cut === "skirt"
                            ? "The waistband follows the hips. The hem stays loose."
                            : "Follows chest and waist. Select Jacket for long sleeves."}
                  </p>
                )}
              </div>
            </>
          ) : (
            <>
              {inspecting ? (
                <div className="section poseControls fitReview">
                  {reviewing && (
                    <>
                      <h3>Body contact</h3>
                      <label className="poseMethod">
                        <Bone />
                        <select
                          aria-label="Body contact"
                          value={correct ? "fit" : "exact"}
                          onChange={(e) =>
                            correctContact(e.target.value === "fit")
                          }
                        >
                          <option value="fit">
                            Correct body clipping and transfer
                          </option>
                          <option value="exact">Transfer weights only</option>
                        </select>
                        <ChevronDown />
                      </label>
                      {!correct && (
                        <p>
                          Keep your placement and transfer weights without
                          pushing fabric away from the body.
                          {posed
                            ? " Sleeves still return to the reference pose."
                            : ""}
                        </p>
                      )}
                    </>
                  )}
                  {confirming && (
                    <div className="row previewStatus">
                      <Badge tone="info">Preview</Badge>
                      <small>Not applied</small>
                    </div>
                  )}
                  {(confirming || correct) && (
                    <>
                      <div className="row between">
                        <h3>Fabric clearance</h3>
                        <small>{ease} mm</small>
                      </div>
                      <Clearance ease={ease} allow={allow} />
                      <p>
                        Fitted aims for 3 mm, Regular for 8 mm and Relaxed for
                        16 mm. Seams and hems may sit farther away.
                      </p>
                    </>
                  )}
                  {confirming && cut?.cut === "sleeves" && (
                    <>
                      <Option
                        label="Straighten front"
                        checked={showStraighten || straighten !== 0}
                        change={toggleStraighten}
                      />
                      {(showStraighten || straighten !== 0) && (
                        <Range
                          label={"Straighten front · " + straighten + "°"}
                          value={straighten}
                          change={align}
                          min={-10}
                          max={10}
                          step={0.25}
                        />
                      )}
                    </>
                  )}
                  {confirming && (
                    <Option
                      label="Correct body clipping"
                      checked={correct}
                      change={correctContact}
                    />
                  )}
                  <div className="weightSearch">
                    <div
                      className="row between"
                      title={
                        !manual && weightRange === undefined
                          ? `Starts at ${distance} mm. Only panels without a body sample can search up to 300 mm. Move the slider to set a hard limit.`
                          : "Maximum distance for copying movement from the body. A larger search can reach loose panels but may also pick up nearby limbs."
                      }
                    >
                      <h3>Weight search</h3>
                      {!manual && weightRange !== undefined && (
                        <Button
                          size="sm"
                          variant="ghost"
                          onPress={() => range(undefined)}
                        >
                          Use auto
                        </Button>
                      )}
                      <output>
                        {!manual && weightRange === undefined
                          ? `Auto · ${distance}–300 mm`
                          : `${distance} mm`}
                      </output>
                    </div>
                    <Range
                      label="Weight search (mm)"
                      min={1}
                      max={300}
                      step={1}
                      value={distance}
                      change={range}
                    />
                  </div>
                  {(reviewing || options) && (
                    <div className="infoBox caution">
                      <TriangleAlert />A large distance may attach loose fabric
                      to nearby limbs.
                    </div>
                  )}

                  {error && <p role="alert">{error}</p>}
                  {confirming &&
                    status &&
                    status !== "Fit updated" &&
                    status !== "Updating fit…" && (
                      <small role="status">{status}</small>
                    )}
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={busy}
                    onPress={() => {
                      showOptions(false);
                      if (confirming) confirmFit(false);
                      else go(1);
                    }}
                  >
                    <Move3D />
                    Edit placement
                  </Button>
                  {(confirming || (!posed && options)) && (
                    <Button
                      size="sm"
                      variant="ghost"
                      isDisabled={busy || !ready}
                      onPress={() =>
                        confirming ? void next(true) : savePlacement()
                      }
                    >
                      <Pin />
                      Keep placement only
                    </Button>
                  )}
                  {checkKey && (
                    <FitCheck key={checkKey} request={checkKey} view={view} />
                  )}
                </div>
              ) : joint && manual ? (
                <div className="section">
                  <h3>Rigid · {joint}</h3>
                  <Button size="sm" variant="secondary" onPress={() => go(1)}>
                    <Move3D />
                    Edit placement
                  </Button>
                </div>
              ) : (
                placementControls
              )}
              {!adjusting && !inspecting && !autoReview && (
                <div className="section">
                  <h3>
                    <Shirt />
                    {kind}
                  </h3>
                  <p>
                    {joint
                      ? "Attach & wear keeps the shape and follows " +
                        joint +
                        ". Check clearance before attaching."
                      : accessory
                        ? gloves
                          ? side === "pair"
                            ? "Auto fit follows individual fingers when it can identify both gloves. Otherwise each glove moves with its hand. Check the thumbs in motion."
                            : "The glove follows the " +
                              side +
                              " hand. Check the thumb and cuff in motion."
                          : shoe
                            ? side === "pair"
                              ? "Both shoes stay on one layer. Each follows its own foot."
                              : duplicate
                                ? "Fit both feet as separate layers. Adjust the second shoe independently after fitting."
                                : "This shoe will follow the " + side + " foot."
                            : kind === "Backpack"
                              ? "Check both shoulder straps and the back panel. Self-position keeps the original strap shape."
                              : kind === "Glasses"
                                ? "Check the nose bridge and temples from the side. The frame moves with the head."
                                : kind === "Hat"
                                  ? "The crown and brim move together with the head."
                                  : kind === "Belt"
                                    ? "Check the buckle and clearance around the waist."
                                    : kind === "Hood"
                                      ? "Check the face opening and the shoulders when turning the head."
                                      : "The tie follows the spine and neck. Use Fabric to loosen the tip if needed."
                        : kind === "Dress"
                          ? "The bodice follows the torso. The skirt follows the hips and legs, keeping the hem free."
                          : "Check the alignment first. Fitting adjusts the surface and adds animation weights."}
                  </p>
                  {manual && !posed && (
                    <Button
                      size="sm"
                      variant="secondary"
                      isDisabled={busy || !validPlacement(placement)}
                      onPress={savePlacement}
                    >
                      Keep placement only
                    </Button>
                  )}
                </div>
              )}
            </>
          )}
        </div>
        {!busy && (pending || status === "Updating fit…") && (
          <FitFeedback
            label={
              pending
                ? points && pattern?.ease !== ease && !accessory
                  ? "Fitting to " + ease + " mm clearance…"
                  : adjusting || manual
                    ? "Checking the fit…"
                    : "Fitting " + kind.toLowerCase() + "…"
                : "Checking the new position…"
            }
          />
        )}
        <div className="panelFooter setupFooter">
          {adjusting ? (
            <>
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy}
                onPress={() => finish(undefined)}
              >
                Cancel
              </Button>

              <Button size="sm" isDisabled={!ready} onPress={() => void next()}>
                Apply move
              </Button>
            </>
          ) : (
            <>
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy}
                onPress={() => {
                  showOptions(false);
                  if (matching) {
                    cancelPose();
                    return;
                  }
                  if (matched) {
                    editPose(pose);
                    return;
                  }
                  if (inspecting) {
                    finish(undefined);
                    return;
                  }
                  if (targeting) {
                    showAreas(false);
                    return;
                  }
                  if (step) go(step - 1);
                  else
                    finish(added ? { type: "remove", id: item.id } : undefined);
                }}
              >
                {posePanel
                  ? "Body area"
                  : inspecting
                    ? "Cancel"
                    : reviewing
                      ? "Back to placement"
                      : targeting
                        ? "Garment type"
                        : step
                          ? step === 1
                            ? "Review mesh"
                            : areaStep
                              ? "Body area"
                              : "Garment type"
                          : "Cancel import"}
              </Button>
              <Button
                size="sm"
                isDisabled={
                  busy ||
                  (step === 0 && materials.invalid !== undefined) ||
                  (!ready && step > 0)
                }
                onPress={() => void next()}
              >
                {
                  [
                    "Choose area",
                    matching
                      ? "Move garment"
                      : missingBody
                        ? "Position garment"
                        : joint && manual
                          ? "Review attachment"
                          : manual
                            ? "Preview fit"
                            : "Position & fit",
                    missingBody
                      ? "Save placement"
                      : joint
                        ? "Attach & wear"
                        : autoReview && !confirming
                          ? "Preview fit"
                          : "Fit & wear",
                  ][step]
                }
              </Button>
            </>
          )}
        </div>
      </aside>
    </>
  );
}
