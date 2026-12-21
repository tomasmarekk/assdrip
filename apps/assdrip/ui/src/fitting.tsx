import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { shortcut } from "./session";
import { MaterialEditor, useMaterials } from "./material-editor";
import {
  Button,
  Checkbox,
  Label,
  TextField,
  Tooltip,
  Spinner,
} from "@heroui/react";
import {
  Move3D,
  Rotate3D,
  Scaling,
  RotateCcw,
  Undo2,
  Redo2,
  Check,
  ArrowRight,
  ArrowLeft,
  ScanLine,
  Box,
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
  initialStyle,
  patternFor,
  identity,
} from "./zones";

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
      <Checkbox.Content>
        <Checkbox.Control>
          <Checkbox.Indicator />
        </Checkbox.Control>
        <Label>{label}</Label>
      </Checkbox.Content>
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
        <Tooltip key={v} delay={250}>
          <Button
            size="sm"
            aria-pressed={ease === v}
            onPress={() => allow(v)}
            variant={ease === v ? "primary" : "secondary"}
          >
            {label}
          </Button>
          <Tooltip.Content className="tip">
            Aim for {v} mm of space from the body. Seams, folds and the hem can
            sit farther away.
          </Tooltip.Content>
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
  clipName?: string;
  finish: (a?: Action) => void;
};
export function Fitting({
  item,
  pieces,
  view,
  busy,
  added,
  clipName,
  finish,
  run,
}: Props) {
  const materials = useMaterials(item, view);
  const adjusting = item.fit;
  const [protect, setProtect] = useState(true);
  const [step, go] = useState(adjusting ? 2 : added ? 0 : 1);
  const [kind, pick] = useState(() => initialStyle(item.name, item.dress));
  const [selection, select] = useState(() => selectionFor(kind, "right"));
  const [mirror, reflect] = useState(true),
    [keep, preserve] = useState(false);
  const [mode, choose] = useState<Mode>("translate"),
    [exact, precision] = useState(false);
  const [distance, range] = useState(85);
  const [advanced, expand] = useState(false);
  const initial = adjusting ? identity : item.placement;
  const [placement, set] = useState(initial);
  const [ease, allow] = useState(3);
  const [matchRise, setMatchRise] = useState(true);
  const [turns, setTurns] = useState(0);
  const [straighten, align] = useState(0);
  const [side, foot] = useState<"left" | "right" | "pair">("right");
  const [duplicate, mirrorShoe] = useState(false);
  const [underCollar, tuck] = useState(true);
  const shoe = kind === "Shoes" || kind === "Boots";
  const attach =
    shoe && side !== "pair"
      ? side
      : kind === "Hat"
        ? "hat"
        : kind === "Tie"
          ? "tie"
          : null;
  const accessory =
    !adjusting && attach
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
  const hem = adjusting ? null : dressHem(selection, kind, keep);
  const style = adjusting
    ? null
    : patternFor(selection, kind, keep, matchRise, turns);
  const cut = style?.cut === "sleeves" ? { ...style, straighten } : style;
  const shape = JSON.stringify({
    revision: item.revision,
    hem,
    pattern: cut,
    accessory,
  });
  const key =
    adjusting || accessory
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
  const scope =
    adjusting || points
      ? shape
      : JSON.stringify([item.revision, keep, ...selection]);
  useLayoutEffect(() => {
    if (
      !accessory &&
      contact &&
      step === 2 &&
      automatic &&
      !busy &&
      (points || adjusting)
    )
      return view.liveContact(item.id);
  }, [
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
    () => view.fittingView(item.id, isolated, pieces),
    [isolated, item.id, view, pieces],
  );
  useEffect(() => {
    if (key === null) return;
    fail(undefined);
    const known = memo.current.get(key);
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
    session.current = scope;
    const p =
      adjusting || points
        ? identity
        : view.placementFor(item.id, selection, keep);
    stack.current = [];
    undo.current = [];
    base.current = prev.current = p;
    set(p);
    read(undefined);
    return restore;
  }, [scope, item.id, view, selection, points, keep, isolated, adjusting]);
  useLayoutEffect(() => {
    if (isolated) return;
    if (step === 1 || busy) {
      return view.showPlacement(
        item.id,
        points ? identity : initial,
        prev.current,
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
  }, [view, item, mode, step, exact, busy, points, selection, keep]);
  useLayoutEffect(() => {
    tool.current?.update(placement);
  }, [placement]);
  useEffect(() => {
    report("");
    if (!key || !points || busy || isolated || pending || error) return;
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
    if (step !== 2 || busy) return;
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
  }, [step, busy]);
  useEffect(() => {
    if (isolated || busy || error || pending || !validPlacement(placement))
      return;
    if (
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
  useLayoutEffect(() => () => view.endSetup(), [view, item.id, isolated]);
  const shown = hover ?? placement;
  async function next() {
    if (step === 0 && materials.dirty && !(await run(materials.command())))
      return;
    if (step !== 2) {
      go(step + 1);
      return;
    }
    if (accessory) {
      finish({
        type: "wearAccessory",
        id: item.id,
        revision: item.revision,
        accessory,
        placement,
        duplicate: shoe && duplicate,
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
      dress: kind === "Dress",
      distance,
    });
  }
  return (
    <>
      <aside className="right fitting">
        <div className="section">
          {adjusting ? (
            <>
              <small className="eyebrow">ADJUST FIT</small>
              <h2>{item.name}</h2>
              <p>
                Slide the fitted garment over the body. Your edits, weights and
                fabric map stay with it.
              </p>
            </>
          ) : (
            <>
              <small className="eyebrow">GARMENT SETUP　/　0{step + 1}</small>
              <h2>
                {
                  ["Review your garment", "Fit to character", "Adjust the fit"][
                    step
                  ]
                }
              </h2>
              <p>
                {
                  [
                    "Rotate and inspect the source before fitting it to your character.",
                    "Pick a style, then select the areas it covers.",
                    "Adjust the garment in the viewport. Fit & wear adds animation weights.",
                  ][step]
                }
              </p>
            </>
          )}
        </div>
        {step === 0 ? (
          <>
            <div className="section">
              <h3>
                <Box />
                {item.name}
              </h3>
              <small>
                {item.faces.toLocaleString("en")} triangles ·{" "}
                {item.materials.length} material{" "}
                {item.materials.length === 1 ? "slot" : "slots"}
              </small>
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
            <div className="section">
              <h3>Materials</h3>
              <MaterialEditor edit={materials} disabled={busy} />
            </div>
          </>
        ) : step === 1 ? (
          <div className="section">
            {key !== null && !accessory && (
              <Clearance ease={ease} allow={allow} />
            )}
            <div className="areaGrid">
              <Areas
                selectable={(id) => (shoe ? Math.abs(id) >= 10 : !accessory)}
                selection={selection}
                onToggle={(id) => {
                  if (shoe) {
                    if (Math.abs(id) >= 10) {
                      const footSide = id > 0 ? "left" : "right";
                      foot(footSide);
                      select(selectionFor(kind, footSide));
                    }
                  } else if (!accessory)
                    select(switchZone(selection, id, mirror));
                }}
              />
              <div className="areaChoices">
                {Object.keys(presets).map((name) => (
                  <Button
                    size="sm"
                    key={name}
                    variant={kind === name ? "primary" : "secondary"}
                    aria-pressed={kind === name}
                    onPress={() => {
                      setTurns(0);
                      align(0);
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
            {shoe && (
              <>
                <Label>Feet in this file</Label>
                <div
                  className="fitEase"
                  role="group"
                  aria-label="Foot placement"
                >
                  {(["right", "left", "pair"] as const).map((s) => (
                    <Button
                      size="sm"
                      key={s}
                      aria-pressed={side === s}
                      variant={s === side ? "primary" : "secondary"}
                      onPress={() => {
                        foot(s);
                        select(selectionFor(kind, s));
                      }}
                    >
                      {s === "pair"
                        ? "Both"
                        : s === "left"
                          ? "Left foot"
                          : "Right foot"}
                    </Button>
                  ))}
                </div>
                {side !== "pair" && (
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
            {kind === "Tie" && (
              <>
                <Option
                  checked={underCollar}
                  label="Under shirt collar"
                  change={tuck}
                />
                <small>
                  Place the tie above the shirt in Layers. The knot stays at the
                  neck while the blade clears the shirt.
                </small>
              </>
            )}
            {!shoe && !accessory && (
              <Option
                checked={mirror}
                label="Mirror selection"
                change={reflect}
              />
            )}
            {(cut || accessory) && (
              <div>
                <Label>Garment direction</Label>
                <div
                  className="fitEase fitTurns"
                  role="group"
                  aria-label="Garment direction"
                >
                  {["Auto", "90°", "180°", "−90°"].map((label, index) => (
                    <Tooltip key={index} delay={250}>
                      <Button
                        size="sm"
                        aria-pressed={turns === index}
                        onPress={() => setTurns(index)}
                        variant={turns === index ? "primary" : "secondary"}
                      >
                        {label}
                      </Button>
                      <Tooltip.Content className="tip">
                        {index === 0
                          ? cut?.cut === "legs"
                            ? "Align the legs automatically. If the pockets face forward, try 180°."
                            : "Estimate the front from the source shape."
                          : index === 2
                            ? "Swap front and back before fitting."
                            : "Turn the source a quarter turn before fitting."}
                      </Tooltip.Content>
                    </Tooltip>
                  ))}
                </div>
              </div>
            )}
            {cut?.cut === "sleeves" && (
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
            {cut?.cut === "legs" && cut.high <= 0.62 && (
              <Option
                checked={matchRise}
                label="Preserve trouser rise"
                change={setMatchRise}
              />
            )}
            <Option checked={keep} label="Keep source size" change={preserve} />
            {!selection.size && <p>Select at least one body area.</p>}
            {cut && (
              <p>
                {cut.cut === "sleeves"
                  ? "Shoulders, elbows and cuffs follow the reference pose."
                  : cut.cut === "legs"
                    ? cut.matchRise
                      ? "The waistband can move up to keep the seat and pockets in proportion."
                      : "Each leg follows its own thigh and calf. The waistband follows the selected area."
                    : cut.cut === "skirt"
                      ? "The waistband follows the hips. The hem stays loose."
                      : "Follows chest and waist. Select Jacket for long sleeves."}
              </p>
            )}
            {kind === "Dress" && (
              <p>
                For flared, sleeveless dresses. Add or remove leg sections to
                change skirt length.
              </p>
            )}
            {pending && (
              <div className="row">
                <Spinner size="sm" className="taskSpinner" />
                Fitting {kind.toLowerCase()}…
              </div>
            )}
            {error && (
              <p role="alert">
                {error} Choose Keep source size to position manually.
              </p>
            )}
          </div>
        ) : (
          <>
            <div className="section">
              <div className="placeModes">
                {(
                  [
                    ["translate", "Move", "W", Move3D],
                    ["rotate", "Rotate", "E", Rotate3D],
                    ["scale", "Scale", "R", Scaling],
                  ] as const
                ).map(([m, title, key, Icon]) => (
                  <Tooltip key={m} delay={300}>
                    <Button
                      size="sm"
                      aria-pressed={mode === m}
                      variant={mode === m ? "primary" : "secondary"}
                      onPress={() => choose(m)}
                    >
                      <Icon />
                      {title}
                    </Button>
                    <Tooltip.Content>
                      {title} · {key}
                    </Tooltip.Content>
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
              {!accessory && (points || adjusting) && (
                <div className="autoFit">
                  {!adjusting && (
                    <>
                      <div className="row between">
                        <Label>Body clearance</Label>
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
                  variant="tertiary"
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
              {exact && (
                <>
                  {(["translation_mm", "degrees", "factors"] as const).map(
                    (field) => (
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
                            <TextField
                              key={axis}
                              aria-label={field + " " + axis}
                              className="axis"
                            >
                              <Label>{axis}</Label>
                              <Decimal
                                scale={field === "factors"}
                                value={shown[field]?.[i] ?? 1}
                                change={(v) => {
                                  const p = structuredClone(placement);
                                  (p[field] ??= [1, 1, 1])[i] = v;
                                  change(p);
                                }}
                              />
                            </TextField>
                          ))}
                        </div>
                      </div>
                    ),
                  )}
                  <div className="row between">
                    <small>Uniform scale</small>
                    <TextField className="mini" aria-label="Scale">
                      <Decimal
                        scale
                        value={shown.scale}
                        change={(scale) => change({ ...placement, scale })}
                      />
                    </TextField>
                  </div>
                </>
              )}
              {!validPlacement(placement) && (
                <p role="alert">
                  Use positive scale and axis factors between 0.01 and 100.
                </p>
              )}
            </div>
            {adjusting ? (
              <div className="section">
                <h3>Before applying</h3>
                <p>
                  Small adjustments work best. Apply move checks the fit against
                  the body. Use Ctrl+Z to undo after applying.
                </p>
                {item.masked && (
                  <p>
                    Check body visibility after moving. Your existing mask stays
                    in place.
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
                  {accessory
                    ? shoe
                      ? duplicate
                        ? "Fit both feet as separate layers. Adjust the second shoe independently after fitting."
                        : "This shoe will follow the " + side + " foot."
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
                {!accessory && kind !== "Dress" && cut?.cut !== "skirt" && (
                  <>
                    <Tooltip delay={300}>
                      <Button
                        size="sm"
                        variant="secondary"
                        aria-expanded={advanced}
                        onPress={() => expand(!advanced)}
                      >
                        Weight search · {distance} mm
                        {advanced ? <ChevronUp /> : <ChevronDown />}
                      </Button>
                      <Tooltip.Content className="tip">
                        Maximum distance for copying movement from the body.
                        This leaves the fitted shape in place.
                      </Tooltip.Content>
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
                          Increase the search distance for loose panels. A large
                          range can attach fabric to nearby limbs.
                        </small>
                      </>
                    )}
                  </>
                )}
                {key === null && (
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={!ready}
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
      </aside>
      <div className="setupSteps">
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
            <span className="subtle">Move · W　 Rotate · E　 Scale · R</span>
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
              onPress={() =>
                step
                  ? go(step - 1)
                  : finish(added ? { type: "remove", id: item.id } : undefined)
              }
            >
              <ArrowLeft />
              {step ? "Back" : "Cancel import"}
            </Button>
            <ol>
              {steps.map((s, i) => (
                <li
                  key={s}
                  aria-current={i === step ? "step" : undefined}
                  className={i < step ? "done" : ""}
                >
                  <span>{i < step ? <Check /> : i + 1}</span>
                  {s}
                </li>
              ))}
            </ol>
            <Button
              size="sm"
              isDisabled={busy || (!ready && step > 0)}
              onPress={next}
            >
              {["Choose area", "Position garment", "Fit & wear"][step]}
              <ArrowRight />
            </Button>
          </>
        )}
      </div>
    </>
  );
}
