import { createPortal } from "react-dom";
import { PanelHeading, PanelAction } from "./panels";
import { LayerThumb } from "./layers";
import { Badge, Button, Select, Input, Switch } from "@assdrip/ui";
import {
  Activity,
  CircleAlert,
  Info,
  Play,
  Pause,
  Bone,
  Search,
  Crosshair,
  Undo2,
  Redo2,
  Move,
  ArrowUpFromLine,
  ArrowDownToLine,
  Waves,
  Grid2x2,
  Snowflake,
  Sun,
  Ellipsis,
  Paintbrush,
  Pin,
  Wind,
  Cable,
  Link2,
  FoldVertical,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Amount } from "./layering";
import { FabricSettings } from "./fabric-settings";
import { shortcut } from "./session";
import { Dialog, Range, Tool } from "./controls";
import type { Clip, Piece, Action, Profile } from "./api";
import type { Viewport } from "./viewport";
import { paintScale, type Options } from "./brush";
import { anchorTool, brushTool } from "./footprint";

function WeightScale({ fabric = false }: { fabric?: boolean }) {
  const draw = useCallback(
    (canvas: HTMLCanvasElement | null) => {
      if (canvas) paintScale(canvas, fabric);
    },
    [fabric],
  );
  return (
    <canvas
      aria-hidden="true"
      ref={draw}
      width={256}
      height={1}
      className="weightScale"
    />
  );
}

