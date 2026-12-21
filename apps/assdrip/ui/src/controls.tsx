import {
  Button,
  Checkbox,
  Modal,
  Slider,
  Tooltip,
  TextField,
  Input,
  Label,
} from "@heroui/react";
import { DetailPanel } from "./detail-panel";
import { LayerPanel } from "./layering";
import { shortcut, clipFrame } from "./session";
import { MaterialEditor, useMaterials } from "./material-editor";
import { placementNumber, validPlacement, type Mode } from "./placement";
import { useRef, useEffect, useState, type ReactNode } from "react";
import {
  Move3D,
  Rotate3D,
  Scaling,
  Check,
  ChevronDown,
  ChevronUp,
  Paintbrush,
  ChevronLeft,
  ChevronRight,
  Pause,
  Play,
  Repeat2,
  UserRound,
  Activity,
  Bone,
  Waves,
  Shirt,
} from "lucide-react";
import {
  type Clip,
  type Report,
  type Piece,
  type Placement,
  type Action,
} from "./api";
import type { Time, Viewport } from "./viewport";
import {
  clippingFrames,
  metrics,
  mostCrossings,
  type Metric,
} from "./findings";

export function Tool({
  label,
  children,
  onPress,
  active = false,
  disabled = false,
}: {
  label: string;
  children: ReactNode;
  onPress: () => void;
  active?: boolean;
  disabled?: boolean;
}) {
  return (
    <Tooltip delay={400}>
      <Button
        size="sm"
        isIconOnly
        aria-label={label}
        variant={active ? "secondary" : "ghost"}
        isDisabled={disabled}
        onPress={onPress}
      >
        {children}
      </Button>
      <Tooltip.Content>{label}</Tooltip.Content>
    </Tooltip>
  );
}
export function Dialog({
  title,
  children,
  close,
}: {
  title: string;
  children: ReactNode;
  close: () => void;
}) {
  return (
    <Modal.Backdrop
      isOpen
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Modal.Container size="lg" scroll="inside">
        <Modal.Dialog className="dialog">
          <Modal.CloseTrigger />
          <Modal.Header>
            <Modal.Heading>{title}</Modal.Heading>
          </Modal.Header>
          <Modal.Body>{children}</Modal.Body>
        </Modal.Dialog>
      </Modal.Container>
    </Modal.Backdrop>
  );
}
export function Range({
  value,
  min,
  max,
  step = 1,
  label,
  change,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  label: string;
  change: (n: number) => void;
}) {
  return (
    <Slider
      className="range"
      aria-label={label}
      minValue={min}
      maxValue={max}
      step={step}
      value={value}
      onChange={(v) => change(Number(v))}
    >
      <Slider.Track>
        <Slider.Fill />
        <Slider.Thumb />
      </Slider.Track>
    </Slider>
  );
}
export function FabricSwitch({
  view,
  active,
  disabled,
  label = "Fabric preview",
}: {
  view?: Viewport;
  active: boolean;
  disabled: boolean;
  label?: string;
}) {
  return (
    <Tooltip delay={400}>
      <Button
        size="sm"
        className="fabric-toggle"
        isDisabled={disabled}
        aria-label={label}
        aria-pressed={active}
        variant={active ? "secondary" : "tertiary"}
        onPress={() => view?.toggleFabric()}
      >
        {active ? <Waves /> : <Bone />}
        {active ? "Fabric on" : "Fabric off"}
      </Button>
      <Tooltip.Content>
        {active
          ? "Show bone motion only. Pause to compare the same frame."
          : "Preview movement on painted areas. Pinned points follow bones only."}
      </Tooltip.Content>
    </Tooltip>
  );
}
function FrameCounter({
  view,
  value,
  last,
  disabled,
}: {
  view?: Viewport;
  value: number | null;
  last: number;
  disabled: boolean;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  if (draft === null || disabled)
    return (
      <button
        type="button"
        className="counter"
        disabled={disabled}
        title="Go to frame"
        aria-label={
          value === null
            ? "Go to frame from reference pose"
            : "Go to frame, current frame " + value + " of " + last
        }
        onClick={() => setDraft(String(value ?? 0))}
      >
        {value === null ? "Reference" : value + " / " + last}
      </button>
    );
  const target = clipFrame(draft, last);
  return (
    <input
      className="counter"
      autoFocus
      inputMode="numeric"
      aria-label={"Frame number, 0 to " + last}
      aria-invalid={target === null}
      title={"0 to " + last + " · Enter to jump · Esc to cancel"}
      value={draft}
      onFocus={(event) => event.currentTarget.select()}
      onChange={(event) => setDraft(event.currentTarget.value)}
      onBlur={() => setDraft(null)}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return;
        if (event.key === "Escape" || event.key === "Enter") {
          event.preventDefault();
          event.stopPropagation();
          if (event.key === "Enter") {
            if (target === null) return;
            view?.seek(target);
          }
          setDraft(null);
        }
      }}
    />
  );
}

