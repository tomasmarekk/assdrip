import { Button, Slider, Select } from "@assdrip/ui";
import {
  RotateCcw,
  Check,
  Info,
  TriangleAlert,
  X,
  Palette,
} from "lucide-react";
import { useLayoutEffect, useState, useRef } from "react";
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
const solids = [
  ["Black", "#18181a"],
  ["Charcoal", "#414145"],
  ["Stone", "#7b7568"],
  ["Brass", "#a18964"],
  ["Silver", "#b0b0b0"],
  ["Ivory", "#ededed"],
];
export function useMaterials(item: Piece, view?: Viewport) {
  const [pending, change] = useState<{ revision: number; values: Finish[] }>();
  const slots = item.materials;
  const active =
    pending?.revision === item.revision ? pending.values : undefined;
  const values = active ?? slots;
  const changed = active ? slots.filter((m, i) => !same(m, active[i])) : [];
  const edited = changed.length;
  const [invalid, validate] = useState<string>();
  const dirty = edited > 0;

  useLayoutEffect(() => {
    if (active) return view?.previewMaterials(item, active);
  }, [active, item, view]);
  return {
    slots,
    values,
    dirty,
    edited,
    changed,
    invalid,
    validate,
    update: (index: number, m: Finish) => {
      validate(undefined);
      const next = values.slice();
      next[index] = factors(m);
      change({ revision: item.revision, values: next });
    },
    cancel: () => {
      validate(undefined);
      change(undefined);
    },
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
  invalid,
  validate,
}: {
  color: Triple;
  update: (color: Triple) => void;
  invalid?: string;
  validate: (value?: string) => void;
}) {
  const code = hex(color);
  const text = useRef<HTMLInputElement>(null);
  return (
    <div className="tintValue">
      <input
        type="text"
        spellCheck={false}
        aria-label="Hex color"
        aria-invalid={invalid !== undefined}
        value={invalid ?? code.toUpperCase()}
        maxLength={7}
        ref={text}
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => {
          const value = e.currentTarget.value;
          const parsed = linear(value);
          if (parsed) update(parsed);
          else validate(value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape" && invalid !== undefined) {
            e.stopPropagation();
            validate();
          }
          if (e.key === "Enter" && invalid === undefined)
            e.currentTarget.blur();
        }}
      />
      <button
        type="button"
        aria-label="Clear hex color"
        onClick={() => {
          validate("");
          text.current?.focus();
        }}
      >
        <X />
      </button>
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
  const palette = review ? reviewTints : source.base != null ? tints : solids;
  const invalid = edit.invalid !== undefined;
  const activeColor = hex(current.color).toLowerCase();
  const changeColor = (color: Triple) => update(index, { ...current, color });
  const picker = (
    <label className="chooseColor" title="Choose a custom color">
      <input
        type="color"
        aria-label="Choose tint"
        value={activeColor}
        onChange={(e) => changeColor(linear(e.currentTarget.value)!)}
      />
      <Palette />
    </label>
  );
  return (
    <fieldset disabled={disabled} className="finishEditor">
      <div className="finishSlot">
        {picker}
        <Select
          aria-label="Material slot"
          isDisabled={disabled || invalid}
          value={String(index)}
          onChange={(v) => select(Number(v))}
          items={slots.map((m, i) => ({
            id: String(i),
            label:
              String(i + 1).padStart(2, "0") + "  ·  " + (m.name || "Material"),
            icon: (
              <span
                className="swatch"
                style={{ background: hex(values[i].color) }}
              />
            ),
          }))}
        />
      </div>
      {!review && (
        <div className="row between">
          <strong>{source.base != null ? "Texture tint" : "Base color"}</strong>
          <small>sRGB</small>
        </div>
      )}
      {!invalid && (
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
                  color === "#ffffff" || color === "#eeeeee"
                    ? "black"
                    : "white",
              }}
              onClick={() => changeColor(linear(color)!)}
            >
              {activeColor === color && <Check />}
            </button>
          ))}
        </div>
      )}
      <div className="hexRow">
        <ColorField
          key={index}
          color={current.color}
          update={changeColor}
          invalid={edit.invalid}
          validate={edit.validate}
        />
      </div>
      {invalid ? (
        <div role="alert" className="infoBox caution">
          <TriangleAlert />
          Enter six hexadecimal digits, such as #B6A789.
        </div>
      ) : (
        <>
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
          {(review || source.orm != null || source.base != null) && (
            <div className="infoBox">
              <Info />
              {source.orm != null
                ? "Packed ORM channels scale roughness and metallic."
                : source.base != null
                  ? "White keeps the original texture colors. Use a darker tint to shade the texture."
                  : "Choose a base color. Roughness and metallic control reflections."}
            </div>
          )}
        </>
      )}
      <Button
        size="sm"
        variant="secondary"
        isDisabled={disabled || (!invalid && same(current, base))}
        onPress={() => update(index, base)}
      >
        <RotateCcw /> Original
      </Button>
      {!invalid && !review && source.base == null && source.orm == null && (
        <p>The source material stays unchanged.</p>
      )}
      {source.normal != null && <small>Normal map included</small>}

      {(dirty || invalid) && inlineActions && (
        <div className="row gap">
          {apply ? (
            <Button isDisabled={disabled || invalid} size="sm" onPress={apply}>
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
