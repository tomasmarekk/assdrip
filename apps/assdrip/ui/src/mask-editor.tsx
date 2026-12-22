import { PanelHeading } from "./panels";
import { Badge, Button, Checkbox, Progress } from "@assdrip/ui";
import { useLayoutEffect, useRef, useState, useEffect } from "react";
import {
  Check,
  Eye,
  Paintbrush,
  Undo2,
  Redo2,
  Eraser,
  ScanEye,
  Info,
  Ellipsis,
  TriangleAlert,
} from "lucide-react";
import { Dialog, Range, Tool } from "./controls";
import { Property } from "./wardrobe-dialogs";
import type { Viewport } from "./viewport";
import type { Piece, Action, Clip } from "./api";
import type { Proposal } from "./coverage";
import type { PaintMode, PaintStats } from "./visibility";

export function CheckingCoverage({
  clip,
  layer,
  count,
  stop,
}: {
  clip: Clip;
  layer: string;
  count: number;
  stop: () => void;
}) {
  const done = Math.min(clip.frames, count);
  return (
    <Dialog title="Checking covered skin" icon={<ScanEye />} close={stop}>
      <p>Comparing the reference pose with every frame of {clip.name}.</p>
      <div className="maskProgress">
        <div className="row between">
          <strong>{clip.name}</strong>
          <small>
            {done} / {clip.frames}
          </small>
        </div>
        <p>Skipping loose fabric and open edges.</p>
        <Progress
          aria-label="Checked frames"
          value={done}
          maxValue={clip.frames}
        />
      </div>
      <Property label="Current layer">{layer}</Property>
      <Property label="Previous mask">Kept until you apply</Property>
      <div className="dialogActions">
        <Button variant="secondary" onPress={stop}>
          Cancel check
        </Button>
      </div>
    </Dialog>
  );
}

