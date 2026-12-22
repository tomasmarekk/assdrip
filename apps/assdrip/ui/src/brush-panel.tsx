import { createPortal } from "react-dom";
import { PanelHeading } from "./panels";
import { Button, Select, Input, Switch } from "@assdrip/ui";
import {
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
import { shortcut } from "./session";
import { Dialog, Range, Tool } from "./controls";
import type { Piece, Action, Profile } from "./api";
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
  [
    "move",
    "Move",
    Move,
    "Pull the fabric sideways. Drag across the garment to move it in the camera plane.",
  ],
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
    "Pull fabric inward. Hold Shift to push out.",
  ],
  [
    "smooth",
    "Smooth",
    Waves,
    "Soften ridges by averaging nearby points. Switch to Relax to keep raised folds.",
  ],
  [
    "relax",
    "Relax",
    Grid2x2,
    "Even out stretched areas along the fabric. Open edges and frozen points stay put.",
  ],
  [
    "freeze",
    "Freeze",
    Snowflake,
    "Protect a region from your next strokes. Hold Shift to release it.",
  ],
  [
    "thaw",
    "Unfreeze",
    Sun,
    "Make frozen points editable again. Hold Shift to protect points.",
  ],
] as const;
const paint = [
  ["target", "Set"],
  ["add", "Add"],
  ["subtract", "Subtract"],
  ["blend", "Blend"],
];
export function BrushPanel({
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
  focus,
  toggleFocus,
}: {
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
  clip?: string;
  focus: boolean;
  toggleFocus?: () => void;
}) {
  const names = profile?.boneNames ?? [];
  const [opts, set] = useState<Options>({
    tool: view?.reviewFrame !== undefined ? "move" : "inflate",
    through: false,
    island: false,
    radius: 38,
    amount: 3,
    weight: 0.5,
    bone: Math.max(0, names.indexOf("spine_03")),
  });
  const [influences, inspect] = useState<[number, number][]>([]);
  const [query, filter] = useState("");
  const blend = opts.tool === "blend";
  const painting = paint.some(([id]) => id === opts.tool);
  const anchored = anchorTool(opts.tool);
  const fabric = anchored || opts.tool === "pin" || opts.tool === "loosen";
  const section = fabric
    ? "Fabric"
    : painting || opts.tool === "inspect"
      ? "Weights"
      : "Sculpt";
  const [simulate, setSimulate] = useState(view?.time.fabric ?? false);
  useEffect(() => view?.watchTime((time) => setSimulate(time.fabric)), [view]);
  const [discard, askDiscard] = useState(false);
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
  }, [enabled, preview, previewBrush]);
  function preset(automatic: boolean) {
    if (item.movement && confirm !== automatic) {
      ask(automatic);
      return;
    }
    ask(null);
    run({ type: "fabric", id: item.id, automatic });
  }
  const choices = names
    .map((name, i) => ({ name, i }))
    .filter(
      ({ name, i }) =>
        i === opts.bone || name.toLowerCase().includes(query.toLowerCase()),
    );
  useEffect(() => {
    if (!enabled || !view || !item.visible) return;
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
  }, [view, item, opts, enabled, focus, preview, previewBrush]);
  const buttons = (list: string[][]) => (
    <div className={fabric ? "fabricTools" : "row tabs"}>
      {list.map(([tool, label]) => (
        <Button
          key={tool}
          aria-pressed={tool === opts.tool}
          size="sm"
          isDisabled={!enabled}
          variant={tool === opts.tool ? "primary" : "secondary"}
          onPress={() =>
            set({
              ...opts,
              tool,
              ...(anchorTool(tool)
                ? { through: false, island: false, weight: 1 }
                : {}),
            })
          }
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
  const physics = (
    <div className="physicsControls">
      <Switch
        isSelected={simulate}
        isDisabled={!enabled || !item.movement || !clip}
        onChange={() => view?.toggleFabric()}
      >
        Simulate painted fabric
      </Switch>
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
      {(!item.movement || !clip) && (
        <small>
          {!item.movement
            ? "All pinned. Paint movement to enable simulation."
            : "Choose a motion to preview this map."}
        </small>
      )}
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
        activeSculpt &&
        createPortal(
          <div className="activeBrush">
            <Paintbrush />
            {activeSculpt[1]}
          </div>,
          stage,
        )}
      <PanelHeading
        title="Brush"
        icon={
          fabric ? <Waves /> : section === "Weights" ? <Bone /> : <Paintbrush />
        }
        subtitle={
          item.name +
          "  /  " +
          (preview
            ? "Outfit preview"
            : section === "Sculpt"
              ? "Reference"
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
        <Dialog title="Discard brush edits?" close={() => askDiscard(false)}>
          <p>Discard all changes from this brush session on {item.name}?</p>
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
              Discard edits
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
        onPress={() => previewBrush(true)}
      >
        Outfit preview · V
      </Button>
    </div>
  );
  if (preview)
    return (
      <>
        {heading}
        <div className="panelScroll brushPanel" data-mode={section}>
          {actions}
          <h3 role="status">
            {spacing ? "Updating layer spacing…" : "Outfit preview"}
          </h3>
          <p>
            {clip ? `Check the fit in ${clip}. ` : ""}
            Press V to keep brushing. Done groups all strokes into one undo
            step.
          </p>
          {!!item.movement && physics}
        </div>
        {footer}
      </>
    );
  return (
    <>
      {heading}
      <div className="panelScroll brushPanel" data-mode={section}>
        {actions}
        <div className="row gap brushModes">
          {["Sculpt", "Weights", "Fabric"].map((tab) => (
            <Button
              size="sm"
              key={tab}
              variant="ghost"
              className="grow"
              aria-pressed={section === tab}
              isDisabled={!enabled || (tab !== "Sculpt" && !item.weighted)}
              onPress={() => {
                ask(null);
                set({
                  ...opts,
                  tool:
                    tab === "Sculpt"
                      ? "inflate"
                      : tab === "Weights"
                        ? "inspect"
                        : "loosen",
                  weight: tab === "Fabric" ? 1 : 0.5,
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
              <p>
                Frame {view.reviewFrame} · Edit the marked area in Reference.
                Hide the body to reach covered fabric. Scan again after editing.
              </p>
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
            <p className="sculptHint">{activeSculpt?.[3].split(".")[0]}.</p>
            {!item.weighted && (
              <p>Transfer weights to enable bone and fabric painting.</p>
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
            <p>
              {opts.tool === "pair"
                ? "Hover over one strap near its buckle. Click when both lengths light up. Use Strap for a single or sewn-in tie."
                : opts.tool === "cord"
                  ? "Click at the buckle or just below it. Check the highlighted length. The buckle stays pinned when the strap underneath is selected."
                  : opts.tool === "hem"
                    ? item.layering?.underCollar
                      ? "Click just below the knot. Only the highlighted tail will swing. The neck band and knot stay pinned."
                      : "Click where the fabric should start to move. The highlighted area gets looser toward the hem, including the back."
                    : opts.tool === "pin"
                      ? "Restore bone motion on painted areas."
                      : "Paint movement away from seams."}
            </p>
            {anchored && (
              <small>
                Click lower to move the anchor. Light blue pins the previous
                section. Shift + click to pin · Ctrl+Z to undo
              </small>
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
                onPress={() => set({ ...opts, tool: "target" })}
              >
                <Crosshair /> Target
              </Button>
            </div>
            {opts.tool === "inspect" && (
              <>
                {!influences.length ? (
                  <>
                    <h3>Inspect influences</h3>
                    <p>
                      Click a garment point. Choose an influence to paint that
                      bone directly.
                    </p>
                  </>
                ) : (
                  influences.map(([bone, w]) => (
                    <Button
                      size="sm"
                      key={bone}
                      variant="secondary"
                      onPress={() =>
                        set({ ...opts, tool: "target", bone, weight: w })
                      }
                    >
                      <span className="grow">{names[bone]}</span>
                      {(w * 100).toFixed(1)}%
                    </Button>
                  ))
                )}
              </>
            )}
          </>
        )}
        {item.weighted &&
          section === "Weights" &&
          painting &&
          !!names.length &&
          buttons(paint)}
        {section === "Weights" && !blend && (
          <>
            <Input
              value={query}
              onChange={filter}
              aria-label="Filter bones"
              placeholder="Find a bone"
            />

            {(painting || !!query) && (
              <Select
                value={painting ? String(opts.bone) : ""}
                onChange={(v) => {
                  if (v)
                    set({
                      ...opts,
                      tool: painting ? opts.tool : "target",
                      bone: Number(v),
                    });
                }}
                label="Bone"
                items={choices.map(({ name, i }) => ({
                  id: String(i),
                  label: name,
                }))}
              />
            )}
            {!painting && !query && !!targets.length && (
              <>
                <h3>Quick targets</h3>
                <div className="quickBones">
                  {targets.map(([bone, label]) => (
                    <Button
                      key={bone}
                      size="sm"
                      variant="secondary"
                      isDisabled={!enabled}
                      onPress={() =>
                        set({
                          ...opts,
                          tool: "target",
                          bone: names.indexOf(bone),
                          weight: 0.8,
                        })
                      }
                    >
                      {label}
                    </Button>
                  ))}
                </div>
              </>
            )}
          </>
        )}
        {opts.tool !== "inspect" && !anchored && (
          <>
            {!fabric && <h3 className="reachTitle">Brush reach</h3>}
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
            {painting && (
              <>
                <WeightScale />
                <div className="row between">
                  <small>0%</small>
                  <small>{names[opts.bone]}</small>
                  <small>100%</small>
                </div>
              </>
            )}
            {item.frozen > 0 && (
              <small>Frozen · {item.frozen} points in cyan</small>
            )}
          </>
        )}
        {fabric && (
          <>
            <div className="fabricLegend">
              <WeightScale fabric />
              <div className="row between">
                <small>Pinned</small>
                <small title="Up to 105 mm of swing around the supported shape. Wide hems rest on the hips and follow the knees on contact.">
                  Free swing · 105 mm
                </small>
              </div>
            </div>
            {physics}
            <details className="movementMap">
              <summary>Movement map</summary>
              <div className="row gap">
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={!enabled}
                  onPress={() => preset(true)}
                >
                  Loosen hem
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  isDisabled={!enabled || !item.movement}
                  onPress={() => preset(false)}
                >
                  Clear
                </Button>
              </div>
              {confirm !== null && (
                <>
                  <p>
                    {confirm
                      ? "Replace your map with a gradual fade towards the hem?"
                      : "Remove extra movement from this garment?"}{" "}
                    Undo restores this map.
                  </p>
                  <div className="row gap">
                    <Button
                      size="sm"
                      isDisabled={!enabled}
                      onPress={() => preset(confirm)}
                    >
                      Confirm
                    </Button>
                    <Button size="sm" variant="ghost" onPress={() => ask(null)}>
                      Cancel
                    </Button>
                  </div>
                </>
              )}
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
            {brushTool(opts.tool, true) !== opts.tool && (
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
            )}
            <kbd>[ ]</kbd>
            <small>Radius</small>
          </div>
        )}
        {history}
        {more && opts.tool !== "inspect" && !anchored && (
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
