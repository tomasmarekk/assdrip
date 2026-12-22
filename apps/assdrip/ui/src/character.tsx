import { PanelHeading } from "./panels";
import {
  NumberField,
  Label,
  Group,
  Input as NumericInput,
} from "react-aria-components";
import { Button, Input, Select, Spinner } from "@assdrip/ui";
import { useEffect, useRef, useState } from "react";
import {
  UserRound,
  SlidersHorizontal,
  Maximize,
  Grid2x2,
  Layers3,
  Sun,
  Mouse,
  Box,
  Axis3D,
  X,
  Info,
  CircleAlert,
  Ellipsis,
  UserRoundPlus,
  RotateCcw,
  Focus,
  ChevronDown,
  ChevronUp,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { type Action } from "./api";
import { Range, Tool } from "./controls";
import { decodeFrame, previewScene, type Field } from "./body-preview";

export type Options = { installation: string; names: string[] };
const basic = ["Height", "Chest", "Waist", "Hip", "Across Shoulder", "Inseam"];
const shape = ["Fat", "Masculine/Feminine", "Muscularity"];
function pretty(n: number) {
  return Number(n.toFixed(2));
}
export function Character({
  status,
  onPreset,
  chooseEngine,
  options,
  busy,
  run,
  name,
  refit,
  back,
}: {
  status: React.ReactNode;
  options: Options;
  onPreset: (name: string) => void;
  chooseEngine: () => void;
  busy: boolean;
  run: (a: Action) => void;
  name: string;
  refit: boolean;
  back: () => void;
}) {
  const [title, rename] = useState<string | undefined>(name || undefined);
  const [choice, choose] = useState("");
  const [targets, measure] = useState<Record<string, number>>({});
  const [fields, update] = useState<Field[]>([]);
  const [notice, report] = useState("");
  const [loading, wait] = useState(false);
  const [advanced, more] = useState(false);
  const [retry, reload] = useState(0);
  const preset = options?.names.includes(choice) ? choice : options?.names[0];
  const [grid, toggleGrid] = useState(false);
  const [wire, toggleWire] = useState(false);
  const [light, expose] = useState(2.4);
  const [lighting, adjust] = useState(false);
  const canvas = useRef<HTMLCanvasElement>(null);
  const scene = useRef<ReturnType<typeof previewScene>>(undefined);
  const pending = useRef(false);
  const latest = useRef<(() => void) | undefined>(undefined);
  const changed = Object.keys(targets).length;
  useEffect(() => {
    measure({});
    more(false);
  }, [options.installation]);
  useEffect(() => {
    if (!canvas.current || !preset) return;
    update([]);
    try {
      scene.current = previewScene(canvas.current);
    } catch (e) {
      report(String(e));
    }
    return () => {
      scene.current?.dispose();
      scene.current = undefined;
    };
  }, [preset, options?.installation]);
  useEffect(() => {
    if (preset) onPreset(preset);
  }, [preset, onPreset]);
  useEffect(() => {
    scene.current?.settings(grid, wire, light);
  }, [grid, wire, light, preset, options.installation]);
  useEffect(() => {
    function frame(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.ctrlKey ||
        e.altKey ||
        e.metaKey ||
        (e.target as HTMLElement)?.closest(
          "input,textarea,[role=slider],[role=listbox],[contenteditable=true]",
        )
      )
        return;
      if (e.code === "Home") scene.current?.reset();
      if (e.code === "KeyF") scene.current?.frame();
    }
    window.addEventListener("keydown", frame);
    return () => window.removeEventListener("keydown", frame);
  }, []);
  useEffect(
    () => () => {
      void invoke("close_preview").catch(() => {});
    },
    [],
  );
  useEffect(() => {
    if (!preset || busy) return;
    let current = true;
    wait(true);
    report("");
    if (changed) scene.current?.estimate(targets);
    const request = async () => {
      if (!current) return;
      if (pending.current) {
        latest.current = request;
        return;
      }
      pending.current = true;
      try {
        const data = await invoke<ArrayBuffer>("preview_preset", {
          preset,
          measurements: targets,
        });
        if (!current) return;
        const frame = decodeFrame(data);
        if (!scene.current) throw Error("GPU preview unavailable.");
        scene.current.accept(frame);
        update(frame.fields);
      } catch (e) {
        if (current) {
          scene.current?.restore();
          report(String(e));
        }
      } finally {
        if (current) wait(false);
        pending.current = false;
        const queued = latest.current;
        latest.current = undefined;
        queued?.();
      }
    };
    const timer = setTimeout(() => void request(), changed ? 75 : 0);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [preset, options?.installation, targets, busy, retry]);
  function reset() {
    measure({});
  }
  function change(key: string, n: number | undefined) {
    measure((prev) => {
      const next = { ...prev };
      if (n === undefined || !Number.isFinite(n)) delete next[key];
      else next[key] = n;
      return next;
    });
  }
  function field([key, initial, low, high, current]: Field) {
    const ratio = shape.includes(key);
    const label =
      key === "Masculine/Feminine"
        ? "Masculine / Feminine"
        : key === "Across Shoulder"
          ? "Across shoulder"
          : key;
    const v = targets[key] ?? current;
    const min = Math.min(initial, current, low);
    const max = Math.max(initial, current, high);
    const step = ratio ? 0.01 : 0.1;
    const edit = (n: number) =>
      change(
        key,
        Number.isFinite(n)
          ? Math.min(max, Math.max(min, pretty(n)))
          : undefined,
      );
    return (
      <div key={key} className="measure">
        <div className="row between">
          <NumberField
            aria-label={ratio ? label : label + " (cm)"}
            className="measureField"
            value={pretty(v)}
            step={0.01}
            minValue={Math.floor(min * 100) / 100}
            maxValue={Math.ceil(max * 100) / 100}
            onChange={edit}
            isDisabled={busy}
            formatOptions={{
              minimumFractionDigits: ratio ? 2 : 0,
              maximumFractionDigits: 2,
            }}
          >
            <Label>{label}</Label>
            <Group className="py-field">
              <NumericInput />
              {!ratio && <span aria-hidden="true">cm</span>}
            </Group>
          </NumberField>
          {targets[key] !== undefined && (
            <Tool
              label={"Reset " + key}
              disabled={busy || targets[key] === undefined}
              onPress={() => change(key, undefined)}
            >
              <RotateCcw />
            </Tool>
          )}
        </div>
        <Range
          disabled={busy}
          label={key}
          min={Math.floor(min / step) * step}
          max={Math.ceil(max / step) * step}
          value={v}
          step={step}
          change={edit}
        />
      </div>
    );
  }
  const extras = fields.filter(([k]) => !basic.includes(k));
  const visible = advanced
    ? extras
    : basic
        .map((k) => fields.find((f) => f[0] === k))
        .filter((v): v is Field => !!v);
  const selectedName = title ?? preset;
  const engine = options.installation.match(/UE_(\d+\.\d+)/i)?.[1];
  return (
    <>
      <div className="bodyStage">
        <canvas ref={canvas} aria-label="MetaHuman body preview" />
        <span className="viewName">
          <Box /> Perspective
        </span>
        <button className="frontView" onClick={() => scene.current?.reset()}>
          <Axis3D /> Front <kbd>Home</kbd>
        </button>
        <div className="camera">
          <Tool label="Reset camera" onPress={() => scene.current?.reset()}>
            <Maximize />
          </Tool>
          <Tool
            label="Frame preview (F)"
            onPress={() => scene.current?.frame()}
          >
            <Focus />
          </Tool>
          <span className="divider" />
          <Tool
            label="Ground grid"
            active={grid}
            onPress={() => toggleGrid(!grid)}
          >
            <Grid2x2 />
          </Tool>
          <Tool
            label="Wireframe"
            active={wire}
            onPress={() => toggleWire(!wire)}
          >
            <Layers3 />
          </Tool>
          <Tool
            label="Lighting"
            active={lighting}
            onPress={() => adjust(!lighting)}
          >
            <Sun />
          </Tool>
        </div>
        {lighting && (
          <div className="lighting">
            <small>Key light</small>
            <Range
              value={light}
              min={0}
              max={5}
              step={0.1}
              change={expose}
              label="Key light"
            />
          </div>
        )}
        <div className="bodyCaption">
          {status}
          {loading && !busy && (
            <div className="row" role="status">
              <Spinner />
              {fields.length
                ? "Preview · updating in Unreal…"
                : "Loading preset in Unreal…"}
            </div>
          )}
        </div>
        <div className="viewLabel">
          <Mouse />
          <span>
            {
              "Drag to orbit     ·     Scroll to zoom     ·     Right drag to pan"
            }
          </span>
          <button onClick={() => scene.current?.frame()}>
            <kbd>F</kbd> Frame selection
          </button>
        </div>
      </div>
      <aside className="right dock">
        <PanelHeading
          icon={advanced ? <SlidersHorizontal /> : <UserRoundPlus />}
          title={advanced ? "Body measurements" : "Create a MetaHuman"}
          subtitle={
            advanced
              ? preset + "  /  Additional controls"
              : "Unreal Engine" + (engine ? " " + engine : "") + "  /  Preset"
          }
        >
          <Tool label="Choose engine" disabled={busy} onPress={chooseEngine}>
            <Ellipsis />
          </Tool>
        </PanelHeading>
        <div
          key={advanced ? "more" : "main"}
          className="panelScroll bodyForm"
          data-compact={!advanced && !notice}
        >
          <Select
            aria-label="MetaHuman preset"
            isDisabled={busy}
            value={preset}
            onChange={(v) => {
              if (v && v !== preset) {
                choose(String(v));
                reset();
                update([]);
                more(false);
              }
            }}
            items={options.names.map((id) => ({
              id,
              label: id,
              icon: <UserRound />,
            }))}
          />
          {!advanced && (
            <Input
              className="presetName"
              aria-label="Character name"
              placeholder={preset}
              value={selectedName}
              onChange={rename}
              isDisabled={busy}
              endContent={
                selectedName && (
                  <Tool
                    disabled={busy}
                    label="Clear name"
                    onPress={() => rename("")}
                  >
                    <X />
                  </Tool>
                )
              }
            />
          )}
          {notice ? (
            <>
              <div className="infoBox caution" role="alert">
                <CircleAlert />
                <div>
                  <strong>Preview unavailable</strong>
                  <small>
                    Could not start the preview. Check the engine installation
                    and Core Data.
                  </small>
                </div>
              </div>
              <Button
                size="sm"
                isDisabled={busy}
                variant="secondary"
                onPress={() => reload(retry + 1)}
              >
                <RotateCcw /> Retry preview
              </Button>
              <Button
                size="sm"
                isDisabled={busy}
                variant="secondary"
                onPress={chooseEngine}
              >
                Choose engine
              </Button>
              <details>
                <summary>Technical details</summary>
                <p>{notice}</p>
              </details>
              {changed > 0 && (
                <Button size="sm" onPress={reset} variant="secondary">
                  Reset all
                </Button>
              )}
            </>
          ) : fields.length ? (
            <>
              <div className="row between measureHeading">
                <h3>{advanced ? "Shape" : "Body measurements"}</h3>
                <button disabled={!changed || busy} onClick={reset}>
                  Reset all
                </button>
              </div>
              {visible.map(field)}
              {advanced && (
                <p>
                  Unreal adjusts related measurements as you edit. Reset a value
                  to let it follow the rest of the body.
                </p>
              )}
              {(extras.length > 0 || advanced) && (
                <Button
                  size="sm"
                  variant="ghost"
                  onPress={() => more(!advanced)}
                >
                  {advanced ? <ChevronUp /> : <ChevronDown />}
                  {advanced ? "Fewer measurements" : "More measurements"}
                </Button>
              )}
              {advanced && (
                <div className="infoBox">
                  <Info />
                  Drag the preview to orbit. Scroll to zoom.
                </div>
              )}
            </>
          ) : (
            <p>
              The first preview starts a private Unreal Editor. You can also
              create the original preset with its unchanged proportions.
            </p>
          )}
        </div>
        <div className="panelFooter">
          <Button
            isDisabled={busy || !!(changed && (notice || loading))}
            onPress={() =>
              run({
                type: "capture",
                refit,
                request: {
                  preset,
                  measurements: targets,
                  name: selectedName.trim() || preset,
                },
              })
            }
          >
            <span>
              {refit ? "Create and fit wardrobe to" : "Create"}{" "}
              {selectedName.trim() || preset}
            </span>
          </Button>
          <Button
            size="sm"
            isDisabled={busy}
            variant="ghost"
            onPress={advanced ? () => more(false) : back}
          >
            {advanced ? "Back" : "My characters"}
          </Button>
        </div>
      </aside>
    </>
  );
}
