import { Button, Slider } from "@heroui/react";
import { ChevronDown, ChevronUp, Triangle } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Piece, Action } from "./api";
import type { Viewport } from "./viewport";

export function DetailPanel({
  item,
  view,
  disabled,
  run,
}: {
  item: Piece;
  view?: Viewport;
  disabled: boolean;
  run: (a: Action) => void;
}) {
  const saved = item.detail ?? 100;
  const [open, expand] = useState(false);
  const [target, set] = useState(saved);
  const [count, display] = useState<number>();
  const [error, warn] = useState("");
  const [pending, wait] = useState(false);
  const queue = useRef<number | null>(null);
  const running = useRef(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      queue.current = null;
      view?.cancelDetail(item);
    };
  }, [view, item.id, item.revision]);
  async function pump() {
    if (!view || running.current) return;
    running.current = true;
    try {
      while (queue.current !== null && alive.current) {
        const value = queue.current;
        queue.current = null;
        const n = await view.previewDetail(item, value);
        if (n !== undefined && alive.current) display(n);
      }
    } catch (e) {
      if (alive.current) warn(String(e));
    } finally {
      running.current = false;
      if (alive.current) wait(false);
    }
  }
  function change(value: number) {
    set(value);
    warn("");
    wait(true);
    queue.current = value;
    void pump();
  }
  function cancel() {
    queue.current = null;
    view?.cancelDetail(item);
    set(saved);
    display(undefined);
    warn("");
    wait(false);
  }
  const actual = count ?? view?.detailCount(item.id) ?? item.faces;
  return (
    <section className="layerPanel">
      <Button
        size="sm"
        variant="tertiary"
        className="layerPanelToggle"
        aria-expanded={open}
        isDisabled={disabled || !view}
        onPress={() => {
          if (open) cancel();
          expand(!open);
        }}
      >
        <Triangle />
        Triangles<span>{actual.toLocaleString("en")}</span>
        {open ? <ChevronUp /> : <ChevronDown />}
      </Button>
      {open && (
        <div className="layerOptions stack">
          <div className="row between">
            <strong>Mesh detail</strong>
            <output>{target}%</output>
          </div>
          <Slider
            className="range"
            minValue={1}
            maxValue={100}
            step={1}
            aria-label="Mesh detail"
            isDisabled={disabled}
            value={target}
            onChange={(v) => change(Number(v))}
          >
            <Slider.Track>
              <Slider.Fill />
              <Slider.Thumb />
            </Slider.Track>
          </Slider>
          <div className="row between">
            <small>Faster</small>
            <small>Imported mesh</small>
          </div>
          <small aria-live="polite">
            {pending
              ? "Updating preview…"
              : actual.toLocaleString("en") +
                " of " +
                item.faces.toLocaleString("en") +
                " triangles"}
          </small>
          <small>
            Open edges and seams can limit reduction. Apply to the viewport and
            exports. Brushes always use the full imported surface.
          </small>
          {error && <small role="alert">{error}</small>}
          <div className="row gap">
            <Button
              size="sm"
              isDisabled={
                disabled ||
                pending ||
                !!error ||
                saved === target ||
                count === undefined
              }
              onPress={() =>
                run({
                  type: "detail",
                  id: item.id,
                  revision: item.revision,
                  value: target,
                })
              }
            >
              Apply
            </Button>
            <Button size="sm" variant="ghost" onPress={cancel}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="ghost"
              isDisabled={target === 100 || disabled}
              onPress={() => change(100)}
            >
              100%
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}
