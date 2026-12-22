import { PanelHeading } from "./panels";
import { Progress } from "@assdrip/ui";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  neutralArms,
  presetArms,
  type ArmPose,
  type ArmRig,
} from "./bind-pose";
import { shortcut } from "./session";
import { MaterialEditor, useMaterials } from "./material-editor";
import { Button, Checkbox, Tooltip, Spinner } from "@assdrip/ui";
import {
  Move3D,
  Rotate3D,
  Scaling,
  RotateCcw,
  Undo2,
  Redo2,
  Check,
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
  ChevronUp,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { Decimal, Tool, Range } from "./controls";
import { validPlacement, type Mode } from "./placement";
import type { Piece, Placement, Action } from "./api";
import type { Viewport } from "./viewport";
import {
  presets,
  selectionFor,
  switchZone,
  keysFor,
  zones,
  dressHem,
  defaultAnchor,
  patternFor,
  identity,
} from "./zones";

const anchors = [
  "head",
  "neck_01",
  "spine_05",
  "spine_03",
  "pelvis",
  "hand_l",
  "hand_r",
  "foot_l",
  "foot_r",
];
const steps = ["Review mesh", "Body area", "Position & fit"];
function Option({
  checked,
  label,
  change,
}: {
  checked: boolean;
  label: string;
  change: (v: boolean) => void;
}) {
  return (
    <Checkbox isSelected={checked} onChange={change} aria-label={label}>
      <span>{label}</span>
    </Checkbox>
  );
}

function Clearance({
  ease,
  allow,
}: {
  ease: number;
  allow: (v: number) => void;
}) {
  return (
    <div className="fitEase" aria-label="Fabric clearance" role="group">
      {(
        [
          [3, "Fitted"],
          [8, "Regular"],
          [16, "Relaxed"],
        ] as const
      ).map(([v, label]) => (
        <Tooltip
          key={v}
          delay={250}
          content={
            <>
              Aim for {v} mm of space from the body. Seams, folds and the hem
              can sit farther away.
            </>
          }
        >
          <Button
            size="sm"
            aria-pressed={ease === v}
            onPress={() => allow(v)}
            variant="ghost"
          >
            {label}
          </Button>
        </Tooltip>
      ))}
    </div>
  );
}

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
  Boots:
    "M5 3H13L12 12 15 15 20 17Q22 18 21 21H4L5 15Z M4 18H20 M9 8H13 M9 11H12",
  Shoes:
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

type Props = {
  run: (a: Action) => Promise<boolean | undefined>;
  item: Piece;
  pieces: Piece[];
  view: Viewport;
  busy: boolean;
  added: boolean;
  arms?: ArmRig | null;
  bones: string[];
  clipName?: string;
  chooseCharacter?: () => void;
  finish: (a?: Action) => void;
};
export function Fitting({
  item,
  pieces,
  view,
  busy,
  added,
  bones,
  arms,
  clipName,
  chooseCharacter,
  finish,
  run,
}: Props) {
  const materials = useMaterials(item, view);
  const adjusting = item.fit;
  const [protect, setProtect] = useState(true);
  const [step, go] = useState(adjusting ? 2 : added ? 0 : 1);
  const [hint] = useState(() => view.setupHint(item));
  const [kind, pick] = useState(hint.kind);
  const splitAxis =
    item.canSeparate && !item.weighted && !item.frozen ? hint.split : undefined;
  const [selection, select] = useState(() => selectionFor(kind, hint.side));
  const [anchor, chooseAnchor] = useState<string>();
  const [mirror, reflect] = useState(true),
    [keep, preserve] = useState(false);
  const [mode, choose] = useState<Mode>("translate"),
    [exact, precision] = useState(true);
  const [weightRange, range] = useState<number>();
  const [advanced, expand] = useState(false);
  const initial = adjusting ? identity : item.placement;
  const [placement, set] = useState(initial);
  const [ease, allow] = useState(3);
  const [matchRise, setMatchRise] = useState(true);
  const [areaStep, showAreas] = useState(false);
  const [options, showOptions] = useState(false);
  const [turns, setTurns] = useState(0);
  const [straighten, align] = useState(0);
  const [side, foot] = useState<"left" | "right" | "pair">(hint.side);
  const [duplicate, mirrorShoe] = useState(false);
  const [underCollar, tuck] = useState(true);
  const shoe = kind === "Shoes" || kind === "Boots";
  const gloves = kind === "Gloves";
  const attach =
    kind === "Backpack"
      ? "backpack"
      : kind === "Glasses"
        ? "glasses"
        : gloves && side === "pair"
          ? "gloves"
          : shoe
            ? side
            : kind === "Hat"
              ? "hat"
              : kind === "Tie"
                ? "tie"
                : null;
  const [positionFirst, preferManual] = useState(
    () =>
      !adjusting &&
      (item.placement.scale !== 1 ||
        item.placement.degrees.some(Boolean) ||
        item.placement.translation_mm.some(Boolean) ||
        item.placement.factors?.some((f) => f !== 1) === true),
  );
  const style = adjusting
    ? null
    : patternFor(selection, kind, false, matchRise, turns);
  const skirtHem = adjusting ? null : dressHem(selection, kind, false);
  const hasPreset = !!attach || !!style || skirtHem !== null;
  const missingBody = !!chooseCharacter;
  const manual = !adjusting && (missingBody || positionFirst || !hasPreset);
  const choosing = step === 1 && !manual && !areaStep;
  const targeting = step === 1 && !manual && areaStep;
  const suggestedJoint = defaultAnchor(kind, selection);
  const joint = manual
    ? (anchor ?? (bones.includes(suggestedJoint) ? suggestedJoint : ""))
    : "";
  const reviewing = !missingBody && manual && step === 2;
  const [correct, correctContact] = useState(true);
  const [pose, setPose] = useState<ArmPose>(neutralArms);
  const [poseStart, editPose] = useState<ArmPose>();
  const [mirrorArms, setMirrorArms] = useState(true);
  const matching = !!poseStart && step === 1 && manual && !joint;
  const posed = manual && !joint && pose.some((q) => q[3] !== 1);
  function resetPose() {
    editPose(undefined);
    setPose(neutralArms());
  }
  const editing = manual && !missingBody ? step === 1 && !matching : step === 2;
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
    points: Float32Array;
  }>();
  const [failed, fail] = useState<{ key: string; error: string }>();
  const hem = manual ? null : skirtHem;
  const cut = manual
    ? {
        cut: correct ? "placed" : "exact",
        low: 0,
        high: 0.9,
        cuff: 0.58,
        pose: posed ? pose : undefined,
        sleeveWeights: style?.cut === "sleeves",
      }
    : style?.cut === "sleeves"
      ? { ...style, straighten }
      : style;
  const shape = JSON.stringify({
    revision: item.revision,
    hem,
    pattern: cut,
    accessory,
    placement: manual ? placement : undefined,
  });
  const key = manual
    ? reviewing && !joint
      ? JSON.stringify({
          revision: item.revision,
          hem,
          pattern: cut,
          ease,
          placement,
        })
      : null
    : adjusting || accessory
      ? shape
      : hem === null && !cut
        ? null
        : JSON.stringify({ revision: item.revision, hem, pattern: cut, ease });
  const isolated = step === 0;
  const memo = useRef(new Map<string, Float32Array>());
  const base = useRef(initial);
  const stack = useRef<Placement[]>([]),
    undo = useRef<Placement[]>([]);
  const tool = useRef<ReturnType<Viewport["manipulate"]>>(undefined);
  const prev = useRef(initial);
  // A clearance change keeps the same coordinate system. Continue showing
  // the last compatible registration while the replacement is being solved.
  const points =
    key !== null && pattern?.shape === shape ? pattern.points : undefined;
  const error = key !== null && failed?.key === key ? failed.error : undefined;
  const session = useRef<string>(undefined);
  const scope = manual
    ? JSON.stringify(["manual", item.revision, kind, keep, ...selection])
    : adjusting || points
      ? shape
      : JSON.stringify([item.revision, keep, ...selection]);
  useLayoutEffect(() => {
    if (
      !manual &&
      !accessory &&
      contact &&
      step === 2 &&
      automatic &&
      !busy &&
      (points || adjusting)
    )
      return view.liveContact(item.id);
  }, [
    manual,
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
    (adjusting ? placement !== identity : !!selection.size) &&
    !pending &&
    !error &&
    !busy &&
    validPlacement(placement);
  const [hover, read] = useState<Placement>();
  function change(p: Placement) {
    if (
      p.scale === 1 &&
      (p.factors ?? []).every((n) => n === 1) &&
      p.degrees.every((n) => n === 0) &&
      p.translation_mm.every((n) => n === 0)
    )
      p = identity;
    if (JSON.stringify(prev.current) !== JSON.stringify(p)) {
      stack.current.push(prev.current);
      if (stack.current.length > 128) stack.current.shift();
      undo.current = [];
    }
    prev.current = p;
    read(undefined);
    set(p);
  }
  function history(redo: boolean) {
    const from = redo ? undo : stack,
      to = redo ? stack : undo;
    const p = from.current.pop();
    if (!p) return;
    to.current.push(prev.current);
    prev.current = p;
    read(undefined);
    set(p);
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
      cut?.cut === "sleeves" || manual ? undefined : memo.current.get(key);
    let current = true,
      frame = 0;
    function accept(points: Float32Array) {
      if (!current || !key) return;
      if (tool.current?.dragging()) {
        frame = requestAnimationFrame(() => accept(points));
        return;
      }
      received({ key, shape, points });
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
            if (!manual && cut?.cut !== "sleeves")
              memo.current.set(key, points);
            accept(points);
          },
          (e) => {
            if (current) fail({ key, error: String(e) });
          },
        ),
      adjusting ? 0 : 60,
    );
    return () => {
      current = false;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, [key, shape, item.id, item.revision, adjusting]);
  useLayoutEffect(() => {
    if (isolated) return;
    const restore = points ? view.pattern(item.id, points) : undefined;
    if (session.current === scope) return restore;
    const resume =
      manual && session.current === undefined && positionFirst && !added;
    session.current = scope;
    const p =
      missingBody || resume
        ? initial
        : adjusting || points
          ? identity
          : view.placementFor(
              item.id,
              selection,
              manual && keep,
              kind,
              initial,
            );
    stack.current = [];
    undo.current = [];
    base.current = prev.current = p;
    set(p);
    read(undefined);
    return restore;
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
        reviewing && points ? identity : prev.current,
      );
    }
    const handles = view.manipulate(
      item,
      mode,
      exact ? read : () => {},
      change,
      points ? identity : initial,
    );
    handles?.update(prev.current);
    tool.current = handles;
    return () => {
      tool.current = undefined;
      handles?.dispose();
    };
  }, [view, item, mode, step, editing, exact, busy, points, selection, keep]);
  useLayoutEffect(() => {
    tool.current?.update(placement);
  }, [placement]);
  useEffect(() => {
    report("");
    if (manual || !key || !points || busy || isolated || pending || error)
      return;
    if (accessory || !automatic || placement === identity) {
      view.refitted(item.id, points, identity);
      return;
    }
    if (!validPlacement(placement)) return;
    const p = placement;
    let active = true,
      frame = 0;
    const current = () => active && p === prev.current;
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
          "input,textarea,[contenteditable=true]",
        )
      )
        return;
      if (e.ctrlKey) {
        if (shortcut(e, "z")) {
          e.preventDefault();
          history(e.shiftKey);
        }
        return;
      }
      if (shortcut(e, "w")) choose("translate");
      if (shortcut(e, "e")) choose("rotate");
      if (shortcut(e, "r")) choose("scale");
      if (e.key === "Escape") change(base.current);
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
      automatic &&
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
      else view.setupSpacing(item.id, accessory);
    }, 75);
    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, [
    manual,
    reviewing,
    isolated,
    busy,
    error,
    pending,
    placement,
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
    (gloves || shoe) &&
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
      (reviewing && correct) ||
      (cut?.cut === "sleeves" &&
        (placement === identity || status === "Fit updated")))
      ? JSON.stringify({
          id: item.id,
          revision: item.revision,
          ...(scanAccessory
            ? { accessory }
            : { placement, pattern: cut, ease }),
        })
      : null;
  const [blocked, found] = useState<{ key: string; count: number }>();
  useEffect(() => {
    if (!scanKey) return;
    let active = true;
    const timer = setTimeout(() => {
      void invoke<number>(
        scanAccessory ? "blocked_accessory" : "blocked_openings",
        { request: JSON.parse(scanKey) },
      )
        .then((count) => {
          if (active) found({ key: scanKey, count });
        })
        .catch(() => {
          if (active) found(undefined);
        });
    }, 180);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [scanKey, scanAccessory]);
  const openings = scanKey && blocked?.key === scanKey ? blocked.count : 0;
  const areaMap = (
    <Areas
      selectable={(id) => (shoe ? Math.abs(id) >= 10 : !accessory)}
      selection={selection}
      onToggle={(id) => {
        resetPose();
        chooseAnchor(undefined);
        if (shoe) {
          if (Math.abs(id) >= 10) {
            const footSide = id > 0 ? "left" : "right";
            foot(footSide);
            select(selectionFor(kind, footSide));
          }
        } else if (!accessory) select(switchZone(selection, id, mirror));
      }}
    />
  );
  const shown = hover ?? placement;
  async function next() {
    showOptions(false);
    if (choosing) {
      showAreas(true);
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
      finish({ type: "place", id: item.id, placement });
      return;
    }
    if (joint) {
      finish({
        type: "attachRigid",
        id: item.id,
        revision: item.revision,
        joint,
        placement,
      });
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
        protect: !!clipName && protect,
        id: item.id,
        revision: item.revision,
        placement,
      });
      return;
    }
    finish({
      type: "tailor",
      id: item.id,
      revision: item.revision,
      placement,
      hem,
      pattern: cut,
      ease: key === null ? null : ease,
      dress: !manual && kind === "Dress",
      distance,
    });
  }
  const placementControls = (
    <div className="section">
      <div className="placeModes">
        {(
          [
            ["translate", "Translate", "W", Move3D],
            ["rotate", "Rotate", "E", Rotate3D],
            ["scale", "Scale", "R", Scaling],
          ] as const
        ).map(([m, title, key, Icon]) => (
          <Tooltip
            key={m}
            delay={300}
            content={
              <>
                {title} · {key}
              </>
            }
          >
            <Button
              size="sm"
              aria-pressed={mode === m}
              variant={mode === m ? "primary" : "secondary"}
              onPress={() => choose(m)}
            >
              <Icon />
              {title}
            </Button>
          </Tooltip>
        ))}
      </div>
      <p>
        {mode === "translate"
          ? "Drag the garment to move it freely, or an arrow for one axis. Shift snaps to 10 mm."
          : mode === "rotate"
            ? "E · Drag a ring. Hold Shift for 15° steps."
            : "R · Drag the centre to resize evenly, or a box for one axis."}
      </p>
      {exact && (
        <>
          {(["translation_mm", "degrees", "factors"] as const).map((field) => (
            <div key={field}>
              <small>
                {field === "degrees"
                  ? "Rotation (°)"
                  : field === "factors"
                    ? "Axis scale"
                    : "Position (mm)"}
              </small>
              <div className="axes">
                {["X", "Y", "Z"].map((axis, i) => (
                  <label
                    key={axis}
                    aria-label={field + " " + axis}
                    className="py-field axis"
                  >
                    <span>{axis}</span>
                    <Decimal
                      scale={field === "factors"}
                      value={shown[field]?.[i] ?? 1}
                      change={(v) => {
                        const p = structuredClone(placement);
                        (p[field] ??= [1, 1, 1])[i] = v;
                        change(p);
                      }}
                    />
                  </label>
                ))}
              </div>
            </div>
          ))}
          <div className="row between">
            <small>Uniform scale</small>
            <label className="py-field mini" aria-label="Scale">
              <Decimal
                scale
                value={shown.scale}
                change={(scale) => change({ ...placement, scale })}
              />
            </label>
          </div>
        </>
      )}
      {!accessory && (points || adjusting) && (
        <div className="autoFit">
          {!adjusting && (
            <>
              <div className="row between">
                <span>Body clearance</span>
                <small>{ease} mm</small>
              </div>
              <Clearance ease={ease} allow={allow} />
            </>
          )}
          <Option
            label="Follow body while moving"
            checked={automatic}
            change={setAutomatic}
          />
          <small role={error ? "alert" : "status"}>
            {error
              ? error
              : pending
                ? adjusting
                  ? "Preparing surface…"
                  : "Updating clearance… Your placement is kept."
                : automatic
                  ? status ||
                    (contact
                      ? "Small moves follow the surface. Release to refine."
                      : contact === false
                        ? "Live surface unavailable. Release to refit."
                        : "Preparing live surface…")
                  : adjusting
                    ? "Preview only. Apply move will fit the surface."
                    : "Preview placement only until Fit & wear."}
          </small>
          {adjusting && clipName && (
            <>
              <Option
                label="Check poses on Apply"
                checked={protect}
                change={setProtect}
              />
              <small>
                {protect
                  ? `Uses poses from ${clipName} to adjust the resting shape. Fabric stays as painted.`
                  : "Only the reference pose will be checked."}
              </small>
            </>
          )}
        </div>
      )}
      <div className="row between">
        <Button
          size="sm"
          variant="secondary"
          onPress={() => change(base.current)}
        >
          <RotateCcw />
          Reset
        </Button>
        <div className="row gap">
          <Tool
            label="Undo placement (Ctrl+Z)"
            disabled={!stack.current.length}
            onPress={() => history(false)}
          >
            <Undo2 />
          </Tool>
          <Tool
            label="Redo placement (Ctrl+Shift+Z)"
            disabled={!undo.current.length}
            onPress={() => history(true)}
          >
            <Redo2 />
          </Tool>
        </div>
      </div>
      <Button
        size="sm"
        variant="secondary"
        aria-expanded={exact}
        onPress={() => precision(!exact)}
      >
        {exact ? "Hide values" : "Exact values"}
      </Button>
      {!validPlacement(placement) && (
        <p role="alert">
          Use a scale from 0.00001 to 10,000 and axis factors from 0.01 to 100.
        </p>
      )}
    </div>
  );
  return (
    <>
      <aside className="right fitting dock">
        <PanelHeading
          icon={
            step === 0 ? (
              <FileBox />
            ) : step === 1 && !missingBody ? (
              targeting ? (
                <PersonStanding />
              ) : (
                <Shirt />
              )
            ) : (
              <Move3D />
            )
          }
          title={
            adjusting
              ? "Adjust fit"
              : reviewing
                ? "Review the fit"
                : steps[step]
          }
          subtitle={
            (adjusting ? "" : step + 1 + " / 3    ·    ") +
            (step === 1
              ? missingBody
                ? "Select a character"
                : targeting
                  ? kind
                  : "Select a garment type"
              : step === 0 || adjusting
                ? item.name
                : kind)
          }
        >
          {choosing || targeting || (step === 1 && missingBody) ? (
            <Tool
              label="Setup options"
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
          {!adjusting && (
            <Progress
              aria-label="Garment setup"
              value={[33, 66, 100][step]}
              maxValue={100}
            />
          )}
          {options &&
            (choosing || targeting || (step === 1 && missingBody)) && (
              <div className="section">
                {key !== null && !accessory && (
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
            {adjusting ? (
              <p>
                Slide the fitted garment over the body. Your edits, weights and
                fabric map stay with it.
              </p>
            ) : (
              <>
                {openings > 0 && scanKey && (
                  <div className="armMatch">
                    <h3>Possible blocked openings</h3>
                    <small>
                      {scanAccessory
                        ? "An interior panel blocks the opening."
                        : "Detached panels cross the body."}{" "}
                      An open copy skips {openings.toLocaleString("en")}{" "}
                      triangles and hides the original layer. Check the lining
                      and trim before export.
                    </small>
                    <Button
                      size="sm"
                      variant="secondary"
                      isDisabled={!ready}
                      onPress={() =>
                        finish({
                          type: scanAccessory ? "openAccessory" : "openCopy",
                          request: JSON.parse(scanKey),
                          expected: openings,
                          ...(scanAccessory
                            ? {
                                duplicate: shoe && side !== "pair" && duplicate,
                              }
                            : { distance }),
                        })
                      }
                    >
                      Fit open copy
                    </Button>
                  </div>
                )}
                {step < 2 && splitAxis !== undefined && (
                  <div className="armMatch">
                    <h3>Separate items</h3>
                    <small>
                      Choose one side for a new copy. The original layer will be
                      hidden. You can also keep both and continue.
                    </small>
                    <div className="row">
                      {(splitAxis === 2
                        ? ["Back only", "Front only"]
                        : ["Left only", "Right only"]
                      ).map((label, i) => (
                        <Button
                          key={label}
                          size="sm"
                          isDisabled={busy}
                          variant="secondary"
                          onPress={() =>
                            run({
                              type: "extractItem",
                              id: item.id,
                              revision: item.revision,
                              axis: splitAxis,
                              positive: i === 1,
                            })
                          }
                        >
                          {label}
                        </Button>
                      ))}
                    </div>
                  </div>
                )}
                {!missingBody && (step === 2 || (step === 1 && manual)) && (
                  <p>
                    {step === 1
                      ? "Choose an area for a starting position. Move, rotate or scale the original shape before fitting."
                      : joint
                        ? "Check the position from each side. The whole accessory will follow one joint without reshaping."
                        : reviewing
                          ? "Check the contact before adding animation weights. Back keeps your placement."
                          : "Adjust the garment in the viewport. Fit & wear adds animation weights."}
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
                    onPress={next}
                  >
                    Position first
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
          ) : step === 1 ? (
            <>
              <div className="section">
                <div
                  className="fitEase fitMethod"
                  role="group"
                  aria-label="Placement method"
                >
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-pressed={!manual}
                    isDisabled={!hasPreset}
                    onPress={() => {
                      preserve(false);
                      resetPose();
                      showOptions(false);
                      preferManual(false);
                    }}
                  >
                    Auto fit
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-pressed={manual}
                    onPress={() => {
                      showOptions(false);
                      preferManual(true);
                    }}
                  >
                    Position first
                  </Button>
                </div>
                {error && (
                  <p role="alert">
                    {error} Try Position first to bypass automatic shaping.
                  </p>
                )}
                {manual && !matching && bones.length > 0 && (
                  <label className="attachMode">
                    Movement after fitting
                    <select
                      value={joint}
                      onChange={(e) => {
                        resetPose();
                        chooseAnchor(e.target.value);
                      }}
                    >
                      <option value="">Fit to body · skin weights</option>
                      <optgroup label="Rigid attachment">
                        {bones
                          .filter((b) => anchors.includes(b))
                          .map((b) => (
                            <option key={b} value={b}>
                              Rigid · {b}
                            </option>
                          ))}
                      </optgroup>
                    </select>
                  </label>
                )}
                {!hasPreset && !joint && (
                  <small>
                    Preview fit checks contact where you place the garment.
                  </small>
                )}
              </div>
              {manual && !matching && placementControls}
              <div className="section">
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
                      <details className="rigidChoice">
                        <summary className="row">
                          <Bone />
                          Rigid attachment
                          <ChevronDown />
                        </summary>
                        {bones.some((b) => anchors.includes(b)) ? (
                          bones
                            .filter((b) => anchors.includes(b))
                            .map((b) => (
                              <Button
                                key={b}
                                variant="ghost"
                                size="sm"
                                onPress={() => {
                                  resetPose();
                                  chooseAnchor(b);
                                  preferManual(true);
                                }}
                              >
                                {b}
                              </Button>
                            ))
                        ) : (
                          <small>No attachment bones available.</small>
                        )}
                      </details>
                    )}
                    <div className="areaChoices">
                      {Object.keys(presets).map((name) => (
                        <Button
                          size="sm"
                          key={name}
                          variant="secondary"
                          aria-pressed={kind === name}
                          onPress={() => {
                            setTurns(0);
                            align(0);
                            resetPose();
                            chooseAnchor(undefined);
                            showAreas(false);
                            pick(name);
                            select(selectionFor(name, side));
                          }}
                        >
                          <CutIcon name={name} />
                          {name}
                        </Button>
                      ))}
                    </div>
                  </div>
                )}
                {choosing && (
                  <small className="areaHelp">
                    The category selects an initial set of body areas. Adjust
                    them before placing the garment.
                  </small>
                )}
                {manual && key !== null && !accessory && (
                  <Clearance ease={ease} allow={allow} />
                )}
                {(manual || options) &&
                  arms &&
                  (selection.has(2) ||
                    selection.has(5) ||
                    selection.has(-5) ||
                    posed ||
                    matching) &&
                  !joint &&
                  (matching ? (
                    <div className="armMatch">
                      <div className="row between">
                        <h3>Match arm pose</h3>
                        <Option
                          checked={mirrorArms}
                          label="Mirror X"
                          change={setMirrorArms}
                        />
                      </div>
                      <small>
                        Drag the orange elbows and teal wrists into the sleeves.
                        Orbit to adjust depth.
                      </small>
                      <div className="fitEase">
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
                        <Button
                          size="sm"
                          variant="secondary"
                          onPress={() => setPose(neutralArms())}
                        >
                          Reset
                        </Button>
                      </div>
                      <div className="row between">
                        <Button
                          size="sm"
                          variant="ghost"
                          onPress={() => {
                            setPose(poseStart!);
                            editPose(undefined);
                          }}
                        >
                          Cancel pose
                        </Button>
                        <Button
                          size="sm"
                          variant="secondary"
                          onPress={() => editPose(undefined)}
                        >
                          Move garment
                        </Button>
                      </div>
                      <small>
                        Preview fit returns the arms and sleeves to the original
                        pose.
                      </small>
                    </div>
                  ) : (
                    <div className="row between">
                      <Button
                        size="sm"
                        variant="secondary"
                        onPress={() => {
                          preferManual(true);
                          chooseAnchor("");
                          editPose(pose);
                        }}
                      >
                        <Move3D />
                        {posed ? "Edit arm pose" : "Match arm pose"}
                      </Button>
                      {posed && (
                        <Button size="sm" variant="ghost" onPress={resetPose}>
                          Reset pose
                        </Button>
                      )}
                    </div>
                  ))}
                {!choosing && (shoe || gloves) && (
                  <>
                    <span>{shoe ? "Feet" : "Hands"} in this file</span>
                    <div
                      className="fitEase"
                      role="group"
                      aria-label={shoe ? "Foot placement" : "Hand placement"}
                    >
                      {(["right", "left", "pair"] as const).map((s) => (
                        <Button
                          size="sm"
                          key={s}
                          aria-pressed={side === s}
                          variant="ghost"
                          onPress={() => {
                            foot(s);
                            select(selectionFor(kind, s));
                          }}
                        >
                          {s === "pair"
                            ? "Both"
                            : (s === "left" ? "Left " : "Right ") +
                              (shoe ? "foot" : "hand")}
                        </Button>
                      ))}
                    </div>
                    {shoe && !manual && side !== "pair" && (
                      <>
                        <Option
                          checked={duplicate}
                          label="Mirror to other foot"
                          change={mirrorShoe}
                        />
                        <small>
                          {duplicate
                            ? "Fit & wear creates a second, editable layer."
                            : "Add another shoe separately for a different style on each foot."}
                        </small>
                      </>
                    )}
                  </>
                )}
                {targeting && kind === "Tie" && (
                  <>
                    <Option
                      checked={underCollar}
                      label="Under shirt collar"
                      change={tuck}
                    />
                    <small>
                      Place the tie above the shirt in Layers. The knot stays at
                      the neck while the blade clears the shirt.
                    </small>
                  </>
                )}
                {!choosing && !shoe && !accessory && (
                  <Option
                    checked={mirror}
                    label="Mirror selection"
                    change={reflect}
                  />
                )}
                {targeting && (cut || accessory) && (
                  <>
                    <h3 className="directionTitle">Garment direction</h3>
                    <div
                      className="fitEase fitTurns"
                      role="group"
                      aria-label="Garment direction"
                    >
                      {[0, 4, 5, 6, 7].map((value) => (
                        <Tooltip
                          key={value}
                          delay={250}
                          content={
                            value === 0
                              ? "Estimate the front from the source shape."
                              : "Rotate from the original mesh direction without automatic alignment."
                          }
                        >
                          <Button
                            size="sm"
                            aria-pressed={turns === value}
                            onPress={() => setTurns(value)}
                            variant="ghost"
                          >
                            {value === 0 ? "Auto" : (value - 4) * 90 + "°"}
                          </Button>
                        </Tooltip>
                      ))}
                    </div>
                  </>
                )}
                {targeting && options && cut?.cut === "sleeves" && (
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
                {targeting && cut?.cut === "legs" && cut.high <= 0.62 && (
                  <Option
                    checked={matchRise}
                    label="Preserve trouser rise"
                    change={setMatchRise}
                  />
                )}
                {!choosing && (
                  <Option
                    checked={keep}
                    label="Keep source size"
                    change={(v) => {
                      preserve(v);
                      if (v && !accessory) preferManual(true);
                    }}
                  />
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
                {targeting && kind === "Dress" && (
                  <p>
                    For flared, sleeveless dresses. Add or remove leg sections
                    to change skirt length.
                  </p>
                )}
                {pending && (
                  <div className="row">
                    <Spinner />
                    Fitting {kind.toLowerCase()}…
                  </div>
                )}
              </div>
            </>
          ) : (
            <>
              {reviewing ? (
                <div className="section">
                  {joint ? (
                    <h3>Rigid · {joint}</h3>
                  ) : (
                    <>
                      <Option
                        checked={correct}
                        change={correctContact}
                        label="Correct body clipping"
                      />
                      {correct ? (
                        <Clearance ease={ease} allow={allow} />
                      ) : (
                        <small>
                          Transfer weights without pushing fabric away from the
                          body.{" "}
                          {posed
                            ? "Sleeves still return to the reference pose."
                            : "Your placement and shape stay unchanged."}
                        </small>
                      )}
                    </>
                  )}
                  {pending && (
                    <div className="row">
                      <Spinner />
                      Checking contact…
                    </div>
                  )}
                  {error && <p role="alert">{error}</p>}
                  <Button size="sm" variant="secondary" onPress={() => go(1)}>
                    <Move3D />
                    Edit placement
                  </Button>
                </div>
              ) : (
                placementControls
              )}
              {adjusting ? (
                <div className="section">
                  <h3>Before applying</h3>
                  <p>
                    Small adjustments work best. Apply move checks the fit
                    against the body. Use Ctrl+Z to undo after applying.
                  </p>
                  {item.masked && (
                    <p>
                      Check body visibility after moving. Your existing mask
                      stays in place.
                    </p>
                  )}
                </div>
              ) : (
                <div className="section">
                  <h3>
                    <Shirt />
                    {kind}
                  </h3>
                  <p>
                    {joint
                      ? "Attach & wear binds every point to the selected joint. Contact correction is off."
                      : manual
                        ? !correct
                          ? "Skin & wear adds animation weights. Check the fit in motion."
                          : posed
                            ? "Fit & wear uses your matched arm pose to bind the sleeves."
                            : "Fit & wear keeps your alignment and adds weights. Use Keep placement only to skip contact correction and weighting."
                        : accessory
                          ? gloves
                            ? "Auto fit follows individual fingers when it can identify both gloves. Otherwise each glove moves with its hand. Check the thumbs in motion."
                            : shoe
                              ? side === "pair"
                                ? "Both shoes stay on one layer. Each follows its own foot."
                                : duplicate
                                  ? "Fit both feet as separate layers. Adjust the second shoe independently after fitting."
                                  : "This shoe will follow the " +
                                    side +
                                    " foot."
                              : kind === "Backpack"
                                ? "Check both shoulder straps and the back panel. Position first keeps the original strap shape."
                                : kind === "Glasses"
                                  ? "Check the nose bridge and temples from the side. The frame moves with the head."
                                  : kind === "Hat"
                                    ? "The crown and brim move together with the head."
                                    : "The tie follows the spine and neck. Use Fabric to loosen the tip if needed."
                          : kind === "Dress"
                            ? "The bodice follows the torso. The skirt follows the hips and legs, keeping the hem free."
                            : cut?.cut === "sleeves"
                              ? "Fit & wear blends arm and torso weights at the armholes so the sleeves move with the shoulders."
                              : cut
                                ? "The preview follows your character. Fit & wear checks the surface again and adds animation weights."
                                : "Check the alignment first. Fitting adjusts the surface and adds animation weights."}
                  </p>
                  {!accessory &&
                    !joint &&
                    (manual || kind !== "Dress") &&
                    cut?.cut !== "skirt" && (
                      <>
                        <Tooltip
                          delay={300}
                          content={
                            <>
                              Maximum distance for copying movement from the
                              body. This leaves the fitted shape in place.
                            </>
                          }
                        >
                          <Button
                            size="sm"
                            variant="secondary"
                            aria-expanded={advanced}
                            onPress={() => expand(!advanced)}
                          >
                            Weight search · {distance} mm
                            {advanced ? <ChevronUp /> : <ChevronDown />}
                          </Button>
                        </Tooltip>
                        {advanced && (
                          <>
                            <Range
                              label="Weight search (mm)"
                              min={1}
                              max={300}
                              step={1}
                              value={distance}
                              change={range}
                            />
                            <small>
                              Increase the search distance for loose panels. A
                              large range can attach fabric to nearby limbs.
                            </small>
                          </>
                        )}
                      </>
                    )}
                  {manual && !posed && (
                    <Button
                      size="sm"
                      variant="secondary"
                      isDisabled={busy || !validPlacement(placement)}
                      onPress={() =>
                        finish({ type: "place", id: item.id, placement })
                      }
                    >
                      Keep placement only
                    </Button>
                  )}
                </div>
              )}
            </>
          )}
        </div>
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

              <Button size="sm" isDisabled={!ready} onPress={next}>
                <Check />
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
                  showAreas(step === 2);
                  if (step) go(step - 1);
                  else
                    finish(added ? { type: "remove", id: item.id } : undefined);
                }}
              >
                {reviewing
                  ? "Back to placement"
                  : step
                    ? step === 1
                      ? "Review mesh"
                      : "Body area"
                    : "Cancel import"}
              </Button>
              <Button
                size="sm"
                isDisabled={
                  busy ||
                  (step === 0 && materials.invalid !== undefined) ||
                  (!ready && step > 0 && !choosing)
                }
                onPress={next}
              >
                {
                  [
                    "Choose area",
                    missingBody
                      ? "Position garment"
                      : joint
                        ? "Review attachment"
                        : manual
                          ? "Preview fit"
                          : targeting
                            ? "Position & fit"
                            : "Use " + kind,
                    missingBody
                      ? "Save placement"
                      : joint
                        ? "Attach & wear"
                        : manual && !correct
                          ? "Skin & wear"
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
