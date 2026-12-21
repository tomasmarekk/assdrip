import {
  Button,
  Label,
  Select,
  ListBox,
  TextField,
  Input,
} from "@heroui/react";
import {
  Undo2,
  Redo2,
  Move,
  ArrowUpFromLine,
  ArrowDownToLine,
  Waves,
  Grid2x2,
  Snowflake,
  Sun,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Amount } from "./layering";
import { shortcut } from "./session";
import { Range } from "./controls";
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
    "Push fabric out along its surface normals. Hold Shift to push in.",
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
    radius: 52,
    amount: 2,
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
    <div className="row tabs">
      {list.map(([tool, label]) => (
        <Button
          key={tool}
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
          {label}
        </Button>
      ))}
    </div>
  );
  const actions = (
    <>
      <div className="row between">
        <h3>{item.name}</h3>
        <Button
          size="sm"
          isDisabled={!enabled}
          variant="tertiary"
          onPress={() => close()}
        >
          Done
        </Button>
      </div>
      <div className="row brushHistory">
        <Button
          size="sm"
          variant="secondary"
          isDisabled={!enabled || !item.canUndo}
          onPress={() => run({ type: "history", id: item.id, redo: false })}
        >
          <Undo2 />
          Undo
        </Button>
        <Button
          size="sm"
          variant="secondary"
          isDisabled={!enabled || !item.canRedo}
          onPress={() => run({ type: "history", id: item.id, redo: true })}
        >
          <Redo2 />
          Redo
        </Button>
        <Button
          size="sm"
          variant="ghost"
          isDisabled={!enabled}
          onPress={() => close(true)}
        >
          Discard
        </Button>
      </div>
      <div className="row tabs" role="group" aria-label="Brush view">
        <Button
          size="sm"
          isDisabled={!enabled}
          aria-pressed={!preview}
          variant={!preview ? "primary" : "secondary"}
          onPress={() => previewBrush(false)}
        >
          Edit
        </Button>
        <Button
          size="sm"
          isDisabled={!enabled}
          aria-pressed={preview}
          variant={preview ? "primary" : "secondary"}
          onPress={() => previewBrush(true)}
        >
          Outfit preview · V
        </Button>
      </div>
    </>
  );
  if (preview)
    return (
      <div className="section stack">
        {actions}
        <h3 role="status">
          {spacing ? "Updating layer spacing…" : "Outfit preview"}
        </h3>
        <p>
          Check your edits with the visible layers. Press V to keep brushing.
          Done groups all strokes into one undo step.
        </p>
        {clip && (
          <p>
            Play {clip} or scrub the timeline to check the fit.
            {!!item.movement && " Turn on Fabric to see the painted movement."}
          </p>
        )}
      </div>
    );
  return (
    <div className="section stack">
      {actions}
      {toggleFocus && (
        <Button
          variant="tertiary"
          size="sm"
          isDisabled={!enabled}
          onPress={toggleFocus}
        >
          {focus ? "Show other layers" : "Hide other layers"}
        </Button>
      )}
      <div className="row gap">
        {["Sculpt", "Weights", "Fabric"].map((tab) => (
          <Button
            size="sm"
            key={tab}
            variant={section === tab ? "primary" : "secondary"}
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
              Frame {view.reviewFrame} · Edit the marked area in Reference. Hide
              the body to reach covered fabric. Scan again after editing.
            </p>
          )}
          <div className="sculptTools">
            {sculptTools.map(([tool, title, Icon]) => (
              <Button
                key={tool}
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
          <p>{sculptTools.find(([id]) => id === opts.tool)?.[3]}</p>
          {!item.weighted && (
            <p>Transfer weights to enable bone and fabric painting.</p>
          )}
        </>
      )}
      {fabric && (
        <>
          <h3>Fabric movement</h3>
          {buttons([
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
                  : "Paint where the cloth can move. Pin restores bone motion only."}
          </p>
          {anchored && (
            <small>
              Click lower to move the anchor. Light blue pins the previous
              section. Shift + click to pin · Ctrl+Z to undo
            </small>
          )}
          {buttons([
            ["loosen", "Loosen"],
            ["pin", "Pin"],
          ])}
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
          <small>
            Preview only · 100% = 9.81 m/s². Only loose areas respond.
          </small>
          <WeightScale fabric />
          <div className="row between">
            <small>Pinned</small>
            <small title="Up to 105 mm of swing around the supported shape. Wide hems rest on the hips and follow the knees on contact.">
              Free swing · 105 mm
            </small>
          </div>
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
          {confirm !== null ? (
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
          ) : (
            <small>
              {item.movement
                ? `${item.movement.toLocaleString()} movable points · Turn on Fabric in the timeline and play a clip to preview.`
                : "0 movable points · All pinned. Only the skeleton moves this garment."}
            </small>
          )}
          <p>
            The preview switch doesn’t change the saved map. Unreal uses painted
            areas for Chaos Cloth. FBX keeps bone motion only.
          </p>
        </>
      )}
      {item.weighted && section === "Weights" && (
        <>
          <h3>Bone movement</h3>
          <p>
            Paint where the cloth follows a body part. Stronger colour means
            more influence. Use Inspect to sample a point.
          </p>
          <div className="row tabs">
            {(
              [
                ["pelvis", "Hips"],
                ["thigh_l", "Left leg"],
                ["thigh_r", "Right leg"],
                ["spine_03", "Chest"],
              ] as const
            ).map(([name, label]) => {
              const bone = names.indexOf(name);
              return bone >= 0 ? (
                <Button
                  key={name}
                  size="sm"
                  isDisabled={!enabled}
                  variant={
                    painting && bone === opts.bone ? "primary" : "secondary"
                  }
                  onPress={() =>
                    set({ ...opts, tool: "target", bone, weight: 0.8 })
                  }
                >
                  {label}
                </Button>
              ) : null;
            })}
            <Button
              size="sm"
              isDisabled={!enabled}
              variant={opts.tool === "inspect" ? "primary" : "secondary"}
              onPress={() => {
                inspect([]);
                set({ ...opts, tool: "inspect" });
              }}
            >
              Inspect
            </Button>
          </div>
          {opts.tool === "inspect" && (
            <>
              {!influences.length ? (
                <p>Click a point on the garment to see its bone weights.</p>
              ) : (
                influences.map(([bone, w]) => (
                  <Button
                    size="sm"
                    key={bone}
                    variant="tertiary"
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
        !!names.length &&
        buttons(paint)}
      {painting && !blend && (
        <>
          <TextField value={query} onChange={filter} aria-label="Filter bones">
            <Input placeholder="Find a bone" />
          </TextField>
          <Select
            fullWidth
            value={String(opts.bone)}
            onChange={(v) => set({ ...opts, bone: Number(v) })}
          >
            <Label>Bone</Label>
            <Select.Trigger>
              <Select.Value />
              <Select.Indicator />
            </Select.Trigger>
            <Select.Popover>
              <ListBox>
                {choices.map(({ name, i }) => (
                  <ListBox.Item key={i} id={String(i)} textValue={name}>
                    {name}
                    <ListBox.ItemIndicator />
                  </ListBox.Item>
                ))}
              </ListBox>
            </Select.Popover>
          </Select>
        </>
      )}
      {opts.tool !== "inspect" && !anchored && (
        <>
          <h3>Brush reach</h3>
          <div className="row tabs">
            <Button
              size="sm"
              variant={!opts.through && !opts.island ? "primary" : "secondary"}
              onPress={() => set({ ...opts, through: false, island: false })}
            >
              Surface
            </Button>
            <Button
              size="sm"
              variant={opts.through ? "primary" : "secondary"}
              onPress={() => set({ ...opts, through: true, island: false })}
            >
              Through layers
            </Button>
            <Button
              size="sm"
              variant={opts.island ? "primary" : "secondary"}
              onPress={() => set({ ...opts, through: false, island: true })}
            >
              Connected part
            </Button>
          </div>
          <p>
            {opts.island
              ? "Affects the whole connected piece, even behind the body. Check the highlighted points before applying."
              : opts.through
                ? "Affects every point in the brush sphere on this garment, including hidden folds and trim."
                : "Follows connected fabric and stops at open seams."}
          </p>
          {!opts.island && (
            <>
              <small>Radius · {opts.radius} mm　[ / ]</small>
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
              <small>Offset · {opts.amount} mm</small>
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
              <small>
                {opts.tool === "target"
                  ? "Target weight"
                  : opts.tool === "loosen"
                    ? "Movement"
                    : "Strength"}{" "}
                · {Math.round(100 * opts.weight)}%
              </small>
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
          <p>
            {opts.island && opts.tool !== "move"
              ? "Click a piece."
              : "Drag on the surface and release to apply."}{" "}
            {brushTool(opts.tool, true) !== opts.tool &&
              `Hold Shift to ${opts.tool === "freeze" ? "unfreeze" : brushTool(opts.tool, true)}. `}
            Esc cancels a stroke. Ctrl+Z undoes it.
          </p>
        </>
      )}
    </div>
  );
}
