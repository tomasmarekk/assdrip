import { useState, useEffect, type ReactNode } from "react";
import { Badge, Button, Progress, Slider } from "@assdrip/ui";
import {
  Activity,
  ChartLine,
  Check,
  Ellipsis,
  Info,
  Play,
  Snowflake,
  TriangleAlert,
} from "lucide-react";
import { cancel, type Action, type Clip, type Piece, type Report } from "./api";
import type { Viewport } from "./viewport";
import { PanelHeading } from "./panels";
import { LayerThumb } from "./layers";
import { Property, SummaryRow } from "./wardrobe-dialogs";
import { Tool } from "./controls";
import {
  clippingFrames,
  metrics,
  mostCrossings,
  type Metric,
} from "./findings";

function Chart({
  report,
  metric,
  frame,
  label,
  change,
}: {
  report: Report;
  metric: Metric;
  frame: number;
  label?: string;
  change?: (i: number) => void;
}) {
  const frames = report.frames;
  const last = frames.length - 1;
  const bins = Math.min(55, frames.length);
  const bin = (i: number) => Math.floor((i * bins) / frames.length);
  const peaks = new Array<number>(bins).fill(0);
  // Peak per bucket preserves short contacts even in very long sequences.
  frames.forEach((f, i) => {
    const v = metric === "stretch" ? Math.max(0, f.stretch - 1) : f[metric];
    peaks[bin(i)] = Math.max(peaks[bin(i)], v);
  });
  const max = Math.max(1e-8, ...peaks);
  return (
    <div className="scanChart">
      <div className="row between">
        <span>{label ?? metrics[metric].label}</span>
        <small>
          {label === "Body contact"
            ? "Clear"
            : metrics[metric].format(frames[frame][metric])}
        </small>
      </div>
      <div className="bars">
        <svg viewBox="0 0 275 54" preserveAspectRatio="none" aria-hidden="true">
          {peaks.map((v, i) => (
            <rect
              key={i}
              x={((i + 0.2) * 275) / bins}
              y={51 - (48 * v) / max}
              width={Math.min(4, 165 / bins)}
              height={3 + (48 * v) / max}
              rx="1"
              fill={
                i === bin(frame) && change
                  ? "#ffbe61"
                  : v > 0.65 * max
                    ? "#f8bc29"
                    : v
                      ? "#ffffffa3"
                      : "#ffffff29"
              }
            />
          ))}
        </svg>
        {change && last > 0 && (
          <Slider
            aria-label="Review frame"
            minValue={0}
            maxValue={last}
            step={1}
            value={frame}
            onChange={(v) => change(Number(v))}
          />
        )}
      </div>
      <div className="row between">
        <small>0</small>
        <small>{Math.floor(last / 2)}</small>
        <small>{last}</small>
      </div>
    </div>
  );
}
export function ScanPanel({
  item,
  clip,
  view,
  enabled,
  report,
  stale,
  progress,
  run,
  solve,
  back,
  brush,
}: {
  item: Piece;
  clip: Clip;
  view: Viewport;
  enabled: boolean;
  report?: Report;
  stale?: boolean;
  progress?: number;
  run: (a: Action) => void;
  solve: (mode: string) => void;
  back: () => void;
  brush: () => void;
}) {
  const [correct, correction] = useState(false);
  const [checkClip, check] = useState(true);
  const [details, expand] = useState(false);
  const [sample, choose] = useState<{ frame: number; metric: Metric }>();
  const [unavailable, missing] = useState(false);
  useEffect(() => {
    choose(undefined);
    missing(false);
    correction(false);
    expand(false);
  }, [report, stale]);
  const disabled = !enabled || !item.visible;
  useEffect(() => {
    if (!report || stale || disabled || progress !== undefined || sample)
      return;
    const frame = report.frames[report.worst];
    if (frame.depth || frame.crossings)
      jump(report.worst, frame.depth ? "depth" : "crossings");
  }, [report, stale, disabled, progress, sample]);

  const scan = () => run({ type: "scan", id: item.id });
  function leave() {
    if (
      view.reviewFrame !== undefined ||
      (!view.time.reference && !view.time.playing)
    )
      view.seek(view.time.reference ? null : view.time.frame);
    back();
  }
  const panel = (body: ReactNode, footer: ReactNode) => (
    <>
      <PanelHeading
        icon={<ChartLine />}
        title={correct ? "Correct clipping" : "Scan motion"}
        subtitle={item.name + "  /  " + clip.name}
      >
        {progress === undefined && (
          <Tool
            label="Scan options"
            active={details}
            onPress={() => expand(!details)}
          >
            <Ellipsis />
          </Tool>
        )}
      </PanelHeading>
      <div className="panelScroll scanPanel">
        {details && progress === undefined && (
          <div className="scanOptions stack">
            <Button
              size="sm"
              isDisabled={disabled}
              variant="secondary"
              onPress={leave}
            >
              Back to inspector
            </Button>
            {report && (
              <Button
                size="sm"
                isDisabled={disabled}
                variant="secondary"
                onPress={scan}
              >
                Scan again
              </Button>
            )}
            {!stale && (
              <>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={disabled}
                  onPress={() => correction(true)}
                >
                  Correct clipping
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={disabled}
                  onPress={() => solve("adaptWeights")}
                >
                  Adapt weights
                </Button>
                <small>
                  Adapt weights adjusts bone influence near contacts. Locked,
                  frozen and fabric-painted points stay fixed.
                </small>
              </>
            )}
          </div>
        )}
        {body}
      </div>
      <div className="panelFooter">{footer}</div>
    </>
  );
  const motion = (
    <div className="row dialogItem">
      <span className="tileIcon">
        <Activity />
      </span>
      <div className="grow">
        <strong>{clip.name}</strong>
        <small>
          {clip.frames} frames · {clip.fps.toFixed(0)} fps
        </small>
      </div>
    </div>
  );
  const exit = (
    <Button variant="ghost" size="sm" isDisabled={!enabled} onPress={leave}>
      Back to inspector
    </Button>
  );
  if (progress !== undefined)
    return panel(
      <>
        <div className="maskProgress" role="status">
          <div className="row between">
            <strong>Checking poses</strong>
            <small>
              {progress} / {clip.frames}
            </small>
          </div>
          <p>Sampling contact and measuring folds.</p>
          <Progress
            aria-label="Checking poses"
            value={progress}
            maxValue={clip.frames}
          />
        </div>
        <Property label="Clip">{clip.name}</Property>
        <Property label="Layer">{item.name}</Property>
        <p>You can stop the scan and keep the current garment.</p>
      </>,
      <Button variant="secondary" onPress={() => void cancel()}>
        Cancel scan
      </Button>,
    );
  if (stale && report)
    return panel(
      <>
        <div className="infoBox caution">
          <TriangleAlert />
          <div>
            <strong>Report out of date</strong>The garment changed after this
            scan. Scan again before using these findings.
          </div>
        </div>
        <Chart
          report={report}
          metric="depth"
          frame={report.worst}
          label="Previous depth"
        />
        <Property label="Previous peak">Frame {report.worst}</Property>
        <Property label="Previous clip">{clip.name}</Property>
      </>,
      <>
        <Button isDisabled={disabled} onPress={scan}>
          Scan again
        </Button>
        {exit}
      </>,
    );
  if (correct)
    return panel(
      <>
        <h3>Pose range</h3>
        <div className="segments">
          {["Reference", "Check clip"].map((name, i) => (
            <Button
              variant="ghost"
              size="sm"
              key={name}
              aria-pressed={checkClip === !!i}
              onPress={() => check(!!i)}
            >
              {name}
            </Button>
          ))}
        </div>
        {checkClip && motion}
        <SummaryRow
          icon={<Snowflake />}
          label="Frozen points"
          value={item.frozen.toLocaleString("en")}
        />
        <p>Push tight areas away from skin while retaining loose fabric.</p>
        <div className="infoBox">
          <Info />
          Run the scan again after correction. The previous report describes the
          original fit.
        </div>
      </>,
      <>
        <Button
          isDisabled={disabled}
          onPress={() => {
            solve(checkClip ? "refine" : "fit");
            correction(false);
          }}
        >
          Reduce clipping
        </Button>
        <Button
          isDisabled={!enabled}
          variant="ghost"
          size="sm"
          onPress={() => correction(false)}
        >
          Cancel
        </Button>
      </>,
    );
  if (!report)
    return panel(
      <>
        <div className="row dialogItem">
          <span className="outfitThumb">
            <LayerThumb piece={item} ready={enabled} view={view} />
          </span>
          <div className="grow">
            <strong>{item.name}</strong>
            <small>
              Weighted ·{" "}
              {new Intl.NumberFormat("en", { notation: "compact" }).format(
                item.faces,
              )}{" "}
              triangles
            </small>
          </div>
        </div>
        {motion}
        <div className="infoBox">
          <Info />
          Scan looks for body clipping, stretch and folds. The full body is
          checked even with a mask.
        </div>
      </>,
      <>
        <Button isDisabled={disabled} onPress={scan}>
          Scan motion
        </Button>
        {exit}
      </>,
    );
  const { frames, worst, peak, fold } = report;
  const { frame, metric } =
    sample && frames[sample.frame]
      ? sample
      : {
          frame: worst,
          metric:
            frames[worst].depth > 0
              ? ("depth" as const)
              : ("crossings" as const),
        };
  const f = frames[frame];
  const { affected, previous, next } = clippingFrames(report, frame);
  const issue = metrics[metric].issue;
  const marked = !!(issue === "contact"
    ? f.focus || f.marks.length
    : issue === "stretch"
      ? f.edge
      : f.fold);
  function jump(n: number, key: Metric, reference = false) {
    if (!report || disabled) return false;
    choose({ frame: n, metric: key });
    const amount = metrics[key].format(report.frames[n][key]);
    const suffix = {
      depth: "",
      crossings: " crossings",
      stretch: " stretch",
      self: " folds",
    }[key];
    const found = view.locateIssue(
      item,
      report,
      n,
      metrics[key].issue,
      reference,
      reference
        ? "Frame " + n + "   ·   Reference"
        : amount + suffix + "   ·   Frame " + n,
    );
    missing(!found);
    return found;
  }
  if (!affected && !sample)
    return panel(
      <>
        <div className="row between scanClear">
          <Badge tone="success">
            <Check />
            No body clipping
          </Badge>
          <small>{frames.length} frames</small>
        </div>
        <Chart report={report} metric="depth" frame={0} label="Body contact" />
        <Property label="Deepest">0 mm</Property>
        <Property label="Crossings">0</Property>
        <div className="infoBox">
          <Info />
          No body intersections on the sampled poses. Inspect free fabric during
          playback.
        </div>
        <Button
          variant="secondary"
          size="sm"
          isDisabled={disabled}
          onPress={() => {
            leave();
            if (!view.time.playing) view.toggle();
          }}
        >
          <Play />
          Play {clip.name}
        </Button>
        {frames.some((f) => f.unknown > 0) && (
          <small>
            Some samples were uncertain. Inspect the garment in motion.
          </small>
        )}
        {(frames[fold].fold || frames[peak].edge) && (
          <Button
            size="sm"
            variant="ghost"
            isDisabled={disabled}
            onPress={() =>
              frames[fold].fold ? jump(fold, "self") : jump(peak, "stretch")
            }
          >
            Review stretch and folds
          </Button>
        )}
      </>,
      <>
        <Button onPress={leave}>Back to inspector</Button>
        <Button variant="ghost" size="sm" isDisabled={disabled} onPress={scan}>
          Scan again
        </Button>
      </>,
    );
  const noMark = unavailable || !marked;
  const targets = {
    depth: worst,
    crossings: mostCrossings(report),
    stretch: peak,
    self: fold,
  };
  const primary: Metric = frames[worst].depth > 0 ? "depth" : "crossings";
  const metricButton = (key: Metric, label: string) => (
    <Button
      size="sm"
      variant="ghost"
      aria-pressed={key === metric}
      isDisabled={disabled || !frames[targets[key]][key]}
      onPress={() => jump(targets[key], key)}
    >
      {label}
    </Button>
  );
  return panel(
    <>
      {!noMark && (
        <>
          <div className="segments">
            {metricButton("depth", "Deepest")}
            {metricButton("crossings", "Most crossings")}
          </div>
          <div className="segments">
            {metricButton("stretch", "Stretch")}
            {metricButton("self", "Folds")}
          </div>
        </>
      )}
      <Chart
        report={report}
        metric={metric}
        frame={frame}
        change={(n) => jump(n, metric)}
      />
      <Property label="Review frame">
        {frame} / {frames.length - 1}
      </Property>
      <div className="row scanActions">
        <Button
          variant="secondary"
          size="sm"
          isDisabled={disabled || previous < 0}
          onPress={() => jump(previous, issue === "contact" ? metric : primary)}
        >
          Previous hit
        </Button>
        <Button
          variant="secondary"
          size="sm"
          isDisabled={disabled || next < 0}
          onPress={() => jump(next, issue === "contact" ? metric : primary)}
        >
          Next hit
        </Button>
      </div>
      {noMark ? (
        <div className="infoBox">
          <Info />
          No marked {issue === "contact" ? "contact" : issue} at this frame.
          Choose a neighboring hit to locate it on the garment.
        </div>
      ) : (
        <>
          <div className="row scanActions">
            <Button
              variant="secondary"
              size="sm"
              isDisabled={disabled}
              onPress={() => jump(frame, metric)}
            >
              Show pose
            </Button>
            <Button
              variant="secondary"
              size="sm"
              isDisabled={disabled}
              onPress={() => jump(frame, metric, true)}
            >
              Find in reference
            </Button>
          </div>
          <Property label="Frames with clipping">
            {affected} of {frames.length}
          </Property>
          <p>
            The graph uses sampled bone motion. Loose fabric can behave
            differently in Unreal.
          </p>
        </>
      )}
      {f.partial && <small>Only a sample of crossing faces is marked.</small>}
      {f.unknown > 0 && <small>{f.unknown} uncertain samples.</small>}
      {details && (
        <small>
          {f.crossings} crossing pairs · {f.depth.toFixed(2)} mm depth ·{" "}
          {f.stretch.toFixed(2)}× stretch · {f.self} self-intersections
        </small>
      )}
    </>,
    <>
      <Button
        isDisabled={disabled || noMark}
        onPress={() => {
          if (jump(frame, metric, true)) brush();
        }}
      >
        Sculpt here
      </Button>
      {noMark ? (
        <Button
          size="sm"
          variant="ghost"
          onPress={() => {
            choose(undefined);
            missing(false);
            view.seek(null);
          }}
        >
          Back to results
        </Button>
      ) : (
        <Button
          size="sm"
          variant="ghost"
          isDisabled={disabled}
          onPress={() => correction(true)}
        >
          Reduce clipping
        </Button>
      )}
    </>,
  );
}
