import {
  Button,
  Modal,
  Slider,
  Tooltip,
  TextField,
  Input,
  Label,
} from "@heroui/react";
import { useEffect, useState, type ReactNode } from "react";
import {
  ChevronLeft,
  ChevronRight,
  Pause,
  Play,
  Repeat2,
  UserRound,
  Activity,
  Shirt,
} from "lucide-react";
import {
  type Clip,
  type Report,
  type Piece,
  type Placement,
  type Action,
} from "./api";
import type { Time, Viewport } from "./viewport";

export function Tool({
  label,
  children,
  onPress,
  active = false,
  disabled = false,
}: {
  label: string;
  children: ReactNode;
  onPress: () => void;
  active?: boolean;
  disabled?: boolean;
}) {
  return (
    <Tooltip delay={400}>
      <Button
        size="sm"
        isIconOnly
        aria-label={label}
        variant={active ? "secondary" : "ghost"}
        isDisabled={disabled}
        onPress={onPress}
      >
        {children}
      </Button>
      <Tooltip.Content>{label}</Tooltip.Content>
    </Tooltip>
  );
}
export function Dialog({
  title,
  children,
  close,
}: {
  title: string;
  children: ReactNode;
  close: () => void;
}) {
  return (
    <Modal.Backdrop
      isOpen
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Modal.Container size="lg" scroll="inside">
        <Modal.Dialog className="dialog">
          <Modal.CloseTrigger />
          <Modal.Header>
            <Modal.Heading>{title}</Modal.Heading>
          </Modal.Header>
          <Modal.Body>{children}</Modal.Body>
        </Modal.Dialog>
      </Modal.Container>
    </Modal.Backdrop>
  );
}
export function Range({
  value,
  min,
  max,
  step = 1,
  label,
  change,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  label: string;
  change: (n: number) => void;
}) {
  return (
    <Slider
      className="range"
      aria-label={label}
      minValue={min}
      maxValue={max}
      step={step}
      value={value}
      onChange={(v) => change(Number(v))}
    >
      <Slider.Track>
        <Slider.Fill />
        <Slider.Thumb />
      </Slider.Track>
    </Slider>
  );
}
export function Timeline({
  view,
  clip,
  choose,
  disabled,
}: {
  view?: Viewport;
  clip?: Clip | null;
  choose: () => void;
  disabled: boolean;
}) {
  const [time, tick] = useState<Time>({
    frame: 0,
    playing: false,
    reference: true,
    rate: 0,
  });
  const [speed, rate] = useState(1),
    [loop, toggle] = useState(true);
  useEffect(() => {
    if (view) {
      view.onTick = tick;
      tick({ ...view.time });
    }
  }, [view]);
  const frame = Math.round(time.frame),
    last = clip ? clip.frames - 1 : 0;
  return (
    <footer className="timeline">
      <Button
        size="sm"
        variant="tertiary"
        onPress={choose}
        className="clip-name"
      >
        <Activity />
        {clip?.name ?? "Add motion"}
      </Button>
      <div className="row gap">
        <Tool
          active={time.reference}
          label="Reference pose"
          onPress={() => view?.seek(null)}
        >
          <UserRound />
        </Tool>
        <Tool
          disabled={!clip || disabled}
          label="Previous frame"
          onPress={() => view?.seek(frame - 1)}
        >
          <ChevronLeft />
        </Tool>
        <Button
          size="sm"
          isIconOnly
          isDisabled={!clip || disabled}
          aria-label={time.playing ? "Pause" : "Play"}
          onPress={() => view?.toggle()}
        >
          {time.playing ? (
            <Pause fill="currentColor" />
          ) : (
            <Play fill="currentColor" />
          )}
        </Button>
        <Tool
          disabled={!clip || disabled}
          label="Next frame"
          onPress={() => view?.seek(frame + 1)}
        >
          <ChevronRight />
        </Tool>
        <Tool
          label="Loop"
          active={loop}
          onPress={() => {
            if (view) view.loop = !loop;
            toggle(!loop);
          }}
        >
          <Repeat2 />
        </Tool>
      </div>
      <div className="track">
        {clip ? (
          <Range
            label="Frame"
            min={0}
            max={Math.max(1, last)}
            value={frame}
            change={(n) => view?.seek(n)}
          />
        ) : (
          <span className="hint">
            Choose a captured animation to test the fit.
          </span>
        )}
      </div>
      <small className="counter">
        {time.reference ? "Reference" : frame + " / " + last}
      </small>
      <Button
        variant="ghost"
        size="sm"
        onPress={() => {
          const s = speed === 2 ? 0.25 : speed * 2;
          rate(s);
          if (view) view.speed = s;
        }}
      >
        {speed}×
      </Button>
      <small data-fps={time.playing ? time.rate : 0}>
        {time.playing && time.rate
          ? time.rate + " FPS"
          : clip
            ? clip.fps.toFixed(0) + " fps clip"
            : "Paused"}
      </small>
    </footer>
  );
}
function Decimal({
  value,
  change,
}: {
  value: number;
  change: (n: number) => void;
}) {
  const [text, set] = useState(String(value));
  useEffect(() => {
    set((previous) =>
      previous.trim() && Number(previous.replace(",", ".")) === value
        ? previous
        : String(value),
    );
  }, [value]);
  return (
    <Input
      inputMode="decimal"
      value={text}
      onChange={(e) => {
        const v = e.currentTarget.value;
        if (!/^-?\d*(?:[.,]\d*)?$/.test(v)) return;
        set(v);
        if (v.trim() && Number.isFinite(Number(v.replace(",", "."))))
          change(Number(v.replace(",", ".")));
      }}
      onBlur={() => set(String(value))}
    />
  );
}
export function Inspector({
  item,
  solve,
  run,
  report,
  jump,
}: {
  item: Piece;
  solve: (mode: string, distance: number) => void;
  run: (a: Action) => void;
  report?: Report;
  jump: (frame: number) => void;
}) {
  const [range, setRange] = useState(60);
  const [placement, setPlacement] = useState<Placement>(item.placement);
  const [name, setName] = useState(item.name);
  useEffect(() => {
    setPlacement(item.placement);
    setName(item.name);
  }, [item.id, item.revision, item.name]);
  const dirty = JSON.stringify(placement) !== JSON.stringify(item.placement);
  return (
    <>
      <div className="section">
        <div className="row between">
          <h3>
            <Shirt /> Garment
          </h3>
          <small>{item.faces.toLocaleString("en")} faces</small>
        </div>
        <TextField
          value={name}
          onChange={setName}
          aria-label="Garment name"
          onBlur={() => {
            if (name.trim() && name !== item.name)
              run({ type: "rename", id: item.id, name });
          }}
        >
          <Input />
        </TextField>
        <div className="mats">
          {item.materials.map((m, i) => (
            <div className="row" key={i}>
              <span
                className="swatch"
                style={{
                  background: "color(srgb-linear " + m.color.join(" ") + ")",
                }}
              />
              {m.name}
            </div>
          ))}
        </div>
        {item.warnings.map((x) => (
          <small key={x}>{x}</small>
        ))}
      </div>
      <div className="section">
        <h3>Placement</h3>
        {(["translation_mm", "degrees"] as const).map((field) => (
          <div key={field}>
            <small>
              {field === "degrees" ? "Rotation (°)" : "Position (mm)"}
            </small>
            <div className="axes">
              {["X", "Y", "Z"].map((axis, i) => (
                <TextField
                  key={axis}
                  aria-label={field + " " + axis}
                  className="axis"
                >
                  <Label>{axis}</Label>
                  <Decimal
                    value={placement[field][i]}
                    change={(v) => {
                      const next = structuredClone(placement);
                      next[field][i] = v;
                      setPlacement(next);
                    }}
                  />
                </TextField>
              ))}
            </div>
          </div>
        ))}
        <div className="row between">
          <small>Scale</small>
          <TextField className="mini" aria-label="Scale">
            <Decimal
              value={placement.scale}
              change={(scale) => setPlacement({ ...placement, scale })}
            />
          </TextField>
        </div>
        {dirty && (
          <>
            {item.fit && (
              <small>
                Changing placement clears the current fit and weights. You can
                undo it.
              </small>
            )}
            <div className="row">
              <Button
                size="sm"
                onPress={() => run({ type: "place", id: item.id, placement })}
              >
                Apply placement
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onPress={() => setPlacement(item.placement)}
              >
                Reset
              </Button>
            </div>
          </>
        )}
      </div>
      <div className="section">
        <h3>Fit &amp; skin</h3>
        <Button
          size="sm"
          variant={item.fit ? "secondary" : "primary"}
          isDisabled={dirty}
          onPress={() => solve("fit", range)}
        >
          Fit to body
        </Button>
        <div className="row between">
          <small>Transfer distance</small>
          <small>{range} mm</small>
        </div>
        <Range
          label="Transfer distance"
          value={range}
          min={1}
          max={300}
          change={setRange}
        />
        <Button
          size="sm"
          variant={item.fit && !item.weighted ? "primary" : "secondary"}
          isDisabled={dirty}
          onPress={() => solve("transfer", range)}
        >
          Transfer weights
        </Button>
        {item.weighted && (
          <div className="row">
            <Button
              variant="tertiary"
              size="sm"
              onPress={() => solve("refine", range)}
            >
              Refine motion
            </Button>
            <Button
              variant="tertiary"
              size="sm"
              onPress={() => solve("smooth", range)}
            >
              Smooth
            </Button>
          </div>
        )}
      </div>
      {item.weighted && (
        <div className="section">
          <h3>Motion check</h3>
          <Button
            variant="secondary"
            size="sm"
            onPress={() => run({ type: "scan", id: item.id })}
          >
            <Activity />
            Scan motion
          </Button>
          {report && (
            <>
              <small>
                {report.frames.length} frames ·{" "}
                {report.frames.reduce((a, f) => a + f.crossings, 0)} body
                crossings · {report.frames.reduce((a, f) => a + f.self, 0)}{" "}
                self-intersections
              </small>
              <Button
                size="sm"
                variant="tertiary"
                onPress={() => jump(report.worst)}
              >
                Worst depth · {report.frames[report.worst].depth.toFixed(2)} mm
              </Button>
              <Button
                size="sm"
                variant="tertiary"
                onPress={() => jump(report.peak)}
              >
                Peak stretch · {report.frames[report.peak].stretch.toFixed(2)}×
              </Button>
            </>
          )}
        </div>
      )}
    </>
  );
}
