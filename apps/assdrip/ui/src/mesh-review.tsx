import { Button, Progress } from "@assdrip/ui";
import {
  Check,
  ChevronRight,
  Ellipsis,
  ScanLine,
  Scissors,
  Split,
  TriangleAlert,
} from "lucide-react";
import { useLayoutEffect, useMemo, useState } from "react";
import type { Piece } from "./api";
import type { Viewport } from "./viewport";
import { LayerThumb } from "./layers";
import { PanelHeading } from "./panels";
import { Tool } from "./controls";
import { openingViews, type OpeningReview } from "./opening-review";

type ReviewProps = {
  item: Piece;
  view: Viewport;
  busy: boolean;
  back: () => void;
};
type Review = ReviewProps &
  (
    | {
        kind: "open";
        count: number;
        proposal?: OpeningReview;
        accept: () => void;
      }
    | { kind: "split"; axis: 0 | 1 | 2; accept: (positive?: boolean) => void }
  );

export function PartReview({
  item,
  view,
  counts,
  busy,
  back,
  accept,
}: ReviewProps & {
  counts: number[];
  accept: (slots: number[]) => void;
}) {
  const slots = counts.flatMap((n, i) => (n ? [i] : []));
  const [kept, keep] = useState(() => new Set(slots));
  const [original, compare] = useState(false);
  const chosen = slots.filter((slot) => kept.has(slot));
  const faces = chosen.reduce((n, i) => n + counts[i], 0);
  const all = kept.size === slots.length;
  useLayoutEffect(() => {
    if (!original) return view.previewParts(item, kept);
  }, [original, kept, item, view]);
  function change(next: Set<number>) {
    compare(false);
    keep(next);
  }
  return (
    <aside className="right fitting dock">
      <PanelHeading
        icon={<Split />}
        title="Choose parts"
        subtitle={item.name}
      />
      <div className="panelScroll meshReview">
        <p>
          Keep the materials you want to fit. You can leave out a mannequin or
          props when they have their own material.
        </p>
        <div className="row equal">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy || all}
            onPress={() => change(new Set(slots))}
          >
            Select all
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy || !kept.size}
            onPress={() => change(new Set())}
          >
            Clear
          </Button>
        </div>
        {slots.map((slot) => {
          const name = item.materials[slot].name || `Material ${slot + 1}`;
          const included = kept.has(slot);
          return (
            <Button
              className="meshChoice"
              variant="ghost"
              key={slot}
              size="sm"
              isDisabled={busy}
              aria-pressed={included}
              onPress={() => {
                const next = new Set(kept);
                if (included) next.delete(slot);
                else next.add(slot);
                change(next);
              }}
            >
              <span className="meshThumb">{slot + 1}</span>
              <span className="grow">
                <strong title={name}>{name}</strong>
                <small>
                  {counts[slot].toLocaleString("en")}{" "}
                  {counts[slot] === 1 ? "triangle" : "triangles"}
                </small>
              </span>
              {included && <Check />}
            </Button>
          );
        })}
        <div className="row equal">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy || all}
            aria-pressed={original}
            onPress={() => compare(!original)}
          >
            {original ? "Show selection" : "Show original"}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy || !faces || original}
            onPress={() => view.frameParts(item.id, kept)}
          >
            <ScanLine /> Frame selection
          </Button>
        </div>
        <small role="status">
          {all
            ? "Deselect a material to make a copy."
            : !faces
              ? "Select at least one material."
              : `${faces.toLocaleString("en")} ${faces === 1 ? "triangle" : "triangles"} in the copy. The original stays hidden in Layers.`}
        </small>
      </div>
      <div className="panelFooter">
        <Button
          isDisabled={busy || all || !faces || original}
          onPress={() => accept(chosen)}
        >
          Create selected copy
        </Button>
        <Button size="sm" variant="ghost" isDisabled={busy} onPress={back}>
          Back
        </Button>
      </div>
    </aside>
  );
}

