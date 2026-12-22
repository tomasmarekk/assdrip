import { Button, Slider, Select } from "@assdrip/ui";
import { RotateCcw, Check, Info } from "lucide-react";
import { useLayoutEffect, useState } from "react";
import type { Piece, Finish, Triple } from "./api";
import type { Viewport } from "./viewport";
import { hex, linear, same, factors, overrides } from "./finish";
import "./material-editor.css";

const reviewTints = [
  ["Black", "#161719"],
  ["Charcoal", "#424041"],
  ["Brown", "#65443f"],
  ["Sage", "#5e746c"],
  ["Ivory", "#eeeeee"],
] as const;
const tints = [
  ["White", "#ffffff"],
  ["Grey", "#616161"],
  ["Graphite", "#303037"],
  ["Espresso", "#221a1a"],
  ["Wine", "#502733"],
  ["Pine", "#35443a"],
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
    </div>
  );
}

export function MaterialEditor({
  edit,
  disabled,
  apply,
  inlineActions = true,
  review = false,
}: {
  edit: ReturnType<typeof useMaterials>;
  disabled: boolean;
  inlineActions?: boolean;
  review?: boolean;
  apply?: () => void;
}) {
  const [index, select] = useState(0);
  const { slots, values, dirty, update, cancel } = edit;
  const source = slots[index];
  if (!source) return null;
  const current = values[index];
  const base = source.original ?? source;
  const palette = review ? reviewTints : tints;
  const activeColor = hex(current.color).toLowerCase();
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
      {!review && (
        <div className="row between">
          <strong>{source.base != null ? "Texture tint" : "Base color"}</strong>
          <small>sRGB</small>
        </div>
      )}
      <div
        className="tintChips"
        role="group"
        aria-label={source.base != null ? "Texture tint" : "Base color"}
      >
        {palette.map(([name, color]) => (
          <button
            type="button"
            key={color}
            title={name}
            aria-label={name + " tint"}
            aria-pressed={activeColor === color}
            style={{
              background: color,
              color:
                color === "#ffffff" || color === "#eeeeee" ? "black" : "white",
            }}
            onClick={() => changeColor(linear(color)!)}
          >
            {activeColor === color && <Check />}
          </button>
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
      <div className="infoBox">
        <Info />
        {source.orm != null
          ? "Packed ORM channels scale roughness and metallic."
          : source.base != null
            ? "White keeps the original texture colors. Use a darker tint to shade the texture."
            : "Choose a base color. Roughness and metallic control reflections."}
      </div>
      <Button
        size="sm"
        variant="secondary"
        isDisabled={disabled || same(current, base)}
        onPress={() => update(index, base)}
      >
        <RotateCcw /> Original
      </Button>
      {source.normal != null && <small>Normal map included</small>}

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
