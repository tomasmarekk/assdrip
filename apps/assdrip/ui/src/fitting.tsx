import { useEffect, useLayoutEffect, useRef, useState } from "react";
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

function Areas({
  selection,
  onToggle,
}: {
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
              aria-pressed={selection.has(id)}
              tabIndex={0}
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
  item: Piece;
  pieces: Piece[];
  view: Viewport;
  busy: boolean;
  added: boolean;
  finish: (a?: Action) => void;
};
export function Fitting({ item, pieces, view, busy, added, finish }: Props) {
  const [step, go] = useState(added ? 0 : 1);
  const [kind, pick] = useState(item.dress ? "Dress" : "Top");
  const [selection, select] = useState(() => selectionFor(kind));
  const [mirror, reflect] = useState(true),
    [keep, preserve] = useState(false);
  const [mode, choose] = useState<Mode>("translate"),
    [exact, precision] = useState(false);
  const [distance, range] = useState(85);
  const [placement, set] = useState(item.placement);
  const [pattern, received] = useState<{
    hem: number;
    points?: Float32Array;
    error?: string;
  }>();
  const hem = dressHem(selection, kind, keep);
  const isolated = step === 0;
  const memo = useRef(new Map<number, Float32Array>());
  const base = useRef(item.placement);
  const stack = useRef<Placement[]>([]),
    undo = useRef<Placement[]>([]);
  const tool = useRef<ReturnType<Viewport["manipulate"]>>(undefined);
  const prev = useRef(item.placement);
  const points =
    hem !== null && pattern?.hem === hem ? pattern.points : undefined;
  const error =
    hem !== null && pattern?.hem === hem ? pattern.error : undefined;
  const pending = hem !== null && !points && !error;
  const ready =
    !!selection.size &&
    !pending &&
    !error &&
    !busy &&
    validPlacement(placement);
  const [hover, read] = useState<Placement>();
  function change(p: Placement) {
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
    if (hem === null) return;
    const known = memo.current.get(hem);
    if (known) {
      received({ hem, points: known });
      return;
    }
    let current = true;
    const timer = setTimeout(
      () =>
        void invoke<ArrayBuffer>("dress_preview", {
          id: item.id,
          revision: item.revision,
          hem,
        }).then(
          (data) => {
            if (!current) return;
            const points = new Float32Array(data);
            memo.current.set(hem, points);
            received({ hem, points });
          },
          (e) => {
            if (current) received({ hem, error: String(e) });
          },
        ),
      60,
    );
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [hem, item.id, item.revision]);
  useLayoutEffect(() => {
    if (isolated) return;
    const restore = points ? view.pattern(item.id, points) : undefined;
    const p = points ? identity : view.placementFor(item.id, selection, keep);
    stack.current = [];
    undo.current = [];
    base.current = prev.current = p;
    set(p);
    read(undefined);
    return restore;
  }, [item.id, view, selection, points, keep, isolated]);
  useLayoutEffect(() => {
    if (isolated) return;
    if (step === 1 || busy) {
      return view.showPlacement(
        item.id,
        points ? identity : item.placement,
        prev.current,
      );
    }
    const handles = view.manipulate(
      item,
      mode,
      exact ? read : () => {},
      change,
      points ? identity : item.placement,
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
        if (e.code === "KeyZ") {
          e.preventDefault();
          history(e.shiftKey);
        }
        return;
      }
      if (e.code === "KeyW") choose("translate");
      if (e.code === "KeyE") choose("rotate");
      if (e.code === "KeyR") choose("scale");
      if (e.code === "Escape") change(base.current);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [step, busy]);
  const shown = hover ?? placement;
  function next() {
    if (step !== 2) {
      go(step + 1);
      return;
    }
    finish({
      type: "tailor",
      id: item.id,
      revision: item.revision,
      placement,
      hem,
      dress: kind === "Dress",
      distance,
    });
  }
  return (
    <>
      <aside className="right fitting">
        <div className="section">
          <small className="eyebrow">GARMENT SETUP　/　0{step + 1}</small>
          <h2>
            {
              ["Review your garment", "Where does it go?", "Adjust the fit"][
                step
              ]
            }
          </h2>
          <p>
            {
              [
                "Rotate and inspect the source before fitting it to your character.",
                "Pick a style, then select areas on the figure. The preview updates as you work.",
                "Drag the handles directly on the garment. One click fits the shape and adds animation weights.",
              ][step]
            }
          </p>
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
                {item.materials.length} material slots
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
              {item.materials.map((m, i) => (
                <div key={i} className="materialSlot">
                  <i
                    style={{
                      background:
                        "color(srgb-linear " + m.color.join(" ") + ")",
                    }}
                  />
                  <div>
                    <strong>{m.name || "Material " + (i + 1)}</strong>
                    <small>
                      {[
                        m.base != null ? "Texture" : "Solid color",
                        m.normal != null ? "Normal" : null,
                        m.orm != null ? "ORM" : null,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </small>
                  </div>
                </div>
              ))}
            </div>
          </>
        ) : step === 1 ? (
          <div className="section">
            <div className="areaGrid">
              <Areas
                selection={selection}
                onToggle={(id) => select(switchZone(selection, id, mirror))}
              />
              <div className="areaChoices">
                {Object.keys(presets).map((name) => (
                  <Button
                    size="sm"
                    key={name}
                    variant={kind === name ? "primary" : "secondary"}
                    aria-pressed={kind === name}
                    onPress={() => {
                      pick(name);
                      select(selectionFor(name));
                    }}
                  >
                    {name}
                  </Button>
                ))}
              </div>
            </div>
            <Option
              checked={mirror}
              label="Mirror selection"
              change={reflect}
            />
            <Option checked={keep} label="Keep source size" change={preserve} />
            {!selection.size && <p>Select at least one body area.</p>}
            {kind === "Dress" && (
              <p>
                For flared, sleeveless dresses. Add or remove leg sections to
                change skirt length.
              </p>
            )}
            {pending && (
              <div className="row">
                <Spinner size="sm" className="taskSpinner" />
                Preparing shape…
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
                  ? "W · Drag an arrow to move. Hold Shift for 10 mm steps."
                  : mode === "rotate"
                    ? "E · Drag a ring. Hold Shift for 15° steps."
                    : "R · Drag the centre to resize evenly, or a box for one axis."}
              </p>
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
            <div className="section">
              <h3>
                <Shirt />
                {kind}
              </h3>
              <p>
                {kind === "Dress"
                  ? "The bodice follows the torso. The skirt follows the hips and legs, keeping the hem free."
                  : "Push tight spots out, then attach the fabric to nearby bones."}
              </p>
              {kind !== "Dress" && (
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
                    Increase the search distance for loose panels. A large range
                    can attach fabric to nearby limbs.
                  </small>
                </>
              )}
              {hem === null && (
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
          </>
        )}
      </aside>
      <div className="setupSteps">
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
      </div>
    </>
  );
}