export function MeshReview(props: Review) {
  const { item, view, busy, back } = props;
  const [split] = useState(() =>
    props.kind === "split" ? view.separation(item.id) : undefined,
  );
  const [choice, select] = useState(
    props.kind === "open" || (split && split.above > 2 * split.below) ? 1 : 0,
  );
  const [details, expand] = useState(false);
  const proposal = props.kind === "open" ? props.proposal : undefined;
  const areas = useMemo(
    () => openingViews(proposal?.triangles ?? []),
    [proposal],
  );
  const [index, inspect] = useState(-1);
  const focus = areas[index];
  const next = index + 1 < areas.length ? index + 1 : 0;
  useLayoutEffect(() => {
    if (focus)
      return view.inspectOpening(focus.center, focus.span, focus.normal);
  }, [focus, view]);
  useLayoutEffect(() => {
    if (proposal && choice === 1) return view.showOpenings(proposal.triangles);
  }, [proposal, choice, view]);
  const describe = (faces?: number) =>
    !faces
      ? "Separate copy"
      : faces === 1
        ? "1 triangle"
        : faces.toLocaleString("en") + " triangles";
  const triangles = new Intl.NumberFormat("en", {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(item.faces);
  const rows =
    props.kind === "open"
      ? [
          [
            item.name,
            "Original  ·  " +
              triangles +
              (item.faces === 1 ? " triangle" : " triangles"),
          ],
          [item.name + " · Open", "New editable copy"],
        ]
      : [
          [
            ["Left item", "Lower item", "Back item"][props.axis],
            describe(split?.below),
          ],
          [
            ["Right item", "Upper item", "Front item"][props.axis],
            describe(split?.above),
          ],
          [item.name, "Keep both together"],
        ];
  const viewButtons = (angle: number, label: string) => (
    <Button
      variant="secondary"
      size="sm"
      isDisabled={busy}
      onPress={() => view.frame(item.id, angle)}
    >
      {label}
    </Button>
  );
  return (
    <aside className="right fitting dock">
      <PanelHeading
        icon={props.kind === "open" ? <Scissors /> : <Split />}
        title={props.kind === "open" ? "Review mesh" : "Separate items"}
        subtitle={
          props.kind === "open"
            ? "3 / 3    ·    " + item.name
            : "1 / 3    ·    Review mesh"
        }
      >
        <Tool
          label="Copy details"
          active={details}
          onPress={() => expand(!details)}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
      <div className="panelScroll meshReview">
        <Progress
          aria-label="Garment setup"
          value={props.kind === "open" ? 100 : 33}
          maxValue={100}
        />
        {props.kind === "open" ? (
          <div className="infoBox caution">
            <TriangleAlert />
            <div>
              {proposal ? (
                <>
                  <strong>{proposal.regions.join(" · ")}</strong>
                  The copy removes {props.count.toLocaleString("en")}{" "}
                  {props.count === 1 ? "triangle" : "triangles"}
                  {proposal.percent !== undefined &&
                    ` (${proposal.percent.toFixed(2)}% of the fitted surface)`}
                  .{" "}
                  {choice === 1
                    ? "Inspect the orange areas before fitting."
                    : "Select the copy to see the areas in orange."}{" "}
                  The original stays in Layers, hidden.
                </>
              ) : (
                <>
                  <strong>Possible blocked openings</strong>A copy will skip{" "}
                  {props.count.toLocaleString("en")} triangles and hide the
                  original layer. Check the lining and trim before export.
                </>
              )}
            </div>
          </div>
        ) : (
          <p>
            Choose one part to fit as a copy. The original layer will be hidden.
          </p>
        )}
        {details && (
          <small>
            The source file stays unchanged. Show the original again from
            Layers.
          </small>
        )}
        {rows.map(([title, subtitle], i) => (
          <Button
            className="meshChoice"
            variant="ghost"
            key={i}
            size="sm"
            isDisabled={busy}
            aria-pressed={i === choice}
            onPress={() => select(i)}
          >
            <span className="meshThumb">
              {props.kind === "open" && i === 1 ? (
                <Scissors />
              ) : (
                <LayerThumb
                  piece={item}
                  view={view}
                  ready={!busy}
                  axis={
                    props.kind === "split" && i !== 2 ? props.axis : undefined
                  }
                  positive={i === 1}
                />
              )}
            </span>
            <span className="grow">
              <strong title={title}>{title}</strong>
              <small>{subtitle}</small>
            </span>
            {i === choice ? (
              <Check />
            ) : props.kind === "split" ? (
              <ChevronRight />
            ) : null}
          </Button>
        ))}
        {areas.length > 0 && (areas.length > 1 || !focus) && (
          <Button
            variant="secondary"
            size="sm"
            isDisabled={busy}
            onPress={() => inspect(next)}
          >
            <ScanLine />
            {areas.length > 1
              ? `Inspect area ${next + 1} of ${areas.length}`
              : "Inspect opening"}
          </Button>
        )}
        {props.kind === "open" ? (
          <Button
            variant="secondary"
            size="sm"
            isDisabled={busy}
            onPress={() => (focus ? inspect(-1) : view.frame(item.id))}
          >
            <ScanLine />
            {focus ? "Return to overview" : "Frame mesh"}
          </Button>
        ) : (
          <>
            <div className="row equal">
              {viewButtons(0, "Front")}
              {viewButtons(Math.PI, "Back")}
            </div>
            <div className="row equal">
              {viewButtons(-Math.PI / 2, "Left")}
              {viewButtons(Math.PI / 2, "Right")}
            </div>
          </>
        )}
      </div>
      <div className="panelFooter">
        <Button
          isDisabled={busy}
          onPress={() => {
            if (props.kind === "split")
              props.accept(choice === 2 ? undefined : choice === 1);
            else if (choice === 1) props.accept();
            else back();
          }}
        >
          {props.kind === "split"
            ? "Fit selected item"
            : choice === 1
              ? "Fit open copy"
              : "Continue with original"}
        </Button>
        <Button size="sm" variant="ghost" isDisabled={busy} onPress={back}>
          {props.kind === "open" ? "Keep original" : "Back"}
        </Button>
      </div>
    </aside>
  );
}
