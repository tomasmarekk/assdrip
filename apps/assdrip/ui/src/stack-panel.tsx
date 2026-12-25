import { useEffect, useState } from "react";
import { Button, Spinner } from "@assdrip/ui";
import { Check, Crosshair, Layers3, TriangleAlert } from "lucide-react";
import { PanelAction, PanelHeading } from "./panels";
import {
  currentStack,
  fittedStack,
  stackSpots,
  type StackReport,
} from "./stack-check";
import type { Piece } from "./api";
import type { Viewport } from "./viewport";

export type StackStatus = {
  profile?: string;
  report?: StackReport;
  running: boolean;
  spacing: boolean;
};

export function StackPanel({
  status: { report: last, profile, running, spacing },
  pieces,
  disabled,
  view,
  reference,
  preview,
  isolated,
  toggleSpacing,
  toggleIsolation,
  check,
  back,
}: {
  status: StackStatus;
  pieces: Piece[];
  disabled: boolean;
  view: Viewport;
  reference: boolean;
  preview: boolean;
  isolated: boolean;
  toggleSpacing: () => void;
  toggleIsolation: () => void;
  check: () => void;
  back: () => void;
}) {
  const layers = fittedStack(pieces);
  const report = last && currentStack(last, profile, pieces) ? last : undefined;
  const name = (index: number) => {
    const layer = layers[index];
    return layers.some((p) => p.id !== layer.id && p.name === layer.name)
      ? `#${index + 1} ${layer.name}`
      : layer.name;
  };
  const skipped = pieces.filter((p) => p.visible && !p.fit).length;
  const [focus, select] = useState<{ row: number; spot: number }>();
  const [unavailable, missing] = useState(false);
  const selected = focus && report?.contacts[focus.row];
  const spots = selected ? stackSpots(selected) : [];
  useEffect(() => {
    select(undefined);
    missing(false);
    return () => view.clearStackMark();
  }, [report, view, pieces, isolated, preview]);
  useEffect(() => {
    if (!reference) select(undefined);
  }, [reference]);
  function locate(row: number, spot: number) {
    if (!report) return;
    const contact = report.contacts[row];
    const points = stackSpots(contact)[spot];
    const located = !!points && view.locateStack(report, points);
    select(located ? { row, spot } : undefined);
    missing(!located);
  }
  return (
    <>
      <PanelHeading
        icon={<Layers3 />}
        title="Check outfit"
        subtitle="Reference pose · Layer spacing"
      />
      <div className="panelScroll stackCheck">
        <p>
          Checks visible fitted layers against the full body and each layer
          below them after spacing. Body masks do not affect this check.
        </p>
        {skipped > 0 && (
          <small>
            {skipped} unfitted {skipped === 1 ? "layer" : "layers"} skipped.
          </small>
        )}
        {running || spacing ? (
          <div className="row" role="status">
            <Spinner />
            {spacing ? "Preparing layer spacing…" : "Checking intersections…"}
          </div>
        ) : report ? (
          <>
            <div
              className={report.contacts.length ? "infoBox caution" : "infoBox"}
              role="status"
            >
              {report.contacts.length ? <TriangleAlert /> : <Check />}
              <span>
                {report.contacts.length
                  ? `Crossings in ${report.contacts.length} of ${report.checks} ${report.checks === 1 ? "check" : "checks"}.`
                  : `No triangle crossings found in ${report.checks} ${report.checks === 1 ? "check" : "checks"}.`}
              </span>
            </div>
            {report.contacts.length > 0 && (
              <>
                <small>
                  Choose a pair to focus the camera. Counts refer to crossed
                  triangles on the outer layer.
                </small>
                {report.contacts.map(({ outer, inner, count, marks }, row) => {
                  const target = inner === null ? "Body" : name(inner);
                  const pair = name(outer) + " × " + target;
                  const total =
                    count.toLocaleString("en") +
                    (count === 1 ? " triangle" : " triangles");
                  return (
                    <div className="stack" key={row} title={pair}>
                      <PanelAction
                        icon={<Crosshair />}
                        title={name(outer)}
                        subtitle={total + " × " + target}
                        aria-label={pair + " · " + total}
                        aria-pressed={focus?.row === row}
                        isDisabled={disabled || isolated || !preview}
                        onPress={() => locate(row, 0)}
                      />
                      {focus?.row === row && (
                        <>
                          {spots.length > 1 && (
                            <div className="row between">
                              <small role="status">
                                Spot {focus.spot + 1} of {spots.length}
                              </small>
                              <Button
                                size="sm"
                                variant="secondary"
                                isDisabled={disabled}
                                onPress={() =>
                                  locate(row, (focus.spot + 1) % spots.length)
                                }
                              >
                                Next spot
                              </Button>
                            </div>
                          )}
                          {marks.length < count && (
                            <small>
                              Showing {marks.length} sampled triangles.
                            </small>
                          )}
                        </>
                      )}
                    </div>
                  );
                })}
                {unavailable && (
                  <p role="alert">
                    Could not locate this result. Refresh the spacing and check
                    again.
                  </p>
                )}
              </>
            )}
          </>
        ) : (
          <small>
            Ready to check {layers.length} fitted{" "}
            {layers.length === 1 ? "layer" : "layers"}.
          </small>
        )}
        <small>
          Only intersecting triangles in the reference pose are counted.
          Enclosed surfaces and animation need separate inspection.
        </small>
        {isolated ? (
          <Button size="sm" isDisabled={disabled} onPress={toggleIsolation}>
            Exit isolation
          </Button>
        ) : !preview ? (
          <Button size="sm" isDisabled={disabled} onPress={toggleSpacing}>
            Enable spacing to locate
          </Button>
        ) : null}
      </div>
      <div className="panelFooter">
        <Button isDisabled={disabled || spacing} onPress={check}>
          {report ? "Check again" : "Check outfit"}
        </Button>
        <Button size="sm" variant="ghost" isDisabled={disabled} onPress={back}>
          Back to inspector
        </Button>
      </div>
    </>
  );
}