const sculptTools = [
  ["move", "Move", Move, "Drag fabric sideways along the camera plane."],
  [
    "inflate",
    "Inflate",
    ArrowUpFromLine,
    "Push the surface outward along its normals. Hold Shift to push in.",
  ],
  [
    "deflate",
    "Deflate",
    ArrowDownToLine,
    "Press fabric inward to reduce a bulge. Hold Shift to push out.",
  ],
  [
    "smooth",
    "Smooth",
    Waves,
    "Average nearby points to soften ridges. Switch to Relax to keep raised folds.",
  ],
  [
    "relax",
    "Relax",
    Grid2x2,
    "Even out stretched areas while preserving folds and open edges. Open edges and frozen points stay put.",
  ],
  [
    "freeze",
    "Freeze",
    Snowflake,
    "Lock edits only · Rigid stops bending. Hold Shift to release points.",
  ],
  [
    "thaw",
    "Unfreeze",
    Sun,
    "Release the cyan region to allow edits. Hold Shift to protect points.",
  ],
] as const;
const paint = [
  ["target", "Set"],
  ["add", "Add"],
  ["subtract", "Subtract"],
  ["blend", "Blend"],
];
export function BrushPanel({
  initialTool,
  stage,
  item,
  profile,
  view,
  enabled,
  run,
  close,
  preview,
  previewBrush,
  spacing,
  clip,
  visibleLayers,
  chooseMotion,
  focus,
  toggleFocus,
}: {
  initialTool: "inflate" | "loosen" | "thaw";
  stage?: HTMLElement | null;
  item: Piece;
  profile?: Profile | null;
  view?: Viewport;
  enabled: boolean;
  run: (a: Action) => void;
  close: (discard?: boolean) => void;
  preview: boolean;
  previewBrush: (show: boolean) => void;
  spacing: boolean;
  clip?: Clip | null;
  visibleLayers: number;
  chooseMotion: () => void;
  focus: boolean;
  toggleFocus?: () => void;
}) {
  const names = profile?.boneNames ?? [];
  const [opts, set] = useState<Options>({
    tool: initialTool,
    through: false,
    island: false,
    radius: 38,
    amount: view?.reviewFrame !== undefined ? 1.5 : 3,
    weight: initialTool === "loosen" ? 1 : 0.5,
    bone: Math.max(0, names.indexOf("spine_03")),
  });
  const [influences, inspect] = useState<[number, number][]>([]);
  const [query, filter] = useState("");
  const rigid = opts.tool === "rigid";
  const [mount, chooseMount] = useState(() =>
    ["spine_04", "spine_03", "spine_02", "pelvis", "head"]
      .map((joint) => names.indexOf(joint))
      .find((i) => i >= 0) ?? opts.bone,
  );
  function rigidBone(bone: number) {
    chooseMount(bone);
    set({ ...opts, bone });
  }
  const blend = opts.tool === "blend";
  const painting = paint.some(([id]) => id === opts.tool);
  const anchored = anchorTool(opts.tool);
  const fabric = anchored || opts.tool === "pin" || opts.tool === "loosen";
  const section = rigid
    ? "Rigid"
    : fabric
      ? "Fabric"
      : painting || opts.tool === "inspect"
        ? "Weights"
        : "Sculpt";
  const [playing, setPlaying] = useState(view?.time.playing ?? false);
  const [simulate, setSimulate] = useState(view?.time.fabric ?? false);
  useEffect(
    () =>
      view?.watchTime((time) => {
        setSimulate(time.fabric);
        setPlaying(time.playing);
      }),
    [view],
  );
  const [discard, askDiscard] = useState(false);
  const [paintingMap, editMap] = useState(false);
  const [confirm, ask] = useState<boolean | null>(null);
  useEffect(() => {
    ask(null);
    inspect([]);
    if (!item.weighted && section !== "Sculpt")
      set((current) => ({ ...current, tool: "inflate" }));
  }, [item.revision, item.weighted]);
  useEffect(() => {
    if (!enabled) return;
    const keys = (event: KeyboardEvent) => {
      if (document.querySelector(":popover-open, [role=dialog]")) return;
      if (
        event.defaultPrevented ||
        event.metaKey ||
        event.ctrlKey ||
        event.altKey ||
        (event.target as HTMLElement)?.closest(
          "input,textarea,[contenteditable=true]",
        )
      )
        return;
      if (confirm !== null) {
        if (event.key === "Escape") {
          event.preventDefault();
          ask(null);
        }
        return;
      }
      if (shortcut(event, "v") || (preview && event.key === "Escape")) {
        event.preventDefault();
        if (!event.repeat) previewBrush(!preview);
        return;
      }
      if (preview) return;
      if (event.code === "BracketLeft" || event.code === "BracketRight") {
        event.preventDefault();
        set((o) => ({
          ...o,
          radius: Math.min(
            150,
            Math.max(2, o.radius + (event.code === "BracketLeft" ? -3 : 3)),
          ),
        }));
      }
    };
    window.addEventListener("keydown", keys);
    return () => window.removeEventListener("keydown", keys);
  }, [enabled, preview, previewBrush, confirm]);
  const pinned = fabric && !item.movement && !paintingMap;
  const reviewing = fabric && confirm !== null;
  function preset(automatic: boolean) {
    if (item.movement && confirm !== automatic) {
      ask(automatic);
      previewBrush(false);
      return;
    }
    ask(null);
    editMap(automatic);
    run({ type: "fabric", id: item.id, automatic });
  }
  const boneHints: Record<string, string> = {
    spine_01: "Lower back",
    spine_02: "Mid spine",
    spine_03: "Chest",
    head: "Head",
    pelvis: "Hips",
    thigh_l: "Left leg",
    thigh_r: "Right leg",
  };
  const search = query.trim().toLowerCase();
  const choices = names
    .map((name, i) => ({ name, i }))
    .filter(({ name }) => name.toLowerCase().includes(search));
  function target(bone: number, weight = 0.8) {
    filter("");
    set({ ...opts, tool: "target", bone, weight });
  }
  const weightLegend = (
    <div className="paintLegend">
      <WeightScale />
      <div className="row between">
        <small>0%</small>
        <small>100%</small>
      </div>
    </div>
  );
  useEffect(() => {
    if (!enabled || !view || !item.visible || reviewing) return;
    if (preview) {
      view.previewBrush();
      return;
    }
    // Playback is a reversible review, never an implicit Done.
    return view.brush(
      item,
      opts,
      run,
      close,
      () => previewBrush(true),
      inspect,
      focus,
    );
  }, [view, item, opts, enabled, focus, preview, previewBrush, reviewing]);
  const buttons = (list: string[][]) => (
    <div className={fabric ? "fabricTools" : "row tabs"}>
      {list.map(([tool, label]) => (
        <Button
          key={tool}
          aria-pressed={tool === opts.tool}
          size="sm"
          isDisabled={!enabled}
          variant={tool === opts.tool ? "primary" : "secondary"}
          onPress={() => {
            if (fabric) {
              editMap(true);
              ask(null);
            }
            set({
              ...opts,
              tool,
              ...(anchorTool(tool)
                ? { through: false, island: false, weight: 1 }
                : {}),
            });
          }}
        >
          {fabric &&
            (tool === "loosen" ? (
              <Wind />
            ) : tool === "pin" ? (
              <Pin />
            ) : tool === "cord" ? (
              <Cable />
            ) : tool === "pair" ? (
              <Link2 />
            ) : (
              <FoldVertical />
            ))}
          {label}
        </Button>
      ))}
    </div>
  );
  const targets = [
    ["pelvis", "Hips"],
    ["spine_03", "Chest"],
    ["thigh_l", "Left leg"],
    ["thigh_r", "Right leg"],
  ].filter(([bone]) => names.includes(bone));
  const simulation = (
    <Switch
      isSelected={simulate}
      isDisabled={!enabled || !item.movement || !clip}
      onChange={() => view?.toggleFabric()}
    >
      Simulate painted fabric
    </Switch>
  );
  const gravity = (
    <Amount
      label="Gravity"
      max={200}
      disabled={!enabled}
      value={item.gravity ?? 100}
      hint="Downward force in the Studio preview. 100% is Earth gravity. Pinned points stay attached at every setting."
      commit={(value) =>
        run({
          type: "gravity",
          id: item.id,
          revision: item.revision,
          value,
        })
      }
    />
  );
  const physics = (
    <div className="physicsControls">
      {simulation}
      {gravity}
      {(!item.movement || !clip) && (
        <small>
          {!item.movement
            ? "All pinned. Paint movement to enable simulation."
            : "Choose a motion to preview this map."}
        </small>
      )}
    </div>
  );
  const legend = (
    <div className="fabricLegend">
      <WeightScale fabric />
      <div className="row between">
        <small>Pinned</small>
        <small title="Up to 105 mm of swing around the supported shape. Wide hems rest on the hips and follow the knees on contact.">
          Free swing
        </small>
      </div>
    </div>
  );
  const moving = (
    <div className="row between movingPoints">
      <small>Moving points</small>
      {(item.movement ?? 0).toLocaleString("en")}
    </div>
  );
  const hemHint =
    "Gradually free the bottom 43% of the garment. Frozen points and sleeves stay attached.";
  const mapActions = (
    <div className="row equal gap mapActions">
      <Button
        variant="secondary"
        isDisabled={!enabled}
        onPress={() => preset(true)}
      >
        Loosen hem
      </Button>
      <Button
        variant="secondary"
        isDisabled={!enabled || !item.movement}
        onPress={() => preset(false)}
      >
        Clear
      </Button>
    </div>
  );
  const undoRedo = (
    <>
      <Tool
        label="Undo brush edit"
        disabled={!enabled || !item.canUndo}
        onPress={() => run({ type: "history", id: item.id, redo: false })}
      >
        <Undo2 />
      </Tool>
      <Tool
        label="Redo brush edit"
        disabled={!enabled || !item.canRedo}
        onPress={() => run({ type: "history", id: item.id, redo: true })}
      >
        <Redo2 />
      </Tool>
    </>
  );
  const history = (
    <div className="row brushHistory">
      {undoRedo}
      <small>Edit history</small>
      <kbd>Ctrl Z</kbd>
    </div>
  );
  const [more, showMore] = useState(false);
  const activeSculpt = sculptTools.find(([id]) => id === opts.tool);
  const heading = (
    <>
      {stage &&
        !preview &&
        (activeSculpt || rigid) &&
        createPortal(
          <div className="activeBrush">
            <Paintbrush />
            {rigid ? "Rigid · " + names[opts.bone] : activeSculpt?.[1]}
          </div>,
          stage,
        )}
      <PanelHeading
        title="Brush"
        icon={
          rigid ? (
            <Link2 />
          ) : fabric ? (
            <Waves />
          ) : section === "Weights" ? (
            <Bone />
          ) : (
            <Paintbrush />
          )
        }
        subtitle={
          item.name +
          "  /  " +
          (preview
            ? "Outfit preview"
            : section === "Sculpt"
              ? view?.reviewFrame !== undefined
                ? "From frame " + view.reviewFrame
                : "Reference"
              : section === "Weights"
                ? "Bone movement"
                : section)
        }
      >
        <span className="compactBrushTitle">{item.name}</span>
        <div className="row compactHistory">{undoRedo}</div>
        <Tool
          label="Brush options"
          active={more}
          onPress={() => showMore(!more)}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
      {more && section === "Weights" && painting && !preview && buttons(paint)}
      {more && (
        <div className="row actionMenu">
          {!preview && toggleFocus && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={!enabled}
              onPress={toggleFocus}
            >
              {focus ? "Show other layers" : "Hide other layers"}
            </Button>
          )}
          <Button
            size="sm"
            variant="secondary"
            isDisabled={!enabled}
            onPress={() => {
              ask(null);
              previewBrush(!preview);
              showMore(false);
            }}
          >
            {preview ? "Edit" : "Outfit preview"}
          </Button>
        </div>
      )}
    </>
  );
  const footer = (
    <div className="panelFooter">
      <Button isDisabled={!enabled} onPress={() => close()}>
        Done
      </Button>
      <Button
        size="sm"
        variant="ghost"
        isDisabled={!enabled}
        onPress={() =>
          item.canUndo || item.canRedo ? askDiscard(true) : close(true)
        }
      >
        Discard
      </Button>
      {discard && (
        <Dialog
          title="Discard this brush session?"
          icon={<Undo2 />}
          close={() => askDiscard(false)}
        >
          <p>
            All strokes since you opened the brush will be lost. Changes from
            earlier sessions are safe.
          </p>
          <div className="row dialogItem discardItem">
            <LayerThumb piece={item} view={view} ready={enabled} />
            <div className="grow">
              <strong>{item.name}</strong>
              <small>{section} · Current session</small>
            </div>
          </div>
          <div className="dialogActions">
            <Button variant="secondary" onPress={() => askDiscard(false)}>
              Keep editing
            </Button>
            <Button
              variant="danger"
              onPress={() => {
                askDiscard(false);
                close(true);
              }}
            >
              Discard strokes
            </Button>
          </div>
        </Dialog>
      )}
    </div>
  );
  const actions = (
    <div className="row gap brushView" role="group" aria-label="Brush view">
      <Button
        size="sm"
        isDisabled={!enabled}
        aria-pressed={!preview}
        variant="ghost"
        onPress={() => previewBrush(false)}
      >
        Edit
      </Button>
      <Button
        size="sm"
        isDisabled={!enabled}
        aria-pressed={preview}
        variant="ghost"
        onPress={() => {
          ask(null);
          previewBrush(true);
        }}
      >
        Outfit preview · V
      </Button>
    </div>
  );
  if (preview && fabric)
    return (
      <>
        {heading}
        <div className="panelScroll brushPanel brushReview" data-mode="Preview">
          {actions}
          {clip ? (
            <>
              {moving}
              {simulation}
              {gravity}
              <p>
                Gravity affects preview only. At 100% it pulls loose fabric down
                at 9.81 m/s².
              </p>
              {mapActions}
              <div className="infoBox">
                {item.movement ? (
                  <>
                    <span className="grow" role="status" style={{ gap: 0 }}>
                      <strong title={clip.name}>{clip.name}</strong>
                      {simulate ? "Painted fabric on" : "Bone motion only"}
                    </span>
                    <Button
                      size="sm"
                      variant="secondary"
                      aria-label={playing ? "Pause preview" : "Play preview"}
                      isDisabled={!enabled}
                      onPress={() => view?.toggle()}
                    >
                      {playing ? <Pause /> : <Play />}
                      {playing ? "Pause" : "Play"}
                    </Button>
                  </>
                ) : (
                  <>
                    <Info />
                    All pinned. Paint movement in Edit or loosen the hem.
                  </>
                )}
              </div>
            </>
          ) : (
            <>
              <div className="row previewStatus">
                <Badge tone="neutral">Preview paused</Badge>
              </div>
              {moving}
              {legend}
              <div className="infoBox">
                <Info />
                Load a compatible animation to test the fabric. The movement map
                stays with this layer.
              </div>
              <Button
                size="sm"
                variant="secondary"
                isDisabled={!enabled}
                onPress={chooseMotion}
              >
                <Activity />
                Motion library
              </Button>
            </>
          )}
          {history}
          {!!item.movement && (
            <FabricSettings piece={item} enabled={enabled} run={run} />
          )}
        </div>
        {footer}
      </>
    );
  if (preview)
    return (
      <>
        {heading}
        <div className="panelScroll brushPanel brushReview" data-mode="Preview">
          {actions}
          <div className="row previewStatus" role="status">
            <Badge tone="neutral">Preview</Badge>
            <small>
              {spacing
                ? "Updating layer spacing…"
                : visibleLayers +
                  (visibleLayers === 1 ? " visible layer" : " visible layers")}
            </small>
          </div>
          <div className="row previewMotion">
            <span className="tileIcon">
              <Activity />
            </span>
            <div className="grow">
              <strong>{clip?.name ?? "No motion"}</strong>
              <small>
                {clip
                  ? clip.frames + " frames  ·  " + clip.fps + " fps"
                  : "Choose motion in the timeline"}
              </small>
            </div>
            <Tool
              disabled={!enabled}
              label={
                clip
                  ? playing
                    ? "Pause preview"
                    : "Play preview"
                  : "Choose motion"
              }
              onPress={() => (clip ? view?.toggle() : chooseMotion())}
            >
              {playing ? <Pause /> : <Play />}
            </Tool>
          </div>
          {simulation}
          <p>
            {clip
              ? "Play or scrub the clip with spacing restored. Press V to return to the brush."
              : "Review your layers together. Press V to return to the brush."}
          </p>
          <h3>Session</h3>
          {history}
          <div className="infoBox">
            <Info />
            Done combines the current strokes into one undo step.
          </div>
        </div>
        {footer}
      </>
    );
  return (
    <>
      {heading}
      <div
        className="panelScroll brushPanel"
        data-mode={section}
        data-tool={opts.tool}
        data-map={reviewing ? "confirm" : pinned ? "pinned" : undefined}
        data-through={opts.through}
      >
        {actions}
        <div className="row gap brushModes">
          {["Sculpt", "Weights", "Rigid", "Fabric"].map((tab) => (
            <Button
              size="sm"
              key={tab}
              variant="ghost"
              className="grow"
              aria-pressed={section === tab}
              isDisabled={
                !enabled ||
                (tab !== "Sculpt" && !item.weighted) ||
                (tab === "Rigid" && !names.length)
              }
              onPress={() => {
                ask(null);
                editMap(false);
                set({
                  ...opts,
                  tool:
                    tab === "Rigid"
                      ? "rigid"
                      : tab === "Sculpt"
                        ? "inflate"
                        : tab === "Weights"
                          ? "inspect"
                          : "loosen",
                  weight: tab === "Fabric" || tab === "Rigid" ? 1 : 0.5,
                  bone: tab === "Rigid" ? mount : opts.bone,
                  island: tab === "Rigid" || (!rigid && opts.island),
                  through: tab !== "Rigid" && opts.through,
                });
              }}
            >
              {tab}
            </Button>
          ))}
        </div>
        {section === "Sculpt" && (
          <>
            {view?.reviewFrame !== undefined && (
              <div className="infoBox scanPin">
                <Info />
                The pin marks the area from frame {view.reviewFrame}. Edit it in
                Reference.
              </div>
            )}
            <div className="sculptTools">
              {sculptTools.map(([tool, title, Icon, description]) => (
                <Button
                  key={tool}
                  aria-description={description}
                  size="sm"
                  isDisabled={!enabled}
                  aria-pressed={tool === opts.tool}
                  variant={tool === opts.tool ? "primary" : "secondary"}
                  onPress={() => set({ ...opts, tool })}
                >
                  <Icon />
                  {title}
                </Button>
              ))}
            </div>
            <p className="sculptHint">
              {opts.island && (opts.tool === "freeze" || opts.tool === "thaw")
                ? "Click once to " +
                  (opts.tool === "freeze" ? "protect" : "release") +
                  " a complete connected piece, regardless of radius."
                : activeSculpt?.[3].split(".")[0] + "."}
            </p>
            {!item.weighted && (
              <p>Transfer weights to enable Rigid, Weights and Fabric.</p>
            )}
          </>
        )}
        {fabric && (
          <>
            {buttons([
              ["loosen", "Loosen"],
              ["pin", "Pin"],
              ["cord", "Strap"],
              ["pair", "Pair"],
              ["hem", item.layering?.underCollar ? "Tie tail" : "Hemline"],
            ])}
            {reviewing ? (
              <>
                {moving}
                {legend}
                <div className="infoBox caution mapWarning">
                  <CircleAlert />
                  <div>
                    <strong>
                      {confirm
                        ? "Replace movement map?"
                        : "Clear movement map?"}
                    </strong>
                    <small>
                      {confirm
                        ? "Free the bottom 43% gradually. Undo can restore your map."
                        : "All painted points will return to bone motion. Undo can restore this map."}
                    </small>
                  </div>
                </div>
                <div className="row equal gap mapActions">
                  <Button variant="secondary" onPress={() => ask(null)}>
                    Cancel
                  </Button>
                  <Button isDisabled={!enabled} onPress={() => preset(confirm)}>
                    Confirm
                  </Button>
                </div>
              </>
            ) : pinned ? (
              <>
                {legend}
                <div className="row previewStatus">
                  <Badge tone="neutral">All pinned</Badge>
                  <small>0 moving points</small>
                </div>
                <p>
                  {item.layering?.underCollar
                    ? "Pick Tie tail to free the fabric below the knot, or loosen the bottom 43%."
                    : "Loosen the bottom 43% or pick Hemline to set where movement begins."}
                </p>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={!enabled}
                  onPress={() => preset(true)}
                >
                  Loosen hem
                </Button>
              </>
            ) : (
              <>
                <p>
                  {opts.tool === "pair"
                    ? "Hover over a strap and click when both lengths light up."
                    : opts.tool === "cord"
                      ? "Click below a buckle to free one strap. The buckle stays pinned."
                      : opts.tool === "hem"
                        ? item.layering?.underCollar
                          ? "Click just below the knot. Only the highlighted tail will swing."
                          : "Click below the waistband to free the front and back down to the hem."
                        : opts.tool === "pin"
                          ? "Return points to bone motion."
                          : "Paint movement away from seams."}
                </p>
                {anchored && (
                  <div
                    className="anchorInfo"
                    title="Shift + click to pin · Ctrl+Z to undo"
                  >
                    {(opts.tool === "hem"
                      ? item.layering?.underCollar
                        ? [
                            ["Knot", "Pinned"],
                            ["Free swing", "105 mm"],
                          ]
                        : [
                            ["Free swing", "105 mm"],
                            ["Anchor", "Where you click"],
                          ]
                      : opts.tool === "pair"
                        ? [
                            ["Target lengths", "2"],
                            ["Buckle", "Pinned"],
                          ]
                        : [
                            ["Target lengths", "1"],
                            ["Anchor", "Below buckle"],
                          ]
                    ).map(([label, value]) => (
                      <div className="row between frozenSummary" key={label}>
                        {label}
                        <small>{value}</small>
                      </div>
                    ))}
                  </div>
                )}
              </>
            )}
          </>
        )}
        {rigid && (
          <>
            <h3>Keep a part rigid</h3>
            <p>
              Hover over a bedroll, buckle or pouch. Click to attach the
              highlighted part to one bone without bending.
            </p>
            <div
              className="row equal rigidBones"
              role="group"
              aria-label="Rigid attachment"
            >
              {(
                [
                  ["spine_03", "Back"],
                  ["spine_04", "Upper back"],
                  ["pelvis", "Hips"],
                  ["head", "Head"],
                ] as const
              ).map(([joint, label]) => {
                const bone = names.indexOf(joint);
                return bone < 0 ? null : (
                  <Button
                    size="sm"
                    key={joint}
                    variant={opts.bone === bone ? "primary" : "secondary"}
                    isDisabled={!enabled}
                    aria-pressed={opts.bone === bone}
                    onPress={() => rigidBone(bone)}
                  >
                    {label}
                  </Button>
                );
              })}
            </div>
            <Select
              aria-label="Follow bone"
              className="paintBone"
              value={String(opts.bone)}
              onChange={(v) => {
                if (v !== null) rigidBone(Number(v));
              }}
              items={names.map((name, i) => ({
                id: String(i),
                label:
                  name === "spine_03"
                    ? "spine_03 · Back"
                    : name === "spine_04"
                      ? "spine_04 · Upper back"
                      : boneHints[name]
                        ? name + " · " + boneHints[name]
                        : name,
                icon: <Bone />,
              }))}
            />
            <small>
              Replaces weights and fabric motion on this part. Cyan points stay
              locked. Undo restores the previous motion.
            </small>
            {item.frozen > 0 ? (
              <>
                <h3>Already used Freeze?</h3>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={!enabled}
                  onPress={() =>
                    run({
                      type: "brush",
                      id: item.id,
                      stroke: {
                        ...opts,
                        tool: "rigidFrozen",
                        island: false,
                        through: false,
                        revision: item.revision,
                        hits: [],
                        delta: [0, 0, 0],
                      },
                    })
                  }
                >
                  <Link2 />
                  Attach all {item.frozen.toLocaleString("en")} frozen points
                </Button>
                <small>
                  This includes every cyan area on this layer, even hidden
                  points. Unfreeze any areas you want to exclude first.
                </small>
              </>
            ) : (
              <div className="infoBox">
                <Info />
                Joined to the fabric? Paint just the part with Sculpt → Freeze,
                then return to Rigid.
              </div>
            )}
          </>
        )}
        {item.weighted && section === "Weights" && (
          <>
            <div className="weightTools">
              <Button
                size="sm"
                isDisabled={!enabled}
                aria-pressed={!painting}
                variant={!painting ? "primary" : "secondary"}
                onPress={() => {
                  inspect([]);
                  set({ ...opts, tool: "inspect" });
                }}
              >
                <Search /> Inspect
              </Button>
              <Button
                size="sm"
                isDisabled={!enabled || !names.length}
                aria-pressed={painting}
                variant={painting ? "primary" : "secondary"}
                onPress={() => target(opts.bone, painting ? opts.weight : 0.8)}
              >
                <Crosshair /> Target
              </Button>
            </div>
            {opts.tool === "inspect" && (
              <>
                {!search &&
                  (influences.length ? (
                    <>
                      <div className="row between">
                        <h3>Surface sample</h3>
                        <small>{influences.length} influences</small>
                      </div>
                      {influences.map(([bone, w]) => (
                        <Button
                          key={bone}
                          variant="secondary"
                          className="boneResult"
                          onPress={() => target(bone, w)}
                        >
                          <span className="grow">{names[bone]}</span>
                          {w > 0 && w < 0.001 ? "<0.1" : +(w * 100).toFixed(1)}%
                        </Button>
                      ))}
                      {weightLegend}
                    </>
                  ) : (
                    <>
                      <h3>Inspect influences</h3>
                      <p>
                        Click a garment point. Choose an influence to paint that
                        bone directly.
                      </p>
                    </>
                  ))}
                <Input
                  value={query}
                  onChange={filter}
                  startContent={<Search />}
                  aria-label="Filter bones"
                  placeholder="Find a bone"
                />
                {search &&
                  (choices.length ? (
                    <>
                      <div className="row between">
                        <h3>Matching bones</h3>
                        <small>{choices.length}</small>
                      </div>
                      {choices.map(({ name, i }) => (
                        <PanelAction
                          key={i}
                          title={name}
                          subtitle={boneHints[name]}
                          icon={<Bone />}
                          isDisabled={!enabled}
                          onPress={() => target(i)}
                        />
                      ))}
                    </>
                  ) : (
                    <>
                      <div className="infoBox">
                        <Info />
                        No matching bones. Try another rig name or choose a
                        quick target.
                      </div>
                      <Button
                        variant="secondary"
                        size="sm"
                        onPress={() => filter("")}
                      >
                        Clear search
                      </Button>
                    </>
                  ))}
                {(search ? !choices.length : !influences.length) &&
                  !!targets.length && (
                    <>
                      {!search && <h3>Quick targets</h3>}
                      <div className="quickBones">
                        {targets.map(([bone, label]) => (
                          <Button
                            key={bone}
                            variant="secondary"
                            isDisabled={!enabled}
                            onPress={() => target(names.indexOf(bone))}
                          >
                            {label}
                          </Button>
                        ))}
                      </div>
                    </>
                  )}
              </>
            )}
            {painting && !blend && (
              <Select
                aria-label="Bone"
                className="paintBone"
                value={String(opts.bone)}
                onChange={(v) => {
                  if (v !== null) set({ ...opts, bone: Number(v) });
                }}
                items={names.map((name, i) => ({
                  id: String(i),
                  label: boneHints[name]
                    ? name + "  ·  " + boneHints[name]
                    : name,
                  icon: <Bone />,
                }))}
              />
            )}
          </>
        )}
        {opts.tool !== "inspect" && !rigid && !anchored && !pinned && !reviewing && (
          <>
            {!fabric && !painting && (
              <h3 className="reachTitle">Brush reach</h3>
            )}
            <div
              className="row tabs brushReach"
              role="group"
              aria-label="Brush reach"
            >
              <Button
                size="sm"
                variant="secondary"
                aria-pressed={!opts.through && !opts.island}
                onPress={() => set({ ...opts, through: false, island: false })}
              >
                Surface
              </Button>
              <Button
                size="sm"
                variant="secondary"
                aria-pressed={opts.through}
                onPress={() => set({ ...opts, through: true, island: false })}
              >
                Through layers
              </Button>
              <Button
                size="sm"
                variant="secondary"
                aria-pressed={opts.island}
                onPress={() => set({ ...opts, through: false, island: true })}
              >
                Connected part
              </Button>
            </div>
            {painting && opts.through && (
              <div className="infoBox">
                <Info />
                Touches hidden folds and trim on this layer inside the brush
                sphere.
              </div>
            )}
            {painting && opts.island && (
              <p>
                Click a connected part to apply the selected weight. Frozen
                points stay protected.
              </p>
            )}
            {!opts.island && (
              <>
                <div className="row between">
                  Radius<output>{opts.radius} mm</output>
                </div>
                <Range
                  label="Brush radius"
                  value={opts.radius}
                  min={2}
                  max={150}
                  change={(radius) => set({ ...opts, radius })}
                />
              </>
            )}
            {["inflate", "deflate"].includes(opts.tool) && (
              <>
                <div className="row between">
                  Offset<output>{opts.amount} mm</output>
                </div>
                <Range
                  label="Offset"
                  value={opts.amount}
                  min={0.1}
                  max={15}
                  step={0.1}
                  change={(amount) => set({ ...opts, amount })}
                />
              </>
            )}
            {(painting ||
              opts.tool === "smooth" ||
              opts.tool === "relax" ||
              opts.tool === "loosen") && (
              <>
                <div className="row between">
                  {opts.tool === "target"
                    ? "Target weight"
                    : opts.tool === "loosen"
                      ? "Movement"
                      : "Strength"}{" "}
                  <output>{Math.round(100 * opts.weight)}%</output>
                </div>
                <Range
                  label="Strength"
                  value={opts.weight}
                  min={0}
                  max={1}
                  step={0.01}
                  change={(weight) => set({ ...opts, weight })}
                />
              </>
            )}
            {painting && weightLegend}
            {painting && !opts.through && !opts.island && (
              <div className="row brushKeys">
                <kbd>[ ]</kbd>
                <small>Radius</small>
                <kbd>Esc</kbd>
                <small>Cancel stroke</small>
              </div>
            )}
            {opts.tool === "freeze" ||
            opts.tool === "thaw" ||
            (painting && opts.island) ? (
              <div className="row between frozenSummary">
                Frozen points<small>{item.frozen.toLocaleString("en")}</small>
              </div>
            ) : (
              item.frozen > 0 && (
                <small>Frozen · {item.frozen} points in cyan</small>
              )
            )}
          </>
        )}
        {fabric && !pinned && !reviewing && (
          <>
            {legend}
            {physics}
            <details className="movementMap">
              <summary>Movement map</summary>
              {moving}
              {mapActions}
              <small>{hemHint}</small>
              <small>
                Gravity affects Studio preview only. 100% = 9.81 m/s². Unreal
                uses the painted map for Chaos Cloth. FBX keeps bone motion
                only.
              </small>
            </details>
          </>
        )}
        {section === "Sculpt" && (
          <div className="row brushKeys">
            {opts.tool === "move" ? (
              <>
                <kbd>Drag</kbd>
                <small>Move patch</small>
              </>
            ) : brushTool(opts.tool, true) !== opts.tool ? (
              <>
                <kbd>Shift</kbd>
                <small>
                  {
                    sculptTools.find(
                      ([id]) => id === brushTool(opts.tool, true),
                    )?.[1]
                  }
                </small>
              </>
            ) : (
              <>
                <kbd>[ ]</kbd>
                <small>Radius</small>
              </>
            )}
            {!opts.island &&
            ["inflate", "freeze", "thaw"].includes(opts.tool) ? (
              <>
                <kbd>[ ]</kbd>
                <small>Radius</small>
              </>
            ) : (
              <>
                <kbd>Esc</kbd>
                <small>Cancel stroke</small>
              </>
            )}
          </div>
        )}
        {history}
        {fabric && !pinned && !reviewing && (
          <FabricSettings piece={item} enabled={enabled} run={run} />
        )}
        {painting && !more && (
          <details className="paintModes">
            <summary>
              Paint mode · {paint.find(([id]) => id === opts.tool)?.[1]}
            </summary>
            {buttons(paint)}
          </details>
        )}
        {more && opts.tool !== "inspect" && !rigid && !anchored && (
          <details open>
            <summary>Brush shortcuts and reach</summary>{" "}
            <p>
              {opts.island
                ? "Affects the whole connected piece, even behind the body. Check the highlighted points before applying."
                : opts.through
                  ? "Affects every point in the brush sphere on this garment, including hidden folds and trim."
                  : "Follows connected fabric and stops at open seams."}
            </p>
            <p>
              {opts.island && opts.tool !== "move"
                ? "Click a piece."
                : "Drag on the surface and release to apply."}{" "}
              {brushTool(opts.tool, true) !== opts.tool &&
                `Hold Shift to ${opts.tool === "freeze" ? "unfreeze" : brushTool(opts.tool, true)}. `}
              Esc cancels a stroke. Ctrl+Z undoes it.
            </p>
          </details>
        )}
      </div>
      {footer}
    </>
  );
}
