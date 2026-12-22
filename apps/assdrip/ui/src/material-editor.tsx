import { Button, Slider, Select } from "@assdrip/ui";
import { RotateCcw, Check } from "lucide-react";
import { useLayoutEffect, useState } from "react";
import type { Piece, Finish, Triple } from "./api";
import type { Viewport } from "./viewport";
import { hex, linear, same, factors, overrides } from "./finish";
import "./material-editor.css";

const tints = [
  ["White", "#ffffff"],
  ["Sand", "#f2cea4"],
  ["Terracotta", "#dc764d"],
  ["Ruby", "#ae2848"],
  ["Iris", "#a691ec"],
  ["Sky", "#64c1fa"],
  ["Sage", "#71c9a7"],
  ["Slate", "#49515f"],
];
export function useMaterials(item: Piece, view?: Viewport) {
  const [pending, change] = useState<{ revision: number; values: Finish[] }>();
  const slots = item.materials;
  const active =
    pending?.revision === item.revision ? pending.values : undefined;
  const values = active ?? slots;
  const dirty = !!active && slots.some((m, i) => !same(m, active[i]));
  useLayoutEffect(() => {
    if (active) return view?.previewMaterials(item, active);
  }, [active, item, view]);
  return {
    slots,
    values,
    dirty,
    update: (index: number, m: Finish) => {
      const next = values.slice();
      next[index] = factors(m);
      change({ revision: item.revision, values: next });
    },
    cancel: () => change(undefined),
    command: () => ({
      type: "setMaterials",
      id: item.id,
      revision: item.revision,
      finishes: overrides(slots, values),
    }),
  };
}
function ColorField({
  color,
  update,
}: {
  color: Triple;
  update: (color: Triple) => void;
}) {
  const code = hex(color);
  const [text, set] = useState<string>();
  const invalid = text != null && !linear(text);
  return (
    <div className="tintValue">
      <input
        type="color"
        aria-label="Choose tint"
        value={code}
        onChange={(e) => {
          set(undefined);
          update(linear(e.currentTarget.value)!);
        }}
      />
      <input
        type="text"
        spellCheck={false}
        aria-label="Hex color"
        aria-invalid={invalid}
        value={text ?? code.toUpperCase()}
        maxLength={7}
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => {
          const s = e.currentTarget.value;
          set(s);
          const v = linear(s);
          if (v) update(v);
        }}
        onBlur={() => set(undefined)}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
      />
      <small>sRGB</small>
    </div>
  );
}

export function MaterialEditor({
  edit,
  disabled,
  apply,
  inlineActions = true,
}: {
  edit: ReturnType<typeof useMaterials>;
  disabled: boolean;
  inlineActions?: boolean;
  apply?: () => void;
}) {
  const [index, select] = useState(0);
  const { slots, values, dirty, update, cancel } = edit;
  const source = slots[index];
  if (!source) return null;
  const current = values[index];
  const base = source.original ?? source;
  const changeColor = (color: Triple) => update(index, { ...current, color });
  return (
    <fieldset disabled={disabled} className="finishEditor">
      <Select
        aria-label="Material slot"
        isDisabled={disabled}
        value={String(index)}
        onChange={(v) => select(Number(v))}
        items={slots.map((m, i) => ({
          id: String(i),
          label:
            String(i + 1).padStart(2, "0") +
            "  ·  " +
            (m.name || "Material") +
            (same(values[i], m.original ?? m) ? "" : "  · Edited"),
          icon: (
            <span
              className="swatch"
              style={{ background: hex(values[i].color) }}
            />
          ),
        }))}
      />
      <div className="row between">
        <strong>{source.base != null ? "Texture tint" : "Base color"}</strong>
        <Button
          size="sm"
          variant="ghost"
          isDisabled={disabled || same(current, base)}
          onPress={() => update(index, base)}
        >
          <RotateCcw /> Original
        </Button>
      </div>
      <div className="tintChips">
        {tints.map(([name, color]) => (
          <button
            type="button"
            key={color}
            title={name}
            aria-label={name + " tint"}
            aria-pressed={hex(current.color) === color}
            style={{ background: color }}
            onClick={() => changeColor(linear(color)!)}
          />
        ))}
      </div>
      <ColorField key={index} color={current.color} update={changeColor} />
      {(["roughness", "metallic"] as const).map((field) => {
        const label = field === "roughness" ? "Roughness" : "Metallic";
        return (
          <div key={field} className="finishFactor">
            <div className="row between">
              <strong>{label}</strong>
              <small>{Math.round(current[field] * 100)}%</small>
            </div>
            <Slider
              className="range"
              isDisabled={disabled}
              aria-label={label}
              minValue={0}
              maxValue={100}
              step={1}
              value={Math.round(current[field] * 100)}
              onChange={(v) =>
                update(index, { ...current, [field]: Number(v) / 100 })
              }
            />
          </div>
        );
      })}
      {source.base != null && (
        <small>White keeps the texture colors. A tint darkens them.</small>
      )}
      {source.normal != null && <small>Normal map included</small>}
      {source.orm != null && (
        <small>Roughness and metallic scale the texture values.</small>
      )}
      {dirty && inlineActions && (
        <div className="row gap">
          {apply ? (
            <Button isDisabled={disabled} size="sm" onPress={apply}>
              <Check />
              Apply materials
            </Button>
          ) : (
            <small>Applied on Choose area</small>
          )}
          <Button
            isDisabled={disabled}
            size="sm"
            variant="ghost"
            onPress={cancel}
          >
            Discard
          </Button>
        </div>
      )}
    </fieldset>
  );
}
