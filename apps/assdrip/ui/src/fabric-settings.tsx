import { Select } from "@assdrip/ui";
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
  ["stiffness", "Stiffness", "Resist bending and return to the fitted shape."],
  ["damping", "Damping", "Higher values settle a swing sooner."],
  ["inertia", "Inertia", "Increase how far fabric trails a moving character."],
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
          <Amount
            key={key}
            label={label}
            hint={hint}
            max={100}
            disabled={!enabled}
            value={current[key]}
            commit={(value) => apply({ ...current, [key]: value })}
          />
        ))}
        <small>Choose Cotton to restore the default response.</small>
      </details>
    </div>
  );
}
