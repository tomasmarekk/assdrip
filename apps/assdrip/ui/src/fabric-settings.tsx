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
      <details>
        <summary>Tune movement</summary>
        {controls.map(([key, label, hint]) => (
          <div key={key}>
            <Amount
              label={label}
              hint={hint}
              max={100}
              disabled={!enabled}
              value={current[key]}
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
