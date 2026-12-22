import { Button, Slider } from "@assdrip/ui";
import { Ellipsis, Grid2x2, Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Piece, Action } from "./api";
import type { Viewport } from "./viewport";
import { PanelHeading } from "./panels";
import { Property } from "./wardrobe-dialogs";
import { Tool } from "./controls";

export function DetailPanel({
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
  const saved = item.detail ?? 100;
  const [target, set] = useState(saved);
  const [count, display] = useState<number>();
  const [error, warn] = useState("");
  const [pending, wait] = useState(false);
  const [options, expand] = useState(false);
  const queue = useRef<number | null>(null);
  const running = useRef(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      queue.current = null;
      view.cancelDetail(item);
    };
  }, [view, item.id, item.revision]);
  async function pump() {
    if (running.current) return;
    running.current = true;
    while (queue.current !== null && alive.current) {
      const value = queue.current;
      queue.current = null;
      try {
        const n = await view.previewDetail(item, value);
        if (queue.current === null && alive.current) display(n);
      } catch (e) {
        if (queue.current === null && alive.current) warn(String(e));
      }
    }
    running.current = false;
    if (alive.current) wait(false);
  }
  function change(value: number) {
    set(value);
    display(undefined);
    warn("");
    wait(true);
    queue.current = value;
    void pump();
  }
  const current = view.detailCount(item.id) ?? item.faces;
  const estimate =
    count ??
    (target === saved ? current : Math.round((item.faces * target) / 100));
  return (
    <>
      <PanelHeading
        icon={<Grid2x2 />}
        title="Mesh detail"
        subtitle={item.name + "  /  Geometry"}
      >
        <Tool
          label="Mesh options"
          active={options}
          onPress={() => expand(!options)}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
      <div className="panelScroll meshDetail">
        {options && (
          <Button
            size="sm"
            variant="secondary"
            onPress={() => view.frame(item.id)}
          >
            Frame mesh
          </Button>
        )}
        <Property label="Current triangles">
          {current.toLocaleString("en")}
        </Property>
        <Property label="Original source">
          <span title={item.sourceName}>{item.sourceName || item.name}</span>
        </Property>
        <div
          className="layerAmount"
          title="Open edges and seams can limit reduction. 100% restores the full imported mesh."
        >
          <div className="row between">
            <span>Detail</span>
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
          />
        </div>
        <Property label="Estimated triangles">
          <span aria-live="polite" aria-busy={pending}>
            {estimate.toLocaleString("en")}
          </span>
        </Property>
        <div className="infoBox">
          <Info />
          Detail changes apply to the viewport and exports. Brushes always use
          the full imported surface.
        </div>
        <div className="row equal">
          <Button
            size="sm"
            variant="secondary"
            isDisabled={disabled || pending}
            onPress={() => change(target)}
          >
            {pending ? "Updating…" : "Preview"}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={disabled}
            onPress={() => change(100)}
          >
            Reset
          </Button>
        </div>
        {error && <small role="alert">{error}</small>}
      </div>
      <div className="panelFooter">
        <Button
          isDisabled={
            disabled ||
            pending ||
            !!error ||
            saved === target ||
            count === undefined
          }
          onPress={async () => {
            if (
              await run({
                type: "detail",
                id: item.id,
                revision: item.revision,
                value: target,
              })
            )
              back();
          }}
        >
          Apply detail
        </Button>
        <Button size="sm" variant="ghost" isDisabled={disabled} onPress={back}>
          Cancel
        </Button>
      </div>
    </>
  );
}
