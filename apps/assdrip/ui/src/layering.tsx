import { Button, Checkbox, Slider } from "@assdrip/ui";
import { useState } from "react";
import type { Action, Layering, Piece } from "./api";
import { Info, Eye } from "lucide-react";
import { LayerThumb } from "./layers";
import type { Viewport } from "./viewport";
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
  preview,
}: {
  label: string;
  value: number;
  max: number;
  hint: string;
  disabled: boolean;
  commit: (n: number) => void;
  preview?: (n?: number) => void;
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
        onChange={(v) => {
          setDraft(Number(v));
          preview?.(Number(v));
        }}
        onChangeEnd={(v) => {
          setDraft(undefined);
          preview?.();
          if (Number(v) !== value) commit(Number(v));
        }}
      />
    </div>
  );
}

export function LayerPanel({
  view,
  item,
  pieces,
  preview,
  disabled,
  run,
}: {
  view?: Viewport;
  item: Piece;
  pieces: Piece[];
  preview: boolean;
  disabled: boolean;
  run: (action: Action) => void;
}) {
  const settings = item.layering ?? standard;
  const follow = settings.tuckIn ? 100 - (settings.tuckStrength ?? 100) : 100;
  if (!preview && item.fit && item.visible)
    return (
      <>
        <div className="infoBox">
          <Info />
          Turn on spacing in Layers to see the combined result.
        </div>
        <div className="summaryProperty row between">
          <small>Follow inner layers</small>
          <span>{follow}%</span>
        </div>
        <div className="summaryProperty row between">
          <small>Fabric thickness</small>
          <span>{settings.thicknessMm} mm</span>
        </div>
        {!pieces.some(
          (p) =>
            p.visible &&
            p.fit &&
            p.id !== item.id &&
            p.layering?.enabled !== false,
        ) && <p>A second visible fitted layer is required.</p>}
      </>
    );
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
        <span>
          <span title={hint}>{label}</span>
        </span>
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
      <div className="layerOptions stack">
        {flag(
          "enabled",
          "Include this garment",
          "Turn off for accessories that should stay in place without moving other clothing.",
        )}
        {settings.enabled ? (
          <div className="stack layerTuning">
            {(below.length > 0 || settings.tuckIn) && (
              <div className="stack followAmount">
                <Amount
                  label="Follow inner layers"
                  value={follow}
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
            <h3>Flexibility</h3>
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
          </div>
        ) : (
          <>
            <div className="infoBox">
              <Info />
              This piece keeps its fitted shape. It leaves the other layers
              unchanged.
            </div>
            <div className="row dialogItem outfitSingle">
              <span className="outfitThumb">
                <LayerThumb piece={item} ready={!disabled} view={view} />
              </span>
              <div className="grow">
                <strong>{item.name}</strong>
                <small>Excluded from spacing</small>
              </div>
              <Button
                size="sm"
                variant="ghost"
                aria-label={"Hide " + item.name + " in preview"}
                isDisabled={disabled}
                onPress={() =>
                  run({ type: "show", id: item.id, visible: false })
                }
              >
                <Eye />
              </Button>
            </div>
          </>
        )}
        {settings.enabled && (
          <>
            <p>
              Spacing affects the combined outfit in preview and export. Brush
              edits use the original fitted shape.
            </p>
            <details open={settings.underCollar || undefined}>
              <summary>Layer options</summary>
              <div className="stack">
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
                {settings.enabled && (
                  <>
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
                  </>
                )}
                <small>
                  Lower Follow inner layers to compress the clothes underneath
                  where there is room. Set either flexibility value to 0% to
                  lock that direction.
                </small>
              </div>
            </details>
          </>
        )}
      </div>
    </section>
  );
}
