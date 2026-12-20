import {
  Button,
  Label,
  Select,
  ListBox,
  TextField,
  Input,
} from "@heroui/react";
import { useEffect, useState } from "react";
import { Range } from "./controls";
import type { Piece, Action, Profile } from "./api";
import type { Viewport } from "./viewport";
import type { Options } from "./brush";

const tools = [
  ["move", "Move"],
  ["inflate", "Inflate"],
  ["deflate", "Deflate"],
  ["smooth", "Smooth"],
  ["freeze", "Freeze"],
  ["thaw", "Unfreeze"],
];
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
}: {
  item: Piece;
  profile?: Profile | null;
  view?: Viewport;
  enabled: boolean;
  run: (a: Action) => void;
  close: () => void;
}) {
  const names = profile?.boneNames ?? [];
  const [opts, set] = useState<Options>({
    tool: "inflate",
    radius: 28,
    amount: 2,
    weight: 0.5,
    bone: Math.max(0, names.indexOf("spine_03")),
  });
  const [query, filter] = useState("");
  const blend = opts.tool === "blend";
  const painting = paint.some(([id]) => id === opts.tool);
  const choices = names
    .map((name, i) => ({ name, i }))
    .filter(
      ({ name, i }) =>
        i === opts.bone || name.toLowerCase().includes(query.toLowerCase()),
    );
  useEffect(() => {
    if (!enabled || !view || !item.visible) return;
    return view.brush(item, opts, run, close);
  }, [view, item, opts, enabled]);
  const buttons = (list: string[][]) => (
    <div className="row tabs">
      {list.map(([tool, label]) => (
        <Button
          key={tool}
          size="sm"
          isDisabled={!enabled}
          variant={tool === opts.tool ? "primary" : "secondary"}
          onPress={() => set({ ...opts, tool })}
        >
          {label}
        </Button>
      ))}
    </div>
  );
  return (
    <div className="section stack">
      <div className="row between">
        <h3>{item.name}</h3>
        <Button size="sm" variant="tertiary" onPress={close}>
          Done
        </Button>
      </div>
      <small>Sculpt</small>
      {buttons(tools)}
      <small>Weights</small>
      {item.weighted && names.length ? (
        buttons(paint)
      ) : (
        <p>Transfer weights to enable bone painting.</p>
      )}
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
      <small>Radius · {opts.radius} mm</small>
      <Range
        label="Brush radius"
        value={opts.radius}
        min={2}
        max={150}
        change={(radius) => set({ ...opts, radius })}
      />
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
      {(painting || opts.tool === "smooth") && (
        <>
          <small>
            {opts.tool === "target" ? "Target weight" : "Strength"} ·{" "}
            {Math.round(100 * opts.weight)}%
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
          <div className="weightScale" />
          <div className="row between">
            <small>0%</small>
            <small>{names[opts.bone]}</small>
            <small>100%</small>
          </div>
        </>
      )}
      {item.frozen > 0 && <small>Frozen · {item.frozen} points in cyan</small>}
      <p>
        Drag on the visible surface in Reference. Release to apply. Esc cancels
        a stroke. Ctrl+Z undoes it.
      </p>
    </div>
  );
}
