import { Button, Checkbox, Label, Slider } from "@heroui/react";
import { ChevronDown, ChevronUp, Layers3 } from "lucide-react";
import { useState } from "react";
import type { Action, Layering, Piece } from "./api";
import "./layering.css";

const standard: Layering = {
  enabled: true,
  thicknessMm: 3,
  pushOut: true,
  tuckIn: false,
  underCollar: false,
  outward: 100,
  inward: 100,
};

export function Amount({
  label,
  value,
  max,
  hint,
  disabled,
  commit,
}: {
  label: string;
  value: number;
  max: number;
  hint: string;
  disabled: boolean;
  commit: (n: number) => void;
}) {
  const [draft, setDraft] = useState<number>();
  const unit = max === 12 ? " mm" : "%";
  return (
    <div title={hint} className="layerAmount">
      <div className="row between">
        <span>{label}</span>
        <output>
          {draft ?? value}
          {unit}
        </output>
      </div>
      <Slider
        className="range"
        minValue={0}
        maxValue={max}
        step={1}
        aria-label={label}
        isDisabled={disabled}
        value={draft ?? value}
        onChange={(v) => setDraft(Number(v))}
        onChangeEnd={(v) => {
          setDraft(undefined);
          if (Number(v) !== value) commit(Number(v));
        }}
      >
        <Slider.Track>
          <Slider.Fill />
          <Slider.Thumb />
        </Slider.Track>
      </Slider>
    </div>
  );
}

export function LayerPanel({
  item,
  pieces,
  preview,
  disabled,
  run,
}: {
  item: Piece;
  pieces: Piece[];
  preview: boolean;
  disabled: boolean;
  run: (action: Action) => void;
}) {
  const [expanded, expand] = useState(false);
  const settings = item.layering ?? standard;
  const modified = Object.entries(standard).some(
    ([k, v]) => (settings[k as keyof Layering] ?? false) !== v,
  );
  if (!item.visible || !item.fit || (pieces.length < 2 && !modified))
    return null;
  const index = pieces.findIndex((p) => p.id === item.id);
  const participates = (p: Piece) =>
    p.visible && p.fit && p.layering?.enabled !== false;
  const above = pieces.slice(index + 1).filter(participates);
  const below = pieces.slice(0, index).filter(participates);
  const change = (patch: Partial<Layering>) =>
    run({
      type: "setLayering",
      id: item.id,
      revision: item.revision,
      settings: { ...settings, ...patch },
    });
  function flag(
    key: "enabled" | "pushOut" | "underCollar",
    label: string,
    hint: string,
  ) {
    return (
      <Checkbox
        aria-label={label}
        isSelected={settings[key] ?? false}
        isDisabled={disabled}
        onChange={(v) => change({ [key]: v })}
      >
        <Checkbox.Content>
          <Checkbox.Control>
            <Checkbox.Indicator />
          </Checkbox.Control>
          <Label>
            <span title={hint}>{label}</span>
          </Label>
        </Checkbox.Content>
      </Checkbox>
    );
  }
  const position =
    above.length && below.length
      ? "Middle"
      : above.length
        ? "Inner"
        : below.length
          ? "Outer"
          : "Solo";
  return (
    <section className="layerPanel">
      <Button
        size="sm"
        variant="tertiary"
        aria-expanded={expanded}
        className="layerPanelToggle"
        onPress={() => expand(!expanded)}
      >
        <Layers3 />
        Layer spacing
        <span>{settings.enabled ? settings.thicknessMm + " mm" : "Off"}</span>
        {expanded ? <ChevronUp /> : <ChevronDown />}
      </Button>
      {expanded && (
        <div className="layerOptions stack">
          <div className="row between">
            <strong>
              {settings.enabled ? position + " layer" : "Excluded"}
            </strong>
            <Button
              size="sm"
              variant="ghost"
              isDisabled={disabled || !modified}
              onPress={() => change(standard)}
            >
              Reset
            </Button>
          </div>
          {flag(
            "enabled",
            "Include in spacing",
            "Turn off for accessories that should stay in place without moving other clothing.",
          )}
          {settings.enabled ? (
            <div className="stack layerTuning">
              {!preview ? (
                <small>Turn on Spacing in Layers to see the result.</small>
              ) : !above.length && !below.length ? (
                <small>Show a second fitted layer to see the effect.</small>
              ) : (
                <small>
                  {!!above.length && (
                    <span>Under {above.map((p) => p.name).join(", ")}.</span>
                  )}
                  {!!below.length && (
                    <span>Over {below.map((p) => p.name).join(", ")}.</span>
                  )}
                </small>
              )}
              {(below.length > 0 || settings.tuckIn) && (
                <div>
                  <Amount
                    label="Follow inner layers"
                    value={
                      settings.tuckIn
                        ? 100 - (settings.tuckStrength ?? 100)
                        : 100
                    }
                    max={100}
                    disabled={disabled}
                    hint="Reduce the bulk of a shirt under a jacket. Frozen points and rigid layers stay in place."
                    commit={(follow) =>
                      change({
                        tuckIn: follow < 100,
                        tuckStrength: follow < 100 ? 100 - follow : 100,
                      })
                    }
                  />
                  <div className="row between">
                    <small>Closer to body</small>
                    <small>Keep volume</small>
                  </div>
                  <small>
                    Lower this to compress the clothes underneath where there is
                    room.
                  </small>
                </div>
              )}
              <Amount
                label="Fabric thickness"
                value={settings.thicknessMm}
                max={12}
                disabled={disabled}
                hint="The target gap is half the combined thickness of two garments."
                commit={(thicknessMm) => change({ thicknessMm })}
              />
              {flag(
                "pushOut",
                "Push outer layers away",
                "Create space for this garment under pieces higher in the Layers list.",
              )}

              {flag(
                "underCollar",
                "Under shirt collar",
                "Keep neck bands beneath the collar and allow the chest panel to lift over the shirt.",
              )}
              <details>
                <summary>Flexibility</summary>
                <p>
                  Expand out lets this layer make room for clothes underneath.
                  Compress in lets an outer layer tuck it closer to the body.
                  Set either to 0% to lock that direction.
                </p>
                <Amount
                  label="Expand out"
                  value={settings.outward}
                  max={100}
                  disabled={disabled}
                  hint="How far this garment can move out when pushed by layers underneath."
                  commit={(outward) => change({ outward })}
                />
                <Amount
                  label="Compress in"
                  value={settings.inward}
                  max={100}
                  disabled={disabled}
                  hint="How far this garment can be tucked in by an outer layer."
                  commit={(inward) => change({ inward })}
                />
              </details>
            </div>
          ) : (
            <small>
              This piece keeps its fitted shape and leaves the other layers
              alone.
            </small>
          )}
          <small>
            Saved with this garment. Spacing applies to the combined outfit
            export.
          </small>
        </div>
      )}
    </section>
  );
}
