import { useDeferredValue, useMemo, useState } from "react";
import { fabricSwatch } from "./fabric-swatch";
import { Button, Select } from "@assdrip/ui";
import type { Action, Piece } from "./api";
import { Amount } from "./layering";
import { cotton, type FabricResponse } from "./movement";

const presets = [
  { id: "cotton", label: "Cotton · Balanced", settings: cotton },
  {
    id: "silk",
    label: "Silk · Flowing",
    settings: { stiffness: 16, damping: 22, inertia: 96 },
  },
  {
    id: "wool",
    label: "Wool · Soft, slow swing",
    settings: { stiffness: 35, damping: 78, inertia: 85 },
  },
  {
    id: "denim",
    label: "Denim · Structured",
    settings: { stiffness: 86, damping: 68, inertia: 55 },
  },
];
const controls = [
  ["stiffness", "Stiffness", "Increase to hold the fitted shape."],
  ["damping", "Damping", "Increase to settle a swing sooner."],
  ["inertia", "Inertia", "Increase to trail further behind a step."],
] as const;

function Swatch({
  settings,
  gravity,
}: {
  settings: FabricResponse;
  gravity: number;
}) {
  const hint =
    "The vertical line marks the end of the pull. The free edge settles when it stays within 1 mm of rest. This sample excludes body and layer contacts.";
  const { offset, peak, stop, settle } = useMemo(
    () => fabricSwatch(settings, gravity),
    [settings, gravity],
  );
  const x = (frame: number) => (frame / (offset.length - 1)) * 300;
  const scale = 23 / Math.max(50, peak);
  const trail = offset
    .map((mm, i) => `${x(i).toFixed(2)},${(24 - mm * scale).toFixed(2)}`)
    .join(" ");
  const timing =
    settle === undefined
      ? "No stable stop in 2 s"
      : settle === 0
        ? "No residual swing"
        : `Settles in ${settle.toFixed(2)} s`;
  return (
    <figure
      className="fabricSwatch"
      aria-label="Test strip response"
      aria-description={hint}
      title={hint}
    >
      <figcaption>Free fabric · 50 mm pull</figcaption>
      <svg viewBox="0 0 300 48" preserveAspectRatio="none" aria-hidden="true">
        <path
          d={`M0 24H300 M${x(stop)} 0V48`}
          stroke="var(--muted)"
          strokeOpacity={0.65}
          strokeDasharray="3 3"
        />
        <polyline
          points={trail}
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          vectorEffect="non-scaling-stroke"
        />
      </svg>
      <output>
        {Math.round(peak)} mm peak · {timing}
      </output>
    </figure>
  );
}

export function FabricSettings({
  piece,
  enabled,
  run,
}: {
  piece: Piece;
  enabled: boolean;
  run: (action: Action) => void;
}) {
  const current = piece.response ?? cotton;
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<FabricResponse>();
  const response = useDeferredValue(draft ?? current);
  const preset = presets.find(({ settings }) =>
    controls.every(([key]) => current[key] === settings[key]),
  );
  const items = presets.map(({ id, label }) => ({ id, label }));
  const apply = (settings: FabricResponse) =>
    run({
      type: "setFabricResponse",
      id: piece.id,
      revision: piece.revision,
      settings,
    });
  return (
    <div className="stack fabricSettings">
      <Select
        label="Fabric response · Studio preview"
        isDisabled={!enabled}
        value={preset?.id ?? "custom"}
        items={
          preset
            ? items
            : [...items, { id: "custom", label: "Custom", isDisabled: true }]
        }
        onChange={(value) => {
          const next = presets.find(({ id }) => id === value);
          if (next && next !== preset) apply(next.settings);
        }}
      />
      <details onToggle={(event) => setOpen(event.currentTarget.open)}>
        <summary>Tune movement</summary>
        {open && <Swatch settings={response} gravity={piece.gravity ?? 100} />}
        {controls.map(([key, label, hint]) => (
          <div key={key}>
            <Amount
              label={label}
              hint={hint}
              max={100}
              disabled={!enabled}
              value={current[key]}
              preview={(value) =>
                setDraft(
                  value === undefined
                    ? undefined
                    : { ...current, [key]: value },
                )
              }
              commit={(value) => apply({ ...current, [key]: value })}
            />
            <small>{hint}</small>
          </div>
        ))}
        <Button
          size="sm"
          variant="secondary"
          isDisabled={!enabled || preset?.id === "cotton"}
          onPress={() => apply(cotton)}
        >
          Restore cotton response
        </Button>
      </details>
    </div>
  );
}