export function Timeline({
  view,
  clip,
  hasFabric,
  choose,
  disabled,
}: {
  view?: Viewport;
  clip?: Clip | null;
  hasFabric: boolean;
  choose: () => void;
  disabled: boolean;
}) {
  const [time, tick] = useState<Time>({
    frame: 0,
    playing: false,
    reference: true,
    fabric: false,
    rate: 0,
  });
  const [speed, rate] = useState(1),
    [loop, toggle] = useState(true);
  useEffect(() => view?.watchTime(tick), [view]);
  const frame = Math.round(time.frame),
    last = clip ? clip.frames - 1 : 0;
  return (
    <footer className="timeline">
      <Button
        size="sm"
        variant="tertiary"
        onPress={choose}
        className="clip-name"
      >
        <Activity />
        {clip?.name ?? "Add motion"}
      </Button>
      <div className="row gap">
        <Tool
          active={time.reference}
          label="Reference pose"
          onPress={() => view?.seek(null)}
        >
          <UserRound />
        </Tool>
        <Tool
          disabled={!clip || disabled}
          label="Previous frame"
          onPress={() => view?.seek(frame - 1)}
        >
          <ChevronLeft />
        </Tool>
        <Button
          size="sm"
          isIconOnly
          isDisabled={!clip || disabled}
          aria-label={time.playing ? "Pause" : "Play"}
          onPress={() => view?.toggle()}
        >
          {time.playing ? (
            <Pause fill="currentColor" />
          ) : (
            <Play fill="currentColor" />
          )}
        </Button>
        <Tool
          disabled={!clip || disabled}
          label="Next frame"
          onPress={() => view?.seek(frame + 1)}
        >
          <ChevronRight />
        </Tool>
        <Tool
          label="Loop"
          active={loop}
          onPress={() => {
            if (view) view.loop = !loop;
            toggle(!loop);
          }}
        >
          <Repeat2 />
        </Tool>
      </div>
      {clip && hasFabric && (
        <FabricSwitch view={view} active={time.fabric} disabled={disabled} />
      )}
      <div className="track">
        {clip ? (
          <Range
            label="Frame"
            min={0}
            max={Math.max(1, last)}
            value={frame}
            change={(n) => view?.seek(n)}
          />
        ) : (
          <span className="hint">
            Choose a captured animation to test the fit.
          </span>
        )}
      </div>
      {clip ? (
        <FrameCounter
          key={clip.identity}
          view={view}
          value={time.reference ? null : frame}
          last={last}
          disabled={disabled}
        />
      ) : (
        <small className="counter">Reference</small>
      )}
      <Button
        variant="ghost"
        size="sm"
        onPress={() => {
          const s = speed === 2 ? 0.25 : speed * 2;
          rate(s);
          if (view) view.speed = s;
        }}
      >
        {speed}×
      </Button>
      <small data-fps={time.playing ? time.rate : 0}>
        {time.playing && time.rate
          ? time.rate + " FPS"
          : clip
            ? clip.fps.toFixed(0) + " fps clip"
            : "Paused"}
      </small>
    </footer>
  );
}
export function Decimal({
  value,
  change,
  scale = false,
}: {
  value: number;
  change: (n: number) => void;
  scale?: boolean;
}) {
  const displayed = String(placementNumber(value, scale));
  const [text, set] = useState(displayed);
  useEffect(() => {
    set((previous) =>
      previous.trim() && Number(previous.replace(",", ".")) === value
        ? previous
        : displayed,
    );
  }, [displayed, value]);
  return (
    <Input
      inputMode="decimal"
      value={text}
      onChange={(e) => {
        const v = e.currentTarget.value;
        if (!/^-?\d*(?:[.,]\d*)?$/.test(v)) return;
        set(v);
        if (v.trim() && Number.isFinite(Number(v.replace(",", "."))))
          change(Number(v.replace(",", ".")));
      }}
      onBlur={() => set(displayed)}
    />
  );
}
export function Inspector({
  pieces,
  previewSpacing,
  item,
  view,
  enabled,
  brush,
  motion,
  solve,
  run,
  report,
}: {
  pieces: Piece[];
  previewSpacing: boolean;
  item: Piece;
  view?: Viewport;
  enabled: boolean;
  brush: () => void;
  motion: boolean;
  solve: (mode: string, distance: number) => void;
  run: (a: Action) => void;
  report?: Report;
}) {
  const [range, setRange] = useState(60);
  const [spacing, setSpacing] = useState(0);
  useEffect(() => setSpacing(0), [item.id]);
  const [placement, setPlacement] = useState<Placement>(item.placement);
  const [name, setName] = useState(item.name);
  useEffect(() => {
    setPlacement(item.placement);
  }, [item.id, item.revision]);
  useEffect(() => {
    setName(item.name);
  }, [item.id, item.revision, item.name]);
  const [mode, setMode] = useState<Mode>("translate");
  const [reference, pose] = useState(view?.time.reference ?? true);
  const [numbers, showNumbers] = useState(false);
  const [advanced, more] = useState(false);
  const [dress, setDress] = useState(!!item.dress);
  const [auto, align] = useState(!item.revision);
  const dressMode = dress && !item.fit;
  useEffect(() => {
    if (item.revision) align(false);
  }, [item.revision]);
  const [reset, confirmReset] = useState(false);
  const current = useRef<ReturnType<Viewport["manipulate"]>>(undefined);
  useEffect(() => {
    if (!view) return;
    pose(view.time.reference);
    view.onReference = pose;
    return () => {
      view.onReference = undefined;
    };
  }, [view]);
  const editable = enabled && item.visible && !item.fit;
  useEffect(() => {
    if (!view || !editable || !reference) return;
    const tool = view.manipulate(
      item,
      mode,
      numbers ? setPlacement : () => {},
      setPlacement,
    );
    current.current = tool;
    tool?.update(placement);
    const key = (e: KeyboardEvent) => {
      if (
        e.defaultPrevented ||
        e.ctrlKey ||
        e.altKey ||
        e.metaKey ||
        (e.target as HTMLElement)?.closest(
          "input,textarea,[contenteditable=true]",
        )
      )
        return;
      if (shortcut(e, "w")) setMode("translate");
      if (shortcut(e, "e")) setMode("rotate");
      if (shortcut(e, "r")) setMode("scale");
      if (e.key === "Escape") setPlacement(item.placement);
    };
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("keydown", key);
      current.current = undefined;
      tool?.dispose();
    };
  }, [view, mode, editable, reference, item, numbers]);
  useEffect(() => current.current?.update(placement), [placement]);
  const dirty = JSON.stringify(placement) !== JSON.stringify(item.placement);
  const valid = validPlacement(placement);
  const blocked = dirty || !enabled || !item.visible;
  const [material, setMaterial] = useState(false);
  const finishes = useMaterials(item, view);
  return (
    <>
      <div className="section">
        <TextField
          value={name}
          onChange={setName}
          aria-label="Garment name"
          onBlur={() => {
            if (name.trim() && name !== item.name)
              run({ type: "rename", id: item.id, name });
          }}
        >
          <Input />
        </TextField>
        {item.visible && item.materials.length > 0 && (
          <>
            <Button
              size="sm"
              variant="tertiary"
              isDisabled={blocked}
              onPress={() => {
                finishes.cancel();
                setMaterial(!material);
              }}
            >
              <span
                className="swatch"
                style={{
                  background:
                    "color(srgb-linear " +
                    finishes.values[0].color.join(" ") +
                    ")",
                }}
              />
              Materials · {item.materials.length}
              {material ? <ChevronUp /> : <ChevronDown />}
            </Button>
            {material && (
              <MaterialEditor
                edit={finishes}
                disabled={blocked}
                apply={() => run(finishes.command())}
              />
            )}
          </>
        )}
        {item.visible && (
          <DetailPanel
            key={item.id + "@" + item.revision}
            item={item}
            view={view}
            disabled={blocked || finishes.dirty}
            run={run}
          />
        )}
        <LayerPanel
          item={item}
          pieces={pieces}
          preview={previewSpacing}
          disabled={blocked || finishes.dirty}
          run={run}
        />
        {item.warnings.map((x) => (
          <small key={x}>{x}</small>
        ))}
        {!item.visible ? (
          <Button
            size="sm"
            isDisabled={!enabled}
            onPress={() => run({ type: "show", id: item.id, visible: true })}
          >
            Show garment to edit
          </Button>
        ) : item.fit ? (
          <>
            <div className="row between">
              <h3>
                <Check />
                {item.weighted ? "Weights applied" : "Shape edited"}
              </h3>
              <Button
                size="sm"
                variant="tertiary"
                isDisabled={!enabled}
                onPress={() => confirmReset(true)}
              >
                Start over
              </Button>
            </div>
            {reset && (
              <Dialog
                title="Return to the original shape?"
                close={() => confirmReset(false)}
              >
                <p>
                  Start over returns to the imported garment at its last
                  placement. It clears sculpting, fitting, weights, fabric maps
                  and the body mask. Undo restores those edits.
                </p>
                <Button
                  onPress={() => {
                    confirmReset(false);
                    run({
                      type: "place",
                      id: item.id,
                      placement: item.placement,
                      reset: true,
                    });
                  }}
                >
                  Reset shape and reposition
                </Button>
                <Button variant="ghost" onPress={() => confirmReset(false)}>
                  Keep edits
                </Button>
              </Dialog>
            )}
          </>
        ) : !reference ? (
          <Button
            size="sm"
            variant="secondary"
            onPress={() => view?.seek(null)}
          >
            Return to reference pose to place
          </Button>
        ) : (
          <>
            <div className="row between">
              <h3>Place garment</h3>
              <Button
                size="sm"
                variant="ghost"
                onPress={() => showNumbers(!numbers)}
              >
                {" "}
                {numbers ? "Hide values" : "Exact values"}{" "}
              </Button>
            </div>
            <div className="placeModes">
              {(
                [
                  ["translate", "Move", "W", Move3D],
                  ["rotate", "Rotate", "E", Rotate3D],
                  ["scale", "Scale", "R", Scaling],
                ] as const
              ).map(([m, label, key, Icon]) => (
                <Tooltip key={m} delay={300}>
                  <Button
                    size="sm"
                    aria-pressed={mode === m}
                    variant={mode === m ? "primary" : "secondary"}
                    isDisabled={!enabled}
                    onPress={() => setMode(m)}
                  >
                    <Icon />
                    {label}
                  </Button>
                  <Tooltip.Content>
                    {label} · {key}
                  </Tooltip.Content>
                </Tooltip>
              ))}
            </div>
            <p>
              {mode === "scale"
                ? "Drag the centre for uniform scale or a coloured handle for one axis."
                : mode === "rotate"
                  ? "Drag a ring to turn the garment. Hold Shift for 15° steps."
                  : "Drag the garment or an arrow. Shift snaps to 10 mm. Alt + drag orbits."}
            </p>
            {numbers && (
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
                              value={placement[field]?.[i] ?? 1}
                              change={(v) => {
                                const next = structuredClone(placement);
                                (next[field] ??= [1, 1, 1])[i] = v;
                                setPlacement(next);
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
                      value={placement.scale}
                      change={(scale) => setPlacement({ ...placement, scale })}
                    />
                  </TextField>
                </div>
              </>
            )}
            {dirty && (
              <>
                {!valid && (
                  <small>
                    Use a positive scale and axis factors between 0.01 and 100.
                  </small>
                )}
                <div className="row">
                  <Button
                    size="sm"
                    isDisabled={!valid || !enabled}
                    onPress={() =>
                      run({ type: "place", id: item.id, placement })
                    }
                  >
                    Apply placement
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onPress={() => setPlacement(item.placement)}
                  >
                    Reset
                  </Button>
                </div>
              </>
            )}
          </>
        )}
      </div>
      {item.neckline && item.fit && item.weighted && (
        <div className="section">
          <h3>
            <Shirt /> Collar &amp; straps
          </h3>
          <div className="row gap">
            <Button
              className="grow"
              size="sm"
              variant="tertiary"
              isDisabled={blocked || !view}
              onPress={() => view?.inspectNeckline(item.id, false)}
            >
              Front detail
            </Button>
            <Button
              className="grow"
              size="sm"
              variant="tertiary"
              isDisabled={blocked || !view}
              onPress={() => view?.inspectNeckline(item.id, true)}
            >
              Side detail
            </Button>
          </div>
          <div className="row between">
            <Label>Strap spacing</Label>
            <small>
              {spacing === 0
                ? "Auto"
                : Math.abs(spacing) +
                  " mm " +
                  (spacing < 0 ? "in" : "out") +
                  " per side"}
            </small>
          </div>
          <Range
            label="Strap spacing"
            value={spacing}
            min={-8}
            max={12}
            change={setSpacing}
          />
          <p>
            Rebuild the collar, straps and jewelry from the original dress.
            Replaces their shape and weights. Keeps your bodice and skirt.
          </p>
          <div className="row gap">
            <Button
              className="grow"
              size="sm"
              variant="secondary"
              isDisabled={blocked || finishes.dirty}
              onPress={() =>
                run({ type: "neckline", id: item.id, offset: spacing })
              }
            >
              Refit neckline
            </Button>
            <Button
              size="sm"
              variant="ghost"
              isDisabled={spacing === 0}
              onPress={() => setSpacing(0)}
            >
              Auto
            </Button>
          </div>
        </div>
      )}
      <div className="section">
        <h3>
          <Shirt />
          Shape &amp; fit
        </h3>
        {!item.fit && (
          <>
            <div className="row gap">
              <Button
                size="sm"
                className="grow"
                variant={!dress ? "primary" : "secondary"}
                onPress={() => setDress(false)}
              >
                General
              </Button>
              <Button
                size="sm"
                className="grow"
                variant={dress ? "primary" : "secondary"}
                onPress={() => setDress(true)}
              >
                Dress
              </Button>
            </div>
            {dressMode && (
              <Checkbox
                isSelected={auto}
                onChange={align}
                aria-label="Auto-place at shoulders"
              >
                <Checkbox.Content>
                  <Checkbox.Control>
                    <Checkbox.Indicator />
                  </Checkbox.Control>
                  <Label>Auto-place at shoulders</Label>
                </Checkbox.Content>
              </Checkbox>
            )}
          </>
        )}
        <p>
          {dressMode
            ? auto
              ? "For upright, flared dresses without sleeves. Align the bodice, fit the skirt and add movement in one step."
              : "Fit an open dress at its current height. Keep the waist centred around the body."
            : item.fit
              ? "Hug body draws loose fabric in. Correct clipping pushes tight spots out. Both keep your painted weights."
              : "Line up the garment first. Fitting brings fabric toward the skin and corrects tight spots."}
        </p>
        <Tooltip delay={250}>
          <Button
            size="sm"
            variant={item.fit ? "secondary" : "primary"}
            isDisabled={blocked}
            onPress={() =>
              solve(
                dressMode ? (auto ? "dress" : "dressPlaced") : "conform",
                range,
              )
            }
          >
            {item.fit ? "Hug body" : "Fit to body"}
          </Button>
          <Tooltip.Content className="tip">
            {dressMode
              ? "The bodice follows the torso. The skirt follows the hips and legs. Play a clip and brush any tight spots."
              : "Pull nearby fabric toward the body. Frozen points stay fixed and painted weights are preserved."}
          </Tooltip.Content>
        </Tooltip>
        {!dressMode && (
          <Tooltip delay={250}>
            <Button
              size="sm"
              variant="secondary"
              isDisabled={blocked}
              onPress={() => solve("fit", range)}
            >
              Correct clipping
            </Button>
            <Tooltip.Content className="tip">
              Push tight spots away from the skin without pulling loose parts
              inward.
            </Tooltip.Content>
          </Tooltip>
        )}
        <Button
          size="sm"
          variant="secondary"
          isDisabled={blocked}
          onPress={brush}
        >
          <Paintbrush />
          Sculpt, weights &amp; fabric
        </Button>
      </div>
      {item.weighted && (
        <div className="section">
          <h3>
            <Activity /> Clipping in motion
          </h3>
          <p>
            {motion
              ? "Reduce clipping adjusts the shape. Adapt weights keeps the shape and changes how the garment moves."
              : "Choose a clip in the timeline to check the garment in motion."}
          </p>
          <div className="row tabs">
            <Button
              variant="secondary"
              size="sm"
              isDisabled={blocked || !motion || finishes.dirty}
              onPress={() => run({ type: "scan", id: item.id })}
            >
              Scan motion
            </Button>
            <Tooltip delay={250}>
              <Button
                variant="primary"
                size="sm"
                isDisabled={blocked || !motion || finishes.dirty}
                onPress={() => solve("refine", range)}
              >
                Reduce clipping
              </Button>
              <Tooltip.Content className="tip">
                Look for small local edits, then check every frame of the clip.
                Frozen points and rigid parts stay fixed. Undo restores the
                previous shape.
              </Tooltip.Content>
            </Tooltip>
          </div>
          <Tooltip delay={250}>
            <Button
              size="sm"
              variant="secondary"
              isDisabled={blocked || !motion || finishes.dirty}
              onPress={() => solve("adaptWeights", range)}
            >
              <Bone /> Adapt weights
            </Button>
            <Tooltip.Content className="tip">
              Adjust existing bone weights near moving contact points. Locked,
              frozen and fabric-painted points stay fixed. Only applies if the
              full clip check improves. Undo restores the previous weights.
            </Tooltip.Content>
          </Tooltip>
          {report && view && (
            <Findings
              report={report}
              item={item}
              view={view}
              enabled={enabled}
              brush={brush}
            />
          )}
          <small>
            Bone motion only. Check fabric simulation and other layers
            separately.
          </small>
        </div>
      )}
      {(item.weighted || item.masked) && (
        <div className="section">
          <h3>
            <UserRound />
            Body visibility {item.masked && " · Masked"}
          </h3>
          <p>
            {item.masked
              ? "Check this mask after a change of body, fit or motion. Hiding this layer turns its mask off."
              : "For close-fitting, opaque clothing, review the covered skin in the reference pose. Check cutouts before applying."}
          </p>
          <div className="row gap" style={{ flexWrap: "wrap" }}>
            <Button
              size="sm"
              isDisabled={blocked || !item.weighted}
              variant="secondary"
              onPress={() =>
                run({
                  type: "reviewMask",
                  id: item.id,
                  automatic: true,
                  fitted: true,
                })
              }
            >
              Fitted areas
            </Button>
            <Button
              size="sm"
              isDisabled={blocked || !motion || !item.weighted}
              variant="secondary"
              onPress={() =>
                run({ type: "reviewMask", id: item.id, automatic: true })
              }
            >
              Check clip
            </Button>
            <Button
              size="sm"
              isDisabled={blocked}
              variant="tertiary"
              onPress={() =>
                run({ type: "reviewMask", id: item.id, automatic: false })
              }
            >
              {item.masked ? "Edit mask" : "Paint mask"}
            </Button>
          </div>
          <small>
            {motion
              ? "Check clip keeps only areas covered in every frame."
              : "Choose a motion to check coverage across a clip."}{" "}
            Masks affect the preview and Unreal export. The source body stays
            intact.
          </small>
        </div>
      )}
      <div className="section">
        <h3>
          <Activity />
          Follow the body
        </h3>
        {!!item.movement && (
          <p>
            Fabric map · {item.movement.toLocaleString()} points. Use the
            timeline to compare with bone motion. Scan checks bones only.
          </p>
        )}
        <p>
          {item.weighted
            ? "Play a clip to check folds and adjust the influence of individual bones with the brush."
            : "Copy bone movement from the body so the garment follows your character."}
        </p>
        <Tooltip delay={250}>
          <Button
            size="sm"
            variant={item.fit && !item.weighted ? "primary" : "secondary"}
            isDisabled={blocked}
            onPress={() => solve("transfer", range)}
          >
            Transfer weights
          </Button>
          <Tooltip.Content className="tip">
            Match nearby body points and spread their bone influences along the
            fabric. Repeating this replaces painted weights.
          </Tooltip.Content>
        </Tooltip>
        <Button size="sm" variant="ghost" onPress={() => more(!advanced)}>
          Transfer distance · {range} mm{" "}
          {advanced ? <ChevronUp /> : <ChevronDown />}
        </Button>
        {advanced && (
          <>
            <p>
              Maximum distance from a body surface for copying weights directly.
              Increase it for loose fabric. Too high can attach sleeves to the
              torso.
            </p>
            <Range
              label="Transfer distance"
              value={range}
              min={1}
              max={300}
              change={setRange}
            />
          </>
        )}
        {item.weighted && (
          <div className="row">
            <Tooltip>
              <Button
                isDisabled={blocked}
                variant="tertiary"
                size="sm"
                onPress={() => solve("smooth", range)}
              >
                Smooth
              </Button>
              <Tooltip.Content className="tip">
                Soften sharp changes in bone weights across neighbouring points.
              </Tooltip.Content>
            </Tooltip>
          </div>
        )}
      </div>
    </>
  );
}

function Findings({
  report,
  item,
  view,
  enabled,
  brush,
}: {
  report: Report;
  item: Piece;
  view: Viewport;
  enabled: boolean;
  brush: () => void;
}) {
  const { frames, worst, peak, fold } = report;
  const panel = useRef<HTMLDivElement>(null);
  const [sample, choose] = useState<{ index: number; metric: Metric }>({
    index: worst,
    metric: frames[worst].depth > 0 ? "depth" : "crossings",
  });
  useEffect(() => {
    choose({
      index: report.worst,
      metric: report.frames[report.worst].depth > 0 ? "depth" : "crossings",
    });
    panel.current?.scrollIntoView({ block: "nearest" });
  }, [report]);
  const { metric, index } = frames[sample.index]
    ? sample
    : { index: worst, metric: "crossings" as const };
  const f = frames[index];
  const most = mostCrossings(report);
  const last = frames.length - 1;
  const { affected, previous, next } = clippingFrames(report, index);
  const active = enabled && item.visible;
  const issue = metrics[metric].issue;
  const jump = (n: number, key: Metric, reference = false) => {
    if (!active) return;
    choose({ index: n, metric: key });
    view.locateIssue(item, report, n, metrics[key].issue, reference);
  };
  const marked =
    issue === "contact"
      ? f.focus || f.marks.length
      : issue === "stretch"
        ? f.edge
        : f.fold;
  const max = frames.reduce((top, frame) => Math.max(top, frame[metric]), 1e-8);
  const x = (i: number) => (100 * i) / Math.max(1, last);
  return (
    <div className="stack findings" ref={panel}>
      <h3>
        {affected} of {frames.length} frames with body clipping
      </h3>
      {!item.visible && <p>Show this garment to locate a finding.</p>}
      <div className="row tabs">
        {(
          [
            ["depth", worst, frames[worst].depth, "Deepest"],
            ["crossings", most, frames[most].crossings, "Most crossings"],
            ["stretch", peak, frames[peak].edge, "Stretch"],
            ["self", fold, frames[fold].fold, "Folds"],
          ] as const
        ).map(([key, target, available, label]) => (
          <Button
            key={key}
            size="sm"
            variant={key === metric ? "primary" : "secondary"}
            aria-pressed={key === metric}
            isDisabled={!active || !available}
            onPress={() => jump(target, key)}
          >
            {label} · {metrics[key].format(frames[target][key])}
          </Button>
        ))}
      </div>
      <div className="row between">
        <small>{metrics[metric].label}</small>
        <strong>Frame {index}</strong>
      </div>
      {last > 0 && (
        <>
          <svg
            viewBox="0 0 100 30"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            <polyline
              points={frames
                .map((r, i) => x(i) + "," + (28 - (r[metric] * 26) / max))
                .join(" ")}
              fill="none"
              stroke="#fd9674"
              strokeWidth="1.5"
              vectorEffect="non-scaling-stroke"
            />
            <line
              x1={x(index)}
              y1={0}
              x2={x(index)}
              y2={30}
              stroke="currentColor"
              vectorEffect="non-scaling-stroke"
            />
          </svg>
          <Range
            value={index}
            min={0}
            max={last}
            label="Review frame"
            change={(n) => jump(n, metric)}
          />
        </>
      )}
      {affected > 0 && last > 0 && (
        <div className="row between">
          <Tool
            label="Previous frame with body clipping"
            disabled={!active || (previous === index && issue === "contact")}
            onPress={() =>
              jump(previous, issue === "contact" ? metric : "crossings")
            }
          >
            <ChevronLeft />
          </Tool>
          <small>Skip clear frames</small>
          <Tool
            label="Next frame with body clipping"
            disabled={!active || (next === index && issue === "contact")}
            onPress={() =>
              jump(next, issue === "contact" ? metric : "crossings")
            }
          >
            <ChevronRight />
          </Tool>
        </div>
      )}
      <p>
        {f.crossings.toLocaleString()} crossing pairs · {f.depth.toFixed(2)} mm
        depth · {f.stretch.toFixed(2)}× stretch · {f.self.toLocaleString()}{" "}
        self-intersections
      </p>
      <small>
        {issue === "stretch"
          ? f.edge
            ? "The highlighted edge stretches most in this frame."
            : "No stretched edge was marked here."
          : issue === "fold"
            ? f.fold
              ? "The two marked faces intersect each other."
              : "No intersecting faces were marked here."
            : f.partial
              ? "Only a sample of crossing faces is marked."
              : marked
                ? "Red marks show where the body clips through the garment."
                : "No body crossing found here."}{" "}
        {f.unknown > 0 && f.unknown + " uncertain samples."} Bone motion only.
      </small>
      <div className="row tabs">
        <Button
          size="sm"
          variant="secondary"
          isDisabled={!active}
          onPress={() => jump(index, metric)}
        >
          Show pose
        </Button>
        <Button
          size="sm"
          variant="secondary"
          isDisabled={!active || !marked}
          onPress={() => jump(index, metric, true)}
        >
          Find in reference
        </Button>
      </div>
      <Button
        size="sm"
        variant="primary"
        isDisabled={!active || !marked}
        onPress={() => {
          jump(index, metric, true);
          brush();
        }}
      >
        Sculpt here
      </Button>
      <small>
        The marks refer to the scanned pose. Moving the timeline clears them.
        Scan again after an edit.
      </small>
    </div>
  );
}
