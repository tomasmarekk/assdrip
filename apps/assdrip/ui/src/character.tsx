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
  FolderOpen,
  UserRoundPlus,
  RotateCcw,
  Focus,
  ChevronDown,
  ChevronUp,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { pick, type Action } from "./api";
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
  options,
  busy,
  run,
  name,
  refit,
  back,
}: {
  status: React.ReactNode;
  options?: Options;
  busy: boolean;
  run: (a: Action) => void;
  name: string;
  refit: boolean;
  back: () => void;
}) {
  const [title, rename] = useState(name);
  const [choice, choose] = useState("");
  const [targets, measure] = useState<Record<string, number>>({});
  const [fields, update] = useState<Field[]>([]);
  const [notice, report] = useState("");
  const [loading, wait] = useState(false);
  const [advanced, more] = useState(false);
  const [retry, reload] = useState(0);
  const preset = options?.names.includes(choice) ? choice : options?.names[0];
  const canvas = useRef<HTMLCanvasElement>(null);
  const scene = useRef<ReturnType<typeof previewScene>>(undefined);
  const pending = useRef(false);
  const latest = useRef<(() => void) | undefined>(undefined);
  const changed = Object.keys(targets).length;
  useEffect(() => {
    if (!canvas.current || !preset) return;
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
        if (current) report(String(e));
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
            className="measureField"
            value={pretty(v)}
            step={0.01}
            minValue={Math.floor(min * 100) / 100}
            maxValue={Math.ceil(max * 100) / 100}
            onChange={edit}
            isDisabled={busy}
            formatOptions={{ maximumFractionDigits: 2 }}
          >
            <Label>
              {key}
              {ratio ? "" : " (cm)"}
            </Label>
            <Group className="py-field">
              <Button variant="ghost" slot="decrement" size="sm">
                −
              </Button>
              <NumericInput />
              <Button variant="ghost" slot="increment" size="sm">
                +
              </Button>
            </Group>
          </NumberField>
          <Tool
            label={"Reset " + key}
            disabled={busy || targets[key] === undefined}
            onPress={() => change(key, undefined)}
          >
            <RotateCcw />
          </Tool>
        </div>
        <Range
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
  return (
    <>
      <div className="bodyStage">
        <canvas ref={canvas} aria-label="MetaHuman body preview" />
        <div className="row between">
          <strong>{preset}</strong>
          <Tool label="Reset camera" onPress={() => scene.current?.reset()}>
            <Focus />
          </Tool>
        </div>
        <div className="bodyCaption">
          {status}
          {loading && !busy && (
            <div className="row">
              <Spinner />
              {fields.length
                ? "Preview · updating in Unreal…"
                : "Loading preset in Unreal…"}
            </div>
          )}
          {notice && (
            <>
              <p>{notice}</p>
              <Button size="sm" onPress={() => reload(retry + 1)}>
                Retry preview
              </Button>
            </>
          )}
          {!notice && !loading && preset && (
            <small>Drag to orbit · Scroll to zoom</small>
          )}
        </div>
      </div>
      <aside className="right dock">
        <PanelHeading
          icon={<UserRoundPlus />}
          title="Create a MetaHuman"
          subtitle="Unreal Engine  /  Preset"
        />
        <div className="panelScroll bodyForm">
          <div className="row between">
            <small>
              {options
                ? options.names.length + " local presets"
                : "Locate your Unreal Engine installation"}
            </small>
            <Button
              size="sm"
              isDisabled={busy}
              variant="secondary"
              onPress={async () => {
                const installation = await pick("engine");
                if (installation) {
                  choose("");
                  reset();
                  update([]);
                  run({ type: "presets", installation });
                }
              }}
            >
              <FolderOpen />
              Choose engine
            </Button>
          </div>
          {options && preset && (
            <>
              <div className="bodyMeasures">
                <Select
                  isDisabled={busy}

                  value={preset}
                  onChange={(v) => {
                    if (v && v !== preset) {
                      choose(String(v));
                      reset();
                      update([]);
                    }
                  }}
                  label="MetaHuman preset"
                  items={options.names.map((id) => ({ id, label: id }))}
                />
                <Input
                  value={title}
                  onChange={rename}
                  isDisabled={busy}
                  label="Character name"
                  placeholder={preset}
                />
              </div>
              <div className="row between">
                <h3>Body measurements</h3>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={!changed || busy}
                  onPress={reset}
                >
                  Reset all
                </Button>
              </div>
              {fields.length ? (
                <div className="dimensions">
                  <p>
                    Unreal adjusts related measurements as you edit. Reset a
                    value to let it follow the rest of the body.
                  </p>
                  <div className="bodyMeasures">
                    {basic
                      .map((k) => fields.find((f) => f[0] === k))
                      .filter((v): v is Field => !!v)
                      .map(field)}
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    onPress={() => more(!advanced)}
                  >
                    {advanced ? "Fewer measurements" : "More measurements"} ·{" "}
                    {fields.length - basic.length}
                    {advanced ? <ChevronUp /> : <ChevronDown />}
                  </Button>
                  {advanced && (
                    <div className="bodyMeasures">
                      {fields.filter(([k]) => !basic.includes(k)).map(field)}
                    </div>
                  )}
                </div>
              ) : (
                <p>
                  The first preview starts a private Unreal Editor. You can also
                  create the original preset with its unchanged proportions.
                </p>
              )}
            </>
          )}
        </div>
        <div className="panelFooter">
          {options && preset && (
            <Button
              isDisabled={busy || !!(changed && (notice || loading))}
              onPress={() =>
                run({
                  type: "capture",
                  refit,
                  request: {
                    preset,
                    measurements: targets,
                    name: title.trim() || preset,
                  },
                })
              }
            >
              <UserRoundPlus />
              {refit ? "Create and fit wardrobe to" : "Create"}{" "}
              {title.trim() || preset}
            </Button>
          )}
          <Button size="sm" isDisabled={busy} variant="ghost" onPress={back}>
            Back to my characters
          </Button>
        </div>
      </aside>
    </>
  );
}
