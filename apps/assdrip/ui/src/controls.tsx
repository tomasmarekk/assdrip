import { NecklinePanel } from "./neckline-panel";
import { LayerThumb } from "./layers";
import { PanelHeading, PanelAction } from "./panels";
import {
  Button,
  Badge,
  Switch,
  Checkbox,
  Dialog as StudioDialog,
  IconButton,
  Slider,
  Tooltip,
  Input,
} from "@assdrip/ui";
import { DetailPanel } from "./detail-panel";
import { LayerPanel } from "./layering";
import { shortcut, clipFrame } from "./session";
import { MaterialEditor, useMaterials } from "./material-editor";
import { placementText, validPlacement, type Mode } from "./placement";
import {
  useRef,
  useEffect,
  useLayoutEffect,
  useState,
  type ReactNode,
} from "react";
import {
  Grid2x2,
  Move3D,
  Rotate3D,
  Scaling,
  ChevronDown,
  ChevronUp,
  Paintbrush,
  ChevronLeft,
  ChevronRight,
  Pause,
  Play,
  Repeat,
  PersonStanding,
  Activity,
  Bone,
  Waves,
  Shirt,
  SlidersHorizontal,
  Plus,
  Layers3,
  Palette,
  Ellipsis,
  Info,
  RotateCcw,
  Trash2,
  ArrowUp,
  ArrowDown,
  ScanEye,
  TriangleAlert,
} from "lucide-react";
import {
  type Clip,
  type Report,
  type Piece,
  type Placement,
  type Action,
} from "./api";
import type { Time, Viewport } from "./viewport";
import { ScanPanel } from "./scan-panel";
import { referenceStatus } from "./findings";
import { StackPanel, type StackStatus } from "./stack-panel";
import { fittedStack } from "./stack-check";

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
    <Tooltip content={label}>
      <IconButton
        aria-label={label}
        isActive={active}
        isDisabled={disabled}
        onPress={onPress}
      >
        {children}
      </IconButton>
    </Tooltip>
  );
}
export function Dialog({
  icon,
  title,
  children,
  close,
}: {
  icon?: ReactNode;
  title: string;
  children: ReactNode;
  close: () => void;
}) {
  return (
    <StudioDialog
      className="dialog"
      title={
        <>
          {icon && <span className="tileIcon">{icon}</span>}
          {title}
        </>
      }
      isOpen
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <div className="dialog-scroll">{children}</div>
    </StudioDialog>
  );
}
export function Range({
  disabled = false,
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
  disabled?: boolean;
  label: string;
  change: (n: number) => void;
}) {
  return (
    <Slider
      isDisabled={disabled}
      className="range"
      aria-label={label}
      minValue={min}
      maxValue={max}
      step={step}
      value={value}
      onChange={(v) => change(Number(v))}
    />
  );
}
function FabricSwitch({
  view,
  active,
  disabled,
  hasFabric,
  setupFabric,
}: {
  view?: Viewport;
  active: boolean;
  disabled: boolean;
  hasFabric: boolean;
  setupFabric?: () => void;
}) {
  const hint = hasFabric
    ? active
      ? "Show bone motion only. Pause to compare the same frame."
      : "Preview movement on painted areas. Pinned points follow bones only."
    : setupFabric
      ? "All visible layers are pinned. Open Brush → Fabric to paint movement on the selected layer."
      : "Select a visible weighted layer and paint movement in Brush → Fabric.";
  return (
    <Tooltip delay={400} content={hint}>
      <Button
        size="sm"
        className="fabric-toggle"
        isDisabled={disabled || (!hasFabric && !setupFabric)}
        aria-label={hasFabric ? "Fabric preview" : "Set up fabric movement"}
        aria-description={hint}
        aria-pressed={hasFabric ? active : undefined}
        variant="secondary"
        onPress={hasFabric ? () => view?.toggleFabric() : setupFabric}
      >
        <Waves />
        <span>{active ? "Fabric on" : "Fabric off"}</span>
      </Button>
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
        {value === null ? (
          <>
            <PersonStanding />
            Reference
          </>
        ) : (
          value + " / " + last
        )}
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

export function FrameRate({
  time,
  clip,
  labels = false,
}: {
  time: Time;
  clip: Clip;
  labels?: boolean;
}) {
  const source = clip.fps.toFixed(0) + " fps";
  const rate = time.playing ? time.rate : 0;
  const live = rate ? rate + " fps" : "…";
  return (
    <small
      data-fps={rate}
      title={time.playing ? "Live preview · Clip " + source : "Clip frame rate"}
    >
      {time.playing
        ? (labels ? "Preview " : "") + live
        : (labels ? "Clip " : "") + source}
    </small>
  );
}

export function Timeline({
  view,
  clip,
  hasFabric,
  hasGarments,
  chooseMotion,
  setupFabric,
  choose,
  disabled,
}: {
  view?: Viewport;
  clip?: Clip | null;
  hasFabric: boolean;
  hasGarments: boolean;
  chooseMotion: () => void;
  setupFabric?: () => void;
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
  const speed = view?.speed ?? 1,
    loop = view?.loop ?? true;
  useEffect(() => view?.watchTime(tick), [view]);
  const frame = Math.round(time.frame),
    last = clip ? clip.frames - 1 : 0;
  return (
    <footer className="timeline" inert={disabled}>
      <Button
        size="sm"
        variant="secondary"
        onPress={choose}
        className="clip-name"
      >
        <Activity />
        <span>{clip?.name ?? "Motion library"}</span>
        <ChevronDown />
      </Button>
      <div className="divider" />
      <div className="row gap">
        <Tool
          active={time.reference}
          label="Reference pose"
          disabled={!clip || disabled}
          onPress={() => view?.seek(null)}
        >
          <PersonStanding />
        </Tool>
        <Tool
          disabled={!clip || disabled}
          label="Previous frame"
          onPress={() => view?.seek(frame - 1)}
        >
          <ChevronLeft />
        </Tool>
        <IconButton
          variant="circle"
          isDisabled={!clip || disabled}
          aria-label={time.playing ? "Pause" : "Play"}
          onPress={() => view?.toggle()}
        >
          {time.playing ? <Pause fill="currentColor" /> : <Play />}
        </IconButton>
        <Tool
          disabled={!clip || disabled}
          label="Next frame"
          onPress={() => view?.seek(frame + 1)}
        >
          <ChevronRight />
        </Tool>
        <Tool
          label="Loop"
          disabled={!clip || disabled}
          active={loop}
          onPress={() => {
            view?.playback(speed, !loop);
          }}
        >
          <Repeat />
        </Tool>
      </div>
      {clip && hasGarments && (
        <FabricSwitch
          view={view}
          active={hasFabric && time.fabric}
          hasFabric={hasFabric}
          setupFabric={setupFabric}
          disabled={disabled}
        />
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
            No clip connected. Add a compatible animation to play or scan
            motion.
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
        <Button
          className="chooseMotion"
          size="sm"
          variant="secondary"
          onPress={chooseMotion}
        >
          <Plus /> Choose motion
        </Button>
      )}
      {clip && (
        <>
          <Button
            variant="ghost"
            size="sm"
            onPress={() => {
              const s = speed === 2 ? 0.25 : speed * 2;
              view?.playback(s, loop);
            }}
          >
            {speed}×<ChevronDown />
          </Button>
          <FrameRate time={time} clip={clip} />
        </>
      )}
    </footer>
  );
}
export function Decimal({
  value,
  change,
  scale = false,
  padded = false,
  disabled = false,
  label,
}: {
  value: number;
  change: (n: number) => void;
  scale?: boolean;
  padded?: boolean;
  disabled?: boolean;
  label?: string;
}) {
  const resting =
    padded && Number(value.toFixed(3)) === value
      ? value.toFixed(3)
      : placementText(value, scale);
  const [draft, setDraft] = useState<{ value: number; text: string }>();
  const input = useRef<HTMLInputElement>(null);
  const focused = !!draft;
  // Select once, after React replaces the compact label with the precise
  // value. Subsequent keystrokes must keep the user's selection and caret.
  useLayoutEffect(() => {
    if (focused) input.current?.select();
  }, [focused]);
  return (
    <input
      ref={input}
      inputMode="decimal"
      aria-label={label}
      title={String(value)}
      disabled={disabled}
      value={
        draft ? (draft.value === value ? draft.text : String(value)) : resting
      }
      onFocus={() => setDraft({ value, text: String(value) })}
      onChange={(e) => {
        const v = e.currentTarget.value;
        if (!/^-?\d*(?:[.,]\d*)?$/.test(v)) return;
        const n = Number(v.replace(",", "."));
        const valid = v !== "" && Number.isFinite(n);
        setDraft({ value: valid ? n : value, text: v });
        if (valid && n !== value) change(n);
      }}
      onBlur={() => setDraft(undefined)}
    />
  );
}

const axisNames = {
  translation_mm: ["Side", "Height", "Depth"],
  degrees: ["Tilt", "Turn", "Roll"],
  factors: ["Local", "Local", "Local"],
};

export function PlacementAxes({
  field,
  shown,
  placement,
  change,
  disabled,
}: {
  field: keyof typeof axisNames;
  shown: Placement;
  placement: Placement;
  change: (p: Placement) => void;
  disabled?: boolean;
}) {
  const unit =
    field === "translation_mm"
      ? "position in millimetres"
      : field === "degrees"
        ? "rotation in degrees"
        : "axis scale";
  return (
    <div className="axes placementAxes">
      {["X", "Y", "Z"].map((axis, i) => (
        <label key={axis} className="py-field axis">
          <span>
            {axis} <em>{axisNames[field][i]}</em>
          </span>
          <Decimal
            label={axis + " " + axisNames[field][i] + " " + unit}
            disabled={disabled}
            scale={field === "factors"}
            value={shown[field]?.[i] ?? 1}
            change={(v) => {
              const next = structuredClone(placement);
              (next[field] ??= [1, 1, 1])[i] = v;
              change(next);
            }}
          />
        </label>
      ))}
    </div>
  );
}
export function Inspector({
  justFitted,
  fitCheck,
  dismissFit,
  coverageChanged,
  adjust,
  isolated,
  toggleIsolation,
  remove,
  saveCopy,
  canFit,
  toggleSpacing,
  pieces,
  previewSpacing,
  item,
  view,
  enabled,
  brush,
  fabricTarget,
  motion,
  solve,
  run,
  report,
  scanProgress,
  stackStatus,
  stale,
  transferFailure,
  clearFailure,
}: {
  justFitted: boolean;
  fitCheck?: unknown;
  dismissFit: () => void;
  coverageChanged: boolean;
  transferFailure?: string;
  clearFailure: () => void;
  adjust: () => void;
  isolated: boolean;
  toggleIsolation: () => void;
  remove: () => void;
  saveCopy: () => void;
  canFit: boolean;
  toggleSpacing: () => void;
  pieces: Piece[];
  previewSpacing: boolean;
  item: Piece;
  view?: Viewport;
  enabled: boolean;
  brush: () => void;
  fabricTarget: (id?: string) => void;
  motion?: Clip | null;
  solve: (mode: string, distance: number) => void;
  run: (a: Action) => Promise<boolean | undefined>;
  report?: Report;
  stackStatus: StackStatus;
  scanProgress?: number;
  stale?: boolean;
}) {
  const [range, setRange] = useState(60);
  const [transferRadius, radius] = useState(85);
  const [placement, setPlacement] = useState<Placement>(item.placement);
  const [name, setName] = useState(item.name);
  useEffect(() => {
    setPlacement(item.placement);
  }, [item.id, item.revision]);
  useEffect(() => {
    setName(item.name);
  }, [item.id, item.name]);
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
  const [tab, openTab] = useState<
    | "Neckline"
    | "Mesh detail"
    | "Fit"
    | "Materials"
    | "Layers"
    | "Body visibility"
    | "Check outfit"
    | "Scan motion"
    | "Follow the body"
  >("Fit");
  const editable =
    tab !== "Mesh detail" && enabled && item.visible && !item.fit;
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
  const [rename, renaming] = useState(false);

  const [menu, showMenu] = useState(false);
  const index = pieces.findIndex((p) => p.id === item.id);
  const layer =
    index === pieces.length - 1
      ? "Outer layer"
      : index === 0
        ? "Inner layer"
        : "Middle layer";
  const back = () => openTab("Fit");
  const finishes = useMaterials(item, view);
  const [leaving, leave] = useState<"Fit" | "Layers">();
  const invalidMaterial = finishes.invalid !== undefined;
  const role =
    tab === "Fit"
      ? layer
      : tab === "Materials"
        ? invalidMaterial
          ? "Materials"
          : finishes.edited
            ? finishes.edited +
              (finishes.edited === 1 ? " slot edited" : " slots edited")
            : item.materials.length +
              (item.materials.length === 1
                ? " material slot"
                : " material slots")
        : "Outfit preview";
  const result = justFitted && tab === "Fit" && !menu;
  const status = referenceStatus(fitCheck);
  const summary = tab === "Fit" || tab === "Materials" || tab === "Layers";
  const triangleCount = view?.detailCount(item.id) ?? item.faces;
  // Only offer the timeline shortcut where opening the brush is safe.
  // Leaving another tab could silently discard a material or layer draft.
  useEffect(() => {
    if (
      dirty ||
      !item.visible ||
      !item.weighted ||
      tab !== "Fit" ||
      rename ||
      finishes.dirty
    )
      return;
    fabricTarget(item.id);
    return () => fabricTarget(undefined);
  }, [
    dirty,
    item.visible,
    item.id,
    item.weighted,
    tab,
    rename,
    finishes.dirty,
    fabricTarget,
  ]);
  function cancelName() {
    setName(item.name);
    renaming(false);
  }
  function applyName() {
    if (!enabled || !name.trim()) return;
    if (name.trim() !== item.name)
      run({ type: "rename", id: item.id, name: name.trim() });
    renaming(false);
  }
  const tabs = (
    <div className="segments">
      {(["Fit", "Materials", "Layers"] as const).map((t) => (
        <Button
          size="sm"
          variant="ghost"
          key={t}
          aria-pressed={t === (rename ? "Layers" : tab)}
          isDisabled={
            t !== tab &&
            (dirty ||
              invalidMaterial ||
              !enabled ||
              !item.visible ||
              (t === "Materials" && !item.materials.length))
          }
          onPress={() => {
            if (tab === "Materials" && t !== "Materials" && finishes.dirty) {
              leave(t);
              return;
            }
            cancelName();
            openTab(t);
          }}
        >
          {t}
        </Button>
      ))}
    </div>
  );
  if (
    tab === "Neckline" &&
    item.neckline &&
    item.fit &&
    item.weighted &&
    view &&
    item.visible
  )
    return (
      <NecklinePanel
        key={item.id}
        item={item}
        disabled={blocked || finishes.dirty}
        view={view}
        run={run}
        back={back}
      />
    );
  if (tab === "Mesh detail" && item.visible && view)
    return (
      <DetailPanel
        key={item.id + "@" + item.revision}
        item={item}
        view={view}
        disabled={blocked}
        run={run}
        back={back}
      />
    );
  function checkOutfit() {
    view?.clearStackMark();
    openTab("Check outfit");
    void run({
      type: "checkOutfit",
      profile: stackStatus.profile,
      pieces: fittedStack(pieces).map((p) => [p.id, p.revision]),
    });
  }
  const checkButton = item.fit && canFit && view && (
    <Button
      size="sm"
      variant="secondary"
      isDisabled={blocked || stackStatus.spacing}
      onPress={checkOutfit}
    >
      <Layers3 />
      Check outfit
    </Button>
  );
  if (tab === "Check outfit" && item.visible && item.fit && view)
    return (
      <StackPanel
        status={stackStatus}
        pieces={pieces}
        view={view}
        disabled={blocked}
        reference={reference}
        preview={previewSpacing}
        isolated={isolated}
        toggleSpacing={toggleSpacing}
        toggleIsolation={toggleIsolation}
        check={checkOutfit}
        back={back}
      />
    );
  if (tab === "Scan motion" && item.weighted && view && motion)
    return (
      <ScanPanel
        item={item}
        clip={motion}
        enabled={!blocked}
        report={report}
        view={view}
        progress={scanProgress}
        stale={stale}
        brush={brush}
        run={run}
        solve={(mode) => solve(mode, range)}
        back={back}
      />
    );
  if (tab === "Follow the body" && item.fit && !item.weighted) {
    return (
      <>
        <PanelHeading
          icon={<Bone />}
          title="Follow the body"
          subtitle={item.name + "  /  Fitted"}
        />
        <div className="panelScroll transferPanel">
          {transferFailure ? (
            <div className="infoBox caution" role="alert">
              <Info />
              <div>
                <strong>Transfer stopped</strong>
                <small>{transferFailure}</small>
              </div>
            </div>
          ) : (
            <>
              <div className="row transferStatus">
                <Badge tone="neutral">No weights</Badge>
                <small>Reference pose</small>
              </div>
              <h3>Transfer distance</h3>
            </>
          )}
          <div className="measure">
            <div className="measureField">
              Search radius<output>{transferRadius} mm</output>
            </div>
            <Range
              label="Search radius"
              value={transferRadius}
              min={1}
              max={300}
              change={radius}
            />
          </div>
          {transferFailure ? (
            <>
              <Button
                variant="secondary"
                size="sm"
                isDisabled={blocked}
                onPress={adjust}
              >
                Adjust placement
              </Button>
              <p>The existing fit has been kept.</p>
            </>
          ) : (
            <>
              <p>
                Match nearby body points and spread bone influences across the
                garment.
              </p>
              <div className="infoBox">
                <Info />
                The original mesh stays intact. Inspect the result in motion
                before exporting.
              </div>
            </>
          )}
        </div>
        <div className="panelFooter">
          <Button
            isDisabled={blocked || !canFit}
            onPress={() => solve("transfer", transferRadius)}
          >
            {transferFailure ? "Retry transfer" : "Transfer weights"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onPress={() => {
              clearFailure();
              back();
            }}
          >
            {transferFailure ? "Cancel" : "Back to inspector"}
          </Button>
        </div>
      </>
    );
  }
  if (rename)
    return (
      <>
        <PanelHeading
          icon={<Layers3 />}
          title={item.name}
          subtitle="Inspector  /  Layer order"
        />
        <div className="panelScroll orderPanel">
          {tabs}
          <h3>Name</h3>
          <Input
            value={name}
            onChange={setName}
            autoFocus
            aria-label="Garment name"
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "Enter") applyName();
              if (e.key === "Escape") {
                e.preventDefault();
                cancelName();
              }
            }}
          />
          <div className="row between">
            <h3>Stack order</h3>
            <small>
              {pieces.length - index} of {pieces.length}
            </small>
          </div>
          <div className="row gap equal">
            <Button
              variant="secondary"
              isDisabled={!enabled || index === pieces.length - 1}
              onPress={() =>
                run({ type: "moveLayer", id: item.id, down: true })
              }
            >
              Move up
            </Button>
            <Button
              variant="secondary"
              isDisabled={!enabled || index <= 0}
              onPress={() =>
                run({ type: "moveLayer", id: item.id, down: false })
              }
            >
              Move down
            </Button>
          </div>
          <Switch
            isSelected={isolated}
            isDisabled={blocked}
            onChange={toggleIsolation}
          >
            Show only
          </Switch>
          <p>Drag any layer card to reorder. Outer garments appear first.</p>
          <PanelAction
            icon={<Layers3 />}
            title="Layer spacing"
            subtitle="Preview only"
            isDisabled={blocked}
            onPress={() => {
              cancelName();
              openTab("Layers");
            }}
          />
          <Button
            variant="ghost"
            size="sm"
            isDisabled={!enabled}
            onPress={remove}
          >
            <Trash2 />
            Remove from wardrobe
          </Button>
        </div>
        <div className="panelFooter">
          <Button isDisabled={!enabled || !name.trim()} onPress={applyName}>
            Apply name
          </Button>
          <Button size="sm" variant="ghost" onPress={cancelName}>
            Cancel
          </Button>
        </div>
      </>
    );
  return (
    <>
      <PanelHeading
        icon={
          result ? (
            <Shirt />
          ) : tab === "Materials" ? (
            <Palette />
          ) : tab === "Layers" ? (
            <Layers3 />
          ) : tab === "Scan motion" ? (
            <Activity />
          ) : tab === "Body visibility" ? (
            <ScanEye />
          ) : (
            <SlidersHorizontal />
          )
        }
        title={
          summary && tab !== "Layers"
            ? item.name
            : tab === "Layers"
              ? "Layer spacing"
              : tab
        }
        subtitle={
          tab === "Layers"
            ? item.name +
              (previewSpacing ? "  /  Outfit preview" : "  /  Preview off")
            : tab === "Body visibility"
              ? item.name +
                "  /  " +
                (coverageChanged
                  ? "Review needed"
                  : item.masked
                    ? "Masked"
                    : "Weighted")
              : summary
                ? "Inspector  /  " + (result ? "Fitted" : role)
                : item.name
        }
      >
        <Tool
          label={result ? "Full inspector" : "Layer actions"}
          active={menu}
          onPress={() => (result ? dismissFit() : showMenu(!menu))}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
      {leaving && tab === "Materials" && finishes.dirty && (
        <Dialog
          icon={<Palette />}
          title="Apply material edits?"
          close={() => {
            if (enabled) leave(undefined);
          }}
        >
          <p>
            {finishes.edited === 2
              ? "Two slots have changes. Apply both together or discard this preview before continuing."
              : finishes.edited === 1
                ? "One slot has changes. Apply the edit or discard this preview before continuing."
                : finishes.edited +
                  " slots have changes. Apply all edits or discard this preview before continuing."}
          </p>
          <div className="dialogItem row pendingMaterials">
            <LayerThumb piece={item} view={view} ready={enabled} />
            <div className="grow">
              <strong>{item.name}</strong>
              <small>{finishes.changed.map((m) => m.name).join(" · ")}</small>
            </div>
          </div>
          <Button
            size="sm"
            variant="ghost"
            isDisabled={!enabled}
            onPress={() => {
              finishes.cancel();
              openTab(leaving);
              leave(undefined);
            }}
          >
            <RotateCcw />
            Discard preview
          </Button>
          <div className="dialogActions">
            <Button
              variant="secondary"
              isDisabled={!enabled}
              onPress={() => leave(undefined)}
            >
              Keep editing
            </Button>
            <Button
              isDisabled={blocked || invalidMaterial}
              onPress={async () => {
                if (await run(finishes.command())) openTab(leaving);
                leave(undefined);
              }}
            >
              Apply materials
            </Button>
          </div>
        </Dialog>
      )}
      {menu && (
        <div className="row actionMenu">
          <Tool
            label="Move layer up"
            disabled={!enabled || index === pieces.length - 1}
            onPress={() => run({ type: "moveLayer", id: item.id, down: true })}
          >
            <ArrowUp />
          </Tool>
          <Tool
            label="Move layer down"
            disabled={!enabled || index <= 0}
            onPress={() => run({ type: "moveLayer", id: item.id, down: false })}
          >
            <ArrowDown />
          </Tool>
          {tab === "Fit" && item.fit && (
            <Button
              size="sm"
              variant="ghost"
              isDisabled={!enabled}
              onPress={() => confirmReset(true)}
            >
              Start over
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            isDisabled={blocked}
            onPress={toggleIsolation}
          >
            {isolated ? "Exit isolation" : "Isolate garment"}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            isDisabled={!enabled}
            onPress={remove}
          >
            <Trash2 /> Remove
          </Button>
        </div>
      )}
      <div
        key={tab}
        className={result ? "panelScroll fitResult" : "panelScroll"}
        data-tab={tab}
      >
        {!result && summary && tabs}
        {tab === "Materials" && (
          <MaterialEditor
            inlineActions={false}
            edit={finishes}
            disabled={blocked}
          />
        )}
        {tab === "Layers" && (
          <div className="stack spacingSettings">
            <Switch isSelected={previewSpacing} onChange={toggleSpacing}>
              Layer spacing
            </Switch>
            {(!item.fit || (previewSpacing && pieces.length < 2)) && (
              <p>Fit two or more garments to preview spacing between layers.</p>
            )}
            <LayerPanel
              view={view}
              item={item}
              pieces={pieces}
              preview={previewSpacing}
              disabled={blocked}
              run={run}
            />
          </div>
        )}
        {tab === "Fit" && (
          <>
            {result ? (
              <div className="row fitStatus" role="status">
                <Badge tone={status.tone}>{status.label}</Badge>
                <small>{status.next}</small>
              </div>
            ) : (
              <>
                <div className="row fitStatus">
                  <Badge tone={item.weighted ? "success" : "neutral"}>
                    {item.weighted
                      ? "Weighted"
                      : item.fit
                        ? "Fitted"
                        : "Imported"}
                  </Badge>
                  <small>
                    {new Intl.NumberFormat("en", {
                      notation: "compact",
                      maximumFractionDigits: 1,
                    }).format(triangleCount)}{" "}
                    {triangleCount === 1 ? "triangle" : "triangles"}
                  </small>
                </div>
                <div className="row gap equal">
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={
                      blocked || pieces.filter((p) => p.visible).length <= 1
                    }
                    onPress={() => run({ type: "solo", id: item.id })}
                  >
                    Show only
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={!enabled}
                    onPress={() => {
                      setName(item.name);
                      showMenu(false);
                      renaming(true);
                    }}
                  >
                    Rename
                  </Button>
                </div>
              </>
            )}
            {item.visible && (
              <>
                {!result && <h3>Fit and movement</h3>}
                <div className="fitActions">
                  {!result && item.neckline && item.fit && item.weighted && (
                    <PanelAction
                      icon={<Shirt />}
                      title="Collar & straps"
                      subtitle="Inspect and refit the neckline"
                      isDisabled={blocked || finishes.dirty || !view}
                      onPress={() => openTab("Neckline")}
                    />
                  )}
                  <PanelAction
                    icon={<Move3D />}
                    title={item.fit ? "Adjust the fit" : "Guided fit"}
                    subtitle={
                      item.frozen
                        ? "Unfreeze points to reposition"
                        : "Placement and clearance"
                    }
                    isDisabled={blocked || (item.fit && !canFit)}
                    onPress={adjust}
                  />
                  <PanelAction
                    icon={<Paintbrush />}
                    title="Brush"
                    subtitle="Sculpt, weights and fabric"
                    isDisabled={blocked}
                    onPress={brush}
                  />
                  <PanelAction
                    icon={<ScanEye />}
                    title="Body visibility"
                    subtitle={
                      coverageChanged
                        ? "Review needed"
                        : item.masked
                          ? "Mask applied"
                          : result
                            ? "Review coverage"
                            : "Review the skin mask"
                    }
                    isDisabled={blocked || (!item.weighted && !item.masked)}
                    onPress={() => openTab("Body visibility")}
                  />
                </div>
                {result ? (
                  <>
                    {checkButton}
                    <Button
                      variant="ghost"
                      size="sm"
                      isDisabled={blocked}
                      onPress={() => {
                        dismissFit();
                        confirmReset(true);
                      }}
                    >
                      <RotateCcw />
                      Start over
                    </Button>
                  </>
                ) : (
                  <>
                    <hr />
                    <h3>Inspect</h3>
                    <section className="layerPanel">
                      <Button
                        size="sm"
                        variant="secondary"
                        className="layerPanelToggle"
                        isDisabled={blocked || !view}
                        onPress={() => openTab("Mesh detail")}
                      >
                        <Grid2x2 />
                        Mesh detail
                        <span
                          title={
                            (
                              view?.detailCount(item.id) ?? item.faces
                            ).toLocaleString("en") + " triangles"
                          }
                        >
                          {item.detail ?? 100}%
                        </span>
                      </Button>
                    </section>
                    <Button
                      className="inspectLink"
                      size="sm"
                      variant="ghost"
                      isDisabled={blocked}
                      onPress={() => openTab("Follow the body")}
                    >
                      <Bone />
                      Follow the body
                      <small>{item.weighted ? "Weighted" : "Transfer"}</small>
                    </Button>
                    <Button
                      className="inspectLink"
                      size="sm"
                      variant="ghost"
                      isDisabled={blocked}
                      onPress={() => openTab("Layers")}
                    >
                      <Layers3 />
                      Layer spacing
                      <small>{previewSpacing ? "Preview" : "Off"}</small>
                    </Button>
                    {checkButton}
                    {report && (
                      <Button
                        size="sm"
                        variant="secondary"
                        onPress={() => openTab("Scan motion")}
                      >
                        View scan results
                      </Button>
                    )}
                  </>
                )}
              </>
            )}
            <div className="stack">
              {item.warnings.map((x) => (
                <small key={x}>{x}</small>
              ))}
              {!item.visible ? (
                <Button
                  size="sm"
                  isDisabled={!enabled}
                  onPress={() =>
                    run({ type: "show", id: item.id, visible: true })
                  }
                >
                  Show garment to edit
                </Button>
              ) : item.fit ? (
                <>
                  {reset && (
                    <Dialog
                      icon={<RotateCcw />}
                      title={"Start over with " + item.name + "?"}
                      close={() => confirmReset(false)}
                    >
                      <p>
                        Restore the last placement and clear fitting, weights,
                        brush edits, fabric maps and the body mask. You can undo
                        this reset.
                      </p>
                      <div className="row dialogItem">
                        <span className="tileIcon">
                          <Shirt />
                        </span>
                        <span className="grow">
                          <strong>{item.name}</strong>
                          <small>
                            {item.weighted ? "Weighted" : "Fitted"} ·{" "}
                            {item.faces.toLocaleString("en")} triangles
                          </small>
                        </span>
                      </div>
                      <div className="infoBox">
                        <Info />
                        The imported source will stay unchanged.
                      </div>
                      <div className="dialogActions">
                        <Button
                          variant="ghost"
                          onPress={() => confirmReset(false)}
                        >
                          Keep edits
                        </Button>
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
                          Reset and reposition
                        </Button>
                      </div>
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
                      <Tooltip
                        key={m}
                        delay={300}
                        content={
                          <>
                            {label} · {key}
                          </>
                        }
                      >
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
                            <PlacementAxes
                              field={field}
                              shown={placement}
                              placement={placement}
                              change={setPlacement}
                              disabled={!enabled}
                            />
                          </div>
                        ),
                      )}
                      <div className="row between">
                        <small>Uniform scale</small>
                        <label className="py-field mini" aria-label="Scale">
                          <Decimal
                            scale
                            value={placement.scale}
                            change={(scale) =>
                              setPlacement({ ...placement, scale })
                            }
                          />
                        </label>
                      </div>
                    </>
                  )}
                  {dirty && (
                    <>
                      {!valid && (
                        <small>
                          Use a positive scale and axis factors between 0.01 and
                          100.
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
            {(!item.fit || menu) && (
              <details
                className="advancedFit"
                open={item.fit ? undefined : true}
              >
                <summary>Shape &amp; fit</summary>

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
                          <span>Auto-place at shoulders</span>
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
                  <Tooltip
                    delay={250}
                    content={
                      <>
                        {dressMode
                          ? "The bodice follows the torso. The skirt follows the hips and legs. Play a clip and brush any tight spots."
                          : "Pull nearby fabric toward the body. Frozen points stay fixed and painted weights are preserved."}
                      </>
                    }
                  >
                    <Button
                      size="sm"
                      variant={item.fit ? "secondary" : "primary"}
                      isDisabled={blocked}
                      onPress={() =>
                        solve(
                          dressMode
                            ? auto
                              ? "dress"
                              : "dressPlaced"
                            : "conform",
                          range,
                        )
                      }
                    >
                      {item.fit ? "Hug body" : "Fit to body"}
                    </Button>
                  </Tooltip>
                  {!dressMode && (
                    <Tooltip
                      delay={250}
                      content={
                        <>
                          Push tight spots away from the skin without pulling
                          loose parts inward.
                        </>
                      }
                    >
                      <Button
                        size="sm"
                        variant="secondary"
                        isDisabled={blocked}
                        onPress={() => solve("fit", range)}
                      >
                        Correct clipping
                      </Button>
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
              </details>
            )}
          </>
        )}
        {tab === "Body visibility" && coverageChanged && (
          <div className="section maskChanged">
            <div className="infoBox caution">
              <TriangleAlert />
              This layer changed after the mask was created. Recheck coverage
              before export.
            </div>
            <div className="row between summaryProperty">
              <small>Hidden faces</small>
              <span>{view?.maskCount(item.id).toLocaleString("en")}</span>
            </div>
            <PanelAction
              icon={<ScanEye />}
              title="Check clip"
              subtitle={
                motion
                  ? motion.name + "  ·  " + motion.frames + " frames"
                  : "Choose a motion on the timeline"
              }
              isDisabled={blocked || !motion || !item.weighted}
              onPress={() =>
                run({ type: "reviewMask", id: item.id, automatic: true })
              }
            />
            <PanelAction
              icon={<Paintbrush />}
              title="Edit mask"
              subtitle="Review manually"
              isDisabled={blocked}
              onPress={() =>
                run({ type: "reviewMask", id: item.id, automatic: false })
              }
            />
          </div>
        )}
        {tab === "Body visibility" &&
          !coverageChanged &&
          (item.weighted || item.masked) && (
            <div className="section maskChoices">
              <h3>Auto visibility</h3>
              <PanelAction
                icon={<ScanEye />}
                title="Fitted areas"
                subtitle="Reference pose only"
                isDisabled={blocked || !item.weighted}
                onPress={() =>
                  run({
                    type: "reviewMask",
                    id: item.id,
                    automatic: true,
                    fitted: true,
                  })
                }
              />
              <PanelAction
                icon={<Activity />}
                title="Check clip"
                subtitle={
                  motion
                    ? motion.name + "  ·  " + motion.frames + " frames"
                    : "Choose a motion on the timeline"
                }
                isDisabled={blocked || !motion || !item.weighted}
                onPress={() =>
                  run({ type: "reviewMask", id: item.id, automatic: true })
                }
              />
              <p>
                {item.masked
                  ? "Check this mask after a change of body, fit or motion. Hiding this layer turns its mask off."
                  : "Check clip keeps only areas covered in every frame. The source body stays intact."}
              </p>
              <hr />
              <h3>Manual</h3>
              <Button
                size="sm"
                isDisabled={blocked}
                variant="secondary"
                onPress={() =>
                  run({ type: "reviewMask", id: item.id, automatic: false })
                }
              >
                {item.masked ? "Edit mask" : "Paint mask"}
              </Button>
              <div className="infoBox">
                <Info />
                Review cuffs, cutouts and transparency. Masks affect the preview
                and Unreal export. Hide a layer to disable its mask.
              </div>
            </div>
          )}
        {tab === "Follow the body" && (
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
            <Tooltip
              delay={250}
              content={
                <>
                  Match nearby body points and spread their bone influences
                  along the fabric. Repeating this replaces painted weights.
                </>
              }
            >
              <Button
                size="sm"
                variant={item.fit && !item.weighted ? "primary" : "secondary"}
                isDisabled={blocked}
                onPress={() => solve("transfer", range)}
              >
                Transfer weights
              </Button>
            </Tooltip>
            <Button size="sm" variant="ghost" onPress={() => more(!advanced)}>
              Transfer distance · {range} mm{" "}
              {advanced ? <ChevronUp /> : <ChevronDown />}
            </Button>
            {advanced && (
              <>
                <p>
                  Maximum distance from a body surface for copying weights
                  directly. Increase it for loose fabric. Too high can attach
                  sleeves to the torso.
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
                <Tooltip
                  content={
                    <>
                      Soften sharp changes in bone weights across neighbouring
                      points.
                    </>
                  }
                >
                  <Button
                    isDisabled={blocked}
                    variant="secondary"
                    size="sm"
                    onPress={() => solve("smooth", range)}
                  >
                    Smooth
                  </Button>
                </Tooltip>
              </div>
            )}
          </div>
        )}
      </div>
      <div className="panelFooter">
        {tab === "Fit" ? (
          <>
            <Button
              isDisabled={blocked || !motion || !item.weighted}
              onPress={() => openTab("Scan motion")}
            >
              Scan motion
            </Button>
            <Button
              size="sm"
              variant="ghost"
              isDisabled={blocked}
              onPress={saveCopy}
            >
              Save copy
            </Button>
          </>
        ) : tab === "Materials" ? (
          <>
            <Button
              isDisabled={invalidMaterial || !finishes.dirty || blocked}
              onPress={() => run(finishes.command())}
            >
              Apply materials
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onPress={() => {
                finishes.cancel();
                back();
              }}
            >
              Discard
            </Button>
          </>
        ) : tab === "Layers" && !previewSpacing ? (
          <>
            <Button onPress={toggleSpacing}>Enable spacing</Button>
            <Button size="sm" variant="ghost" onPress={back}>
              Back
            </Button>
          </>
        ) : tab === "Body visibility" ? (
          <>
            <Button
              isDisabled={blocked || !motion || !item.weighted}
              onPress={() =>
                run({ type: "reviewMask", id: item.id, automatic: true })
              }
            >
              {coverageChanged ? "Recheck coverage" : "Check clip"}
            </Button>
            <Button size="sm" variant="ghost" onPress={back}>
              Back to inspector
            </Button>
          </>
        ) : (
          <Button onPress={back}>Back to inspector</Button>
        )}
      </div>
    </>
  );
}
