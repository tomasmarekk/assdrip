import { Button, Checkbox, IconButton, Tooltip } from "@assdrip/ui";
import { Ellipsis, RefreshCw, Shirt } from "lucide-react";
import { useState } from "react";
import { Clearance } from "./area-settings";
import { Amount } from "./layering";
import { PanelHeading } from "./panels";
import { identity } from "./zones";
import type { Action, Piece } from "./api";
import type { Viewport } from "./viewport";

export function NecklinePanel({
  item,
  view,
  disabled,
  run,
  back,
}: {
  item: Piece;
  view: Viewport;
  disabled: boolean;
  run: (a: Action) => Promise<boolean | undefined>;
  back: () => void;
}) {
  const [spacing, setSpacing] = useState(40);
  const [auto, align] = useState(true);
  const [ease, allow] = useState(item.clearance ?? 3);
  const [help, details] = useState(false);
  const changed = ease !== (item.clearance ?? 3);
  // The original strap editor allowed -8 to +12 mm per side.
  const offset = (spacing - 40) / 5;
  const refit = (whole: boolean) =>
    run({
      type: "neckline",
      id: item.id,
      offset,
      ease: whole && changed ? ease : undefined,
    });
  async function apply() {
    const ok = auto
      ? await refit(true)
      : changed
        ? await run({
            type: "adjustFit",
            id: item.id,
            revision: item.revision,
            ease,
            placement: identity,
          })
        : await run({
            type: "solve",
            id: item.id,
            mode: "conform",
            distance: 60,
            passes: 4,
          });
    if (ok) back();
  }
  return (
    <>
      <PanelHeading
        icon={<Shirt />}
        title="Dress"
        subtitle="Inspector  /  Neckline"
      >
        <IconButton
          aria-label="Neckline options"
          isActive={help}
          onPress={() => details(!help)}
        >
          <Ellipsis />
        </IconButton>
      </PanelHeading>
      <div className="panelScroll necklinePanel">
        <div className="fitEase fitMethod" role="group" aria-label="Inspector">
          <Button size="sm" variant="ghost" aria-pressed={false} onPress={back}>
            General
          </Button>
          <Button
            size="sm"
            variant="ghost"
            aria-pressed={true}
            onPress={() => details(false)}
          >
            Dress
          </Button>
        </div>
        <div className="row equal">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={disabled}
            onPress={() => view.inspectNeckline(item.id, false)}
          >
            Front detail
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={disabled}
            onPress={() => view.inspectNeckline(item.id, true)}
          >
            Side detail
          </Button>
        </div>
        <Amount
          label="Strap spacing"
          max={100}
          value={spacing}
          commit={setSpacing}
          disabled={disabled || !auto}
          hint="40% is the automatic fit. Each 5% moves the straps by 1 mm per side."
        />
        <Checkbox
          isSelected={auto}
          isDisabled={disabled}
          onChange={align}
          aria-label="Auto-place at shoulders"
        >
          <span>Auto-place at shoulders</span>
        </Checkbox>
        <h3>Fit</h3>
        <Clearance ease={ease} allow={allow} />
        <Tooltip content="Rebuild the collar and straps from the original mesh. Keep the current bodice, skirt and clearance.">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={disabled || !auto}
            onPress={() => void refit(false)}
          >
            <RefreshCw />
            Refit neckline
          </Button>
        </Tooltip>
        <p>
          {auto
            ? "Review thin straps from both sides before transferring weights."
            : "Fit to body keeps your current strap layout without rebuilding the neckline."}
        </p>
        {help && (
          <>
            <p>
              {item.name} ·{" "}
              {offset === 0
                ? "Automatic spacing"
                : Math.abs(offset) +
                  " mm " +
                  (offset < 0 ? "in" : "out") +
                  " per side"}
            </p>
            <p>
              Refit neckline replaces the collar and strap shape and weights.
              Fit to body also applies clearance to the dress. Undo restores the
              previous fit.
            </p>
            <Button
              size="sm"
              variant="secondary"
              onPress={() => setSpacing(40)}
              isDisabled={disabled || spacing === 40}
            >
              Reset strap spacing
            </Button>
          </>
        )}
      </div>
      <div className="panelFooter">
        <Button size="sm" isDisabled={disabled} onPress={() => void apply()}>
          Fit to body
        </Button>
        <Button size="sm" variant="ghost" onPress={back}>
          Cancel
        </Button>
      </div>
    </>
  );
}
