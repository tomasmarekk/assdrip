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
import { placementNumber, validPlacement, type Mode } from "./placement";
import { useRef, useEffect, useState, type ReactNode } from "react";
import {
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
          <small
            data-fps={time.playing ? time.rate : 0}
            title={
              time.playing && time.rate
                ? time.rate + " FPS · Live preview"
                : "Clip frame rate"
            }
          >
            {clip.fps.toFixed(0) + " fps"}
          </small>
        </>
      )}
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
    <input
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
  transferFailure,
  clearFailure,
}: {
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
  run: (a: Action) => void;
  report?: Report;
}) {
  const [range, setRange] = useState(60);
  const [transferRadius, radius] = useState(85);
  const [spacing, setSpacing] = useState(0);
  useEffect(() => setSpacing(0), [item.id]);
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
  const [tab, openTab] = useState<
    | "Fit"
    | "Materials"
    | "Layers"
    | "Body visibility"
    | "Scan motion"
    | "Follow the body"
  >("Fit");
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
  const scan = () => {
    openTab("Scan motion");
    run({ type: "scan", id: item.id });
  };
  const finishes = useMaterials(item, view);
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
              finishes.dirty ||
              !item.visible ||
              (t === "Materials" && !item.materials.length))
          }
          onPress={() => {
            cancelName();
            openTab(t);
          }}
        >
          {t}
        </Button>
      ))}
    </div>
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
          tab === "Materials" ? (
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
                ? "Inspector  /  " + role
                : item.name
        }
      >
        <Tool
          label="Layer actions"
          active={menu}
          onPress={() => showMenu(!menu)}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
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
      <div key={tab} className="panelScroll" data-tab={tab}>
        {summary && tabs}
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
            <div className="row fitStatus">
              <Badge tone={item.weighted ? "success" : "neutral"}>
                {item.weighted ? "Weighted" : item.fit ? "Fitted" : "Imported"}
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
            {item.visible && (
              <>
                <h3>Fit and movement</h3>
                <div className="fitActions">
                  <PanelAction
                    icon={<Move3D />}
                    title={item.fit ? "Adjust the fit" : "Guided fit"}
                    subtitle={
                      item.frozen
                        ? "Unfreeze points to reposition"
                        : "Placement and clearance"
                    }
                    isDisabled={
                      blocked || !canFit || (item.fit && !!item.frozen)
                    }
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
                          : "Review the skin mask"
                    }
                    isDisabled={blocked || (!item.weighted && !item.masked)}
                    onPress={() => openTab("Body visibility")}
                  />
                </div>
                <hr />
                <h3>Inspect</h3>
                <DetailPanel
                  key={item.id + "@" + item.revision}
                  item={item}
                  view={view}
                  disabled={blocked}
                  run={run}
                />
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
                                    value={placement[field]?.[i] ?? 1}
                                    change={(v) => {
                                      const next = structuredClone(placement);
                                      (next[field] ??= [1, 1, 1])[i] = v;
                                      setPlacement(next);
                                    }}
                                  />
                                </label>
                              ))}
                            </div>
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
            {item.neckline && item.fit && item.weighted && (
              <div className="section">
                <h3>
                  <Shirt /> Collar &amp; straps
                </h3>
                <div className="row gap">
                  <Button
                    className="grow"
                    size="sm"
                    variant="secondary"
                    isDisabled={blocked || !view}
                    onPress={() => view?.inspectNeckline(item.id, false)}
                  >
                    Front detail
                  </Button>
                  <Button
                    className="grow"
                    size="sm"
                    variant="secondary"
                    isDisabled={blocked || !view}
                    onPress={() => view?.inspectNeckline(item.id, true)}
                  >
                    Side detail
                  </Button>
                </div>
                <div className="row between">
                  <span>Strap spacing</span>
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
                  Rebuild the collar, straps and jewelry from the original
                  dress. Replaces their shape and weights. Keeps your bodice and
                  skirt.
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
        {tab === "Scan motion" && item.weighted && (
          <div className="section">
            {report && view && (
              <Findings
                report={report}
                item={item}
                view={view}
                enabled={enabled}
                brush={brush}
              />
            )}
            <details open={!report}>
              <summary>Scan and repair</summary>
              <div className="stack">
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
                  <Tooltip
                    delay={250}
                    content={
                      <>
                        Look for small local edits, then check every frame of
                        the clip. Frozen points and rigid parts stay fixed. Undo
                        restores the previous shape.
                      </>
                    }
                  >
                    <Button
                      variant="primary"
                      size="sm"
                      isDisabled={blocked || !motion || finishes.dirty}
                      onPress={() => solve("refine", range)}
                    >
                      Reduce clipping
                    </Button>
                  </Tooltip>
                </div>
                <Tooltip
                  delay={250}
                  content={
                    <>
                      Adjust existing bone weights near moving contact points.
                      Locked, frozen and fabric-painted points stay fixed. Only
                      applies if the full clip check improves. Undo restores the
                      previous weights.
                    </>
                  }
                >
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={blocked || !motion || finishes.dirty}
                    onPress={() => solve("adaptWeights", range)}
                  >
                    <Bone /> Adapt weights
                  </Button>
                </Tooltip>
                <small>
                  Bone motion only. Check fabric simulation and other layers
                  separately.
                </small>
              </div>
            </details>
          </div>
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
              onPress={scan}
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
  // Bucket long clips by peak, so even one bad frame stays visible.
  const bins = Math.min(96, frames.length);
  const x = (i: number) => ((i + 0.5) * 100) / bins;
  const bin = (i: number) => Math.floor((i * bins) / frames.length);
  const peaks = new Array<number>(bins).fill(0);
  frames.forEach((frame, i) => {
    const k = bin(i);
    peaks[k] = Math.max(peaks[k], frame[metric]);
  });
  return (
    <div className="stack findings" ref={panel}>
      <h3>
        {affected} of {frames.length} frames with body clipping
      </h3>
      {!item.visible && <p>Show this garment to locate a finding.</p>}
      <div className="segments metrics">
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
            variant="ghost"
            aria-pressed={key === metric}
            isDisabled={!active || !available}
            onPress={() => jump(target, key)}
          >
            {label}
          </Button>
        ))}
      </div>
      <div className="row between">
        <small>{metrics[metric].label}</small>
        <strong>{metrics[metric].format(f[metric])}</strong>
      </div>
      {last > 0 && (
        <>
          <svg
            viewBox="0 0 100 30"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            {peaks.map((v, i) => (
              <line
                key={i}
                x1={x(i)}
                x2={x(i)}
                y1={28}
                y2={27 - (v * 25) / max}
                strokeWidth={Math.min(1, 65 / bins)}
                stroke={
                  i === bin(index)
                    ? "currentColor"
                    : v >= 0.65 * max
                      ? "#f8bc29"
                      : "#818184"
                }
              />
            ))}
          </svg>
          <div className="row between">
            <small>Review frame</small>
            <span>
              {index} / {last}
            </span>
          </div>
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
