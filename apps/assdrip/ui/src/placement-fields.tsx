import { Button, Switch, Tooltip } from "@assdrip/ui";
import {
  Move3D,
  Rotate3D,
  Scale3D,
  RotateCcw,
  TriangleAlert,
  X,
} from "lucide-react";
import type { Placement } from "./api";
import { Decimal, Tool } from "./controls";
import { validPlacement, type Mode } from "./placement";

const modes = {
  translate: [
    Move3D,
    "Translate",
    "W",
    "Move",
    "Drag freely or use an arrow. Hold Shift for 10 mm steps.",
  ],
  rotate: [
    Rotate3D,
    "Rotate",
    "E",
    "Rotate",
    "Drag a ring. Hold Shift for 15° steps.",
  ],
  scale: [
    Scale3D,
    "Scale",
    "R",
    "Scale",
    "Drag the centre for uniform scale or a box for one axis.",
  ],
} as const;
export function PlacementIcon({ mode }: { mode: Mode }) {
  const Icon = modes[mode][0];
  return <Icon />;
}
export function PlacementFields({
  mode,
  choose,
  shown,
  placement,
  change,
  disabled,
  compact,
  extra,
  unavailable,
  modesOnly = false,
}: {
  mode: Mode;
  choose: (mode: Mode) => void;
  shown: Placement;
  placement: Placement;
  change: (p: Placement) => void;
  disabled: boolean;
  compact: boolean;
  extra: boolean;
  modesOnly?: boolean;
  unavailable: boolean;
}) {
  const scaleError = shown.scale < 0.00001 || shown.scale > 10000;
  const invalid = !validPlacement(shown);
  function axes(
    field: "translation_mm" | "degrees" | "factors",
    title: string,
  ) {
    return (
      <>
        <h3>{title}</h3>
        <div className="axes">
          {["X", "Y", "Z"].map((axis, i) => (
            <label
              key={axis}
              aria-label={field + " " + axis}
              className="py-field axis"
            >
              <span>{axis}</span>
              <Decimal
                disabled={disabled}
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
      </>
    );
  }
  const buttons = (
    <div className="placeModes">
      {(Object.keys(modes) as Mode[]).map((m) => {
        const [Icon, title, key, , hint] = modes[m];
        return (
          <Tooltip
            key={m}
            delay={300}
            content={
              <>
                {key} · {hint}
              </>
            }
          >
            <Button
              size="sm"
              isDisabled={disabled}
              aria-pressed={mode === m}
              variant={mode === m ? "primary" : "secondary"}
              onPress={() => choose(m)}
            >
              <Icon />
              {title}
            </Button>
          </Tooltip>
        );
      })}
    </div>
  );
  if (modesOnly && !invalid) return buttons;
  return (
    <>
      {buttons}{" "}
      {!compact && !invalid && (
        <div className="row between modeHints">
          {[
            mode,
            mode === "translate" ? ("rotate" as const) : ("translate" as const),
          ].map((m) => (
            <small key={m}>
              <kbd>{modes[m][2]}</kbd>
              {modes[m][3]}
            </small>
          ))}
        </div>
      )}
      {unavailable && (
        <>
          <div className="row between contactOff">
            Follow body while moving
            <Switch
              aria-label="Follow body while moving"
              isDisabled
              isSelected={false}
            />
          </div>
          <div className="infoBox caution">
            <TriangleAlert />
            Live fitting is unavailable for this mesh. Adjust placement first,
            then request a preview.
          </div>
        </>
      )}
      {!scaleError && (
        <>
          {(!compact || mode === "translate" || invalid) &&
            axes("translation_mm", "Position  ·  mm")}
          {(!compact || mode === "rotate" || invalid) &&
            axes("degrees", "Rotation  ·  degrees")}
          {(extra || invalid || shown.factors?.some((f) => f !== 1)) &&
            axes("factors", "Axis scale")}
        </>
      )}
      {(!compact || mode === "scale" || scaleError) && (
        <>
          <h3>Uniform scale</h3>
          <div className="py-field uniform">
            <label aria-label="Scale">
              <Decimal
                scale
                padded
                disabled={disabled}
                value={shown.scale}
                change={(scale) => change({ ...placement, scale })}
              />
            </label>
            <Tool
              label="Reset uniform scale"
              disabled={disabled}
              onPress={() => change({ ...placement, scale: 1 })}
            >
              <X />
            </Tool>
          </div>
        </>
      )}
      {invalid && (
        <>
          <div className="infoBox invalid" role="alert">
            <TriangleAlert />
            {shown.scale <= 0
              ? "Scale must be greater than zero."
              : scaleError
                ? "Use a scale from 0.00001 to 10,000."
                : "Check the position and rotation. Axis scales must be between 0.01 and 100."}
          </div>
          {scaleError && (
            <Button
              size="sm"
              variant="secondary"
              onPress={() => change({ ...placement, scale: 1 })}
            >
              <RotateCcw />
              Reset scale
            </Button>
          )}
        </>
      )}
    </>
  );
}
