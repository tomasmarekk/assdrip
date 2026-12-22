import { PanelHeading } from "./panels";
import { Button, Checkbox } from "@assdrip/ui";
import { useLayoutEffect, useRef, useState, useEffect } from "react";
import { Check, Eye, Paintbrush, Undo2, Redo2, Eraser } from "lucide-react";
import { Range, Tool } from "./controls";
import type { Viewport } from "./viewport";
import type { Piece, Action } from "./api";
import type { Proposal } from "./coverage";
import type { PaintMode, PaintStats } from "./visibility";

export function MaskEditor({
  view,
  item,
  proposal,
  busy,
  finish,
}: {
  view: Viewport;
  item: Piece;
  proposal: Proposal;
  busy: boolean;
  finish: (action?: Action) => Promise<void>;
}) {
  const painter = useRef<ReturnType<Viewport["reviewMask"]>>(undefined);
  const [radius, resize] = useState(24);
  const [mode, choose] = useState<PaintMode>(
    proposal.spans.length ? "restore" : "hide",
  );
  const [stats, report] = useState<PaintStats>({
    count: 0,
    undo: false,
    redo: false,
    empty: true,
  });
  const [checked, check] = useState(false);
  useLayoutEffect(() => {
    const paint = view.reviewMask(proposal, report);
    painter.current = paint;
    return () => {
      paint.dispose();
      painter.current = undefined;
    };
  }, [view, proposal]);
  useLayoutEffect(() => {
    painter.current?.mode(mode, radius);
  }, [view, proposal, mode, radius]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy && !e.defaultPrevented) void finish();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, finish]);
  const needsReview =
    (!!item.opacityReview || !!proposal.fitted) && !stats.empty;
  return (
    <>
      <aside className="right fitting dock">
        <PanelHeading
          icon={<Eye />}
          title="Body visibility"
          subtitle={
            item.name +
            " / " +
            (proposal.fitted
              ? "Fitted areas"
              : proposal.frames
                ? "Check clip"
                : "Paint mask")
          }
        />
        <div className="panelScroll">
          <div className="section">
            <p>
              {proposal.fitted
                ? "Reference pose only. Free fabric is excluded. Restore skin at cutouts and cuffs, then check the result in motion."
                : proposal.frames
                  ? "Checked the reference pose and " +
                    proposal.frames +
                    " frames of bone motion. Free fabric was excluded. Check openings and edges before applying."
                  : "Paint only where this garment always covers the body. The mask stays with the layer when saved or exported."}
            </p>
            <div className="row gap">
              <Button
                size="sm"
                isDisabled={busy}
                onPress={() => choose("restore")}
                variant={mode === "restore" ? "primary" : "secondary"}
              >
                <Eraser />
                Restore
              </Button>
              <Button
                size="sm"
                isDisabled={busy}
                onPress={() => choose("hide")}
                variant={mode === "hide" ? "primary" : "secondary"}
              >
                <Paintbrush />
                Hide
              </Button>
            </div>
            <Button
              size="sm"
              isDisabled={busy}
              variant={mode === "preview" ? "primary" : "secondary"}
              onPress={() => choose(mode === "preview" ? "restore" : "preview")}
            >
              <Eye />
              {mode === "preview" ? "Return to mask" : "Preview with garment"}
            </Button>
          </div>
          {mode !== "preview" && (
            <div className="section">
              <div className="row between">
                <strong>Brush radius</strong>
                <small>{radius} mm</small>
              </div>
              <Range
                min={4}
                max={90}
                label="Mask radius"
                value={radius}
                change={resize}
              />
              <p>
                Drag on the body. Mint marks skin that will be hidden. Hold
                Shift to reverse the brush.
              </p>
              <div className="row between">
                <div className="row gap">
                  <Tool
                    disabled={busy || !stats.undo}
                    label="Undo stroke (Ctrl+Z)"
                    onPress={() => painter.current?.history(false)}
                  >
                    <Undo2 />
                  </Tool>
                  <Tool
                    disabled={busy || !stats.redo}
                    label="Redo stroke (Ctrl+Shift+Z)"
                    onPress={() => painter.current?.history(true)}
                  >
                    <Redo2 />
                  </Tool>
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  isDisabled={busy || stats.empty}
                  onPress={() => painter.current?.clear()}
                >
                  Clear mask
                </Button>
              </div>
            </div>
          )}
          <div className="section">
            <h3>{stats.count.toLocaleString()} hidden faces</h3>
            <p>
              Contact checks always use the full body. Only this garment is
              shown in the preview.
            </p>
            {needsReview && (
              <>
                <p>
                  {item.opacityReview
                    ? "Transparent materials look opaque here. Restore skin under lace and translucent panels."
                    : "Rotate the view to check both sides of each opening."}
                </p>
                <Checkbox isSelected={checked} onChange={check}>
                  <span>
                    {proposal.fitted
                      ? "I checked openings and transparency"
                      : "I checked transparent areas"}
                  </span>
                </Checkbox>
              </>
            )}
          </div>
        </div>
        <div className="panelFooter setupFooter">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy}
            onPress={() => void finish()}
          >
            Cancel
          </Button>

          <Button
            size="sm"
            isDisabled={
              busy ||
              (needsReview && !checked) ||
              (!stats.empty && !stats.count) ||
              (!item.masked && stats.empty)
            }
            onPress={() =>
              void finish({
                type: "applyMask",
                id: item.id,
                revision: proposal.revision,
                spans: painter.current!.result(),
              })
            }
          >
            <Check />
            {stats.empty ? "Remove mask" : "Apply mask"}
          </Button>
        </div>
      </aside>
    </>
  );
}