export function MaskEditor({
  view,
  item,
  proposal,
  busy,
  finish,
  clip,
}: {
  view: Viewport;
  item: Piece;
  proposal: Proposal;
  busy: boolean;
  finish: (action?: Action) => Promise<void>;
  clip?: Clip | null;
}) {
  const painter = useRef<ReturnType<Viewport["reviewMask"]>>(undefined);
  const [radius, resize] = useState(24);
  const [tool, choose] = useState<Exclude<PaintMode, "preview">>(
    proposal.spans.length ? "restore" : "hide",
  );
  const [preview, show] = useState(false);
  const [removing, confirm] = useState(false);
  const [options, expand] = useState(false);
  const [stats, report] = useState<PaintStats>({
    count: 0,
    undo: false,
    redo: false,
    empty: true,
  });
  const [checked, check] = useState(false);
  useLayoutEffect(() => {
    const paint = view.reviewMask(proposal, (state) => {
      report(state);
      check(false);
    });
    painter.current = paint;
    return () => {
      paint.dispose();
      painter.current = undefined;
    };
  }, [view, proposal]);
  useLayoutEffect(() => {
    painter.current?.mode(preview ? "preview" : tool, radius);
  }, [view, proposal, tool, preview, radius]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy && !removing && !e.defaultPrevented) {
        if (options) expand(false);
        else void finish();
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, finish, removing, options]);
  const scanned = proposal.frames > 0;
  const manual = !proposal.fitted && !scanned;
  const needsReview = !stats.empty && (item.opacityReview || !manual);
  const count = stats.count.toLocaleString("en");
  const apply = () =>
    void finish({
      type: "applyMask",
      id: item.id,
      revision: proposal.revision,
      spans: painter.current!.result(),
    });
  const visibilityCheck = needsReview && (
    <Checkbox isSelected={checked} isDisabled={busy} onChange={check}>
      <span>
        {item.opacityReview
          ? "I checked openings and transparency"
          : "I checked the openings"}
      </span>
    </Checkbox>
  );
  const warning = (
    <div className="infoBox caution">
      <TriangleAlert />
      Transparent materials look opaque here. Restore skin under lace and
      translucent panels.
    </div>
  );
  const clear = (
    <Button
      size="sm"
      variant="secondary"
      isDisabled={busy || stats.empty}
      onPress={() => painter.current?.clear()}
    >
      Clear mask
    </Button>
  );
  const toggle = (
    <Button
      size="sm"
      isDisabled={busy}
      variant="secondary"
      onPress={() => show(!preview)}
    >
      {preview
        ? "Return to mask"
        : scanned
          ? "Preview"
          : "Preview with garment"}
    </Button>
  );
  return (
    <>
      <aside className="right dock maskEditor">
        <PanelHeading
          icon={
            preview ? (
              checked ? (
                <Check />
              ) : (
                <Eye />
              )
            ) : proposal.fitted ? (
              <ScanEye />
            ) : tool === "hide" ? (
              <Paintbrush />
            ) : (
              <Eraser />
            )
          }
          title={
            manual && !preview ? "Edit covered skin" : "Review covered skin"
          }
          subtitle={
            preview
              ? "Preview with garment"
              : proposal.fitted
                ? "Fitted areas  /  Reference only"
                : scanned
                  ? "Auto visibility  /  " + clip?.name
                  : "Manual mask  /  " + item.name
          }
        >
          <Tool
            label="Mask options"
            disabled={busy}
            active={options}
            onPress={() => expand(!options)}
          >
            <Ellipsis />
          </Tool>
        </PanelHeading>
        <div className="panelScroll maskControls">
          {options && (
            <div className="maskOptions">
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy || stats.empty}
                onPress={() => {
                  expand(false);
                  painter.current?.clear();
                }}
              >
                Clear mask
              </Button>
              {item.masked && (
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={busy}
                  onPress={() => confirm(true)}
                >
                  Remove mask
                </Button>
              )}
            </div>
          )}
          {preview ? (
            <>
              <div className="row gap maskStatus">
                <Badge tone={checked ? "success" : "neutral"}>
                  {checked ? "Checked" : "Preview"}
                </Badge>
                <small>{count} hidden faces</small>
              </div>
              {item.opacityReview && !checked ? (
                warning
              ) : (
                <>
                  <Property label="Layer">{item.name}</Property>
                  {scanned && (
                    <Property label="Clip">
                      {clip?.name} · {proposal.frames} frames
                    </Property>
                  )}
                </>
              )}
              {visibilityCheck}
              {toggle}
              {(!item.opacityReview || checked) && (
                <p>
                  The mask stays with the garment and is inactive while the
                  layer is hidden.
                </p>
              )}
            </>
          ) : (
            <>
              {scanned && (
                <div className="row gap maskStatus">
                  <Badge tone="success">Checked</Badge>
                  <small>Reference + {proposal.frames} frames</small>
                </div>
              )}
              <div className="sculptTools maskTools">
                <Button
                  size="sm"
                  variant={tool === "restore" ? "primary" : "secondary"}
                  aria-pressed={tool === "restore"}
                  isDisabled={busy}
                  onPress={() => choose("restore")}
                >
                  <Eraser />
                  Restore
                </Button>
                <Button
                  size="sm"
                  variant={tool === "hide" ? "primary" : "secondary"}
                  aria-pressed={tool === "hide"}
                  isDisabled={busy}
                  onPress={() => choose("hide")}
                >
                  <Paintbrush />
                  Hide
                </Button>
              </div>
              <div className="maskRadius">
                <div className="row between">
                  <span>Mask radius</span>
                  <output>{radius} mm</output>
                </div>
                <Range
                  min={4}
                  max={90}
                  label="Mask radius"
                  value={radius}
                  disabled={busy}
                  change={resize}
                />
              </div>
              <Property label="Hidden faces">{count}</Property>
              {proposal.fitted && (
                <div className="infoBox">
                  <Info />
                  Free fabric is excluded. Restore skin at openings, then check
                  in motion.
                </div>
              )}
              {manual && (
                <div className="row gap mintKey">
                  <Badge tone="success">Mint</Badge>
                  <small>Hidden skin</small>
                </div>
              )}
              <div className="row brushKeys">
                <kbd>Shift</kbd>
                <small>
                  {proposal.fitted
                    ? "Reverse"
                    : tool === "hide"
                      ? "Restore"
                      : "Hide"}
                </small>
                <kbd>Alt</kbd>
                <small>Orbit</small>
              </div>
              <div className="row brushHistory">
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
                <small>Edit history</small>
                <kbd>Ctrl Z</kbd>
              </div>
              {scanned ? (
                <>
                  <div className="row gap maskPair">
                    {clear}
                    {toggle}
                  </div>
                  {!item.opacityReview && (
                    <div className="infoBox">
                      <Info />
                      Rotate the view to check both sides of each opening.
                    </div>
                  )}
                </>
              ) : (
                <>
                  {manual && clear}
                  {toggle}
                </>
              )}
              {item.opacityReview && warning}
              {visibilityCheck}
              {manual && (
                <p>
                  Only this garment is shown. Contact checks still use the whole
                  body.
                </p>
              )}
            </>
          )}
        </div>
        <div className="panelFooter">
          <Button
            isDisabled={
              busy ||
              (needsReview && !checked) ||
              (!stats.empty && !stats.count) ||
              (!item.masked && stats.empty)
            }
            onPress={() => (stats.empty ? confirm(true) : apply())}
          >
            {stats.empty && item.masked ? "Remove mask" : "Apply mask"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            isDisabled={busy}
            onPress={() => void finish()}
          >
            Cancel
          </Button>
        </div>
      </aside>
      {removing && (
        <Dialog
          icon={<Eraser />}
          title="Remove this mask?"
          close={() => confirm(false)}
        >
          <p>
            Clear the mask on {item.name}. The underlying body will be visible
            again.
          </p>
          <Property label="Hidden faces">
            {view.maskCount(item.id).toLocaleString("en")} → 0
          </Property>
          <div className="infoBox">
            <Info />
            Other layers keep their masks.
          </div>
          <div className="dialogActions">
            <Button
              variant="secondary"
              isDisabled={busy}
              onPress={() => confirm(false)}
            >
              Keep mask
            </Button>
            <Button
              variant="danger"
              isDisabled={busy}
              onPress={() => {
                confirm(false);
                void finish({
                  type: "applyMask",
                  id: item.id,
                  revision: proposal.revision,
                  spans: [],
                });
              }}
            >
              Remove mask
            </Button>
          </div>
        </Dialog>
      )}
    </>
  );
}
