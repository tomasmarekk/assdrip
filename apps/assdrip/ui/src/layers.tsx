import { type ReactNode, useEffect, useRef, useState } from "react";
import { GripVertical, Shirt } from "lucide-react";
import type { Piece } from "./api";
import type { Viewport } from "./viewport";

export function LayerThumb({
  piece,
  view,
  ready,
  axis,
  positive,
}: {
  piece: Piece;
  view?: Viewport;
  ready: boolean;
  axis?: 0 | 1 | 2;
  positive?: boolean;
}) {
  const [image, set] = useState<string>();
  useEffect(() => {
    if (!ready || !view || !piece.visible) return;
    let active = true;
    const frame = requestAnimationFrame(() => {
      void view
        .thumbnail(
          piece.id,
          axis === undefined ? undefined : { axis, positive: !!positive },
        )
        ?.then((next) => {
          if (active && next) set(next);
        });
    });
    return () => {
      active = false;
      cancelAnimationFrame(frame);
    };
  }, [view, piece.id, piece.revision, piece.visible, ready, axis, positive]);
  return image ? (
    <img draggable={false} src={image} alt="" className="thumb" />
  ) : (
    <Shirt />
  );
}

// WebView2 owns native file drops. Pointer capture keeps internal reordering
// independent of those drops and supports dragging beyond the visible list.
export function LayerCard({
  id,
  move,
  children,
  selected,
  enabled,
  reserveGrip,
}: {
  id: string;
  move: (target: string) => void;
  children: ReactNode;
  selected: boolean;
  enabled: boolean;
  reserveGrip: boolean;
}) {
  const stop = useRef(() => {}),
    dragged = useRef(false);
  useEffect(() => () => stop.current(), []);
  return (
    <div
      data-layer={id}
      className={"layer row " + (selected ? "selected" : "")}
      onClickCapture={(e) => {
        if (dragged.current && e.detail) {
          e.stopPropagation();
          e.preventDefault();
          dragged.current = false;
        }
      }}
      onPointerDownCapture={(e) => {
        if (!e.isPrimary || e.button !== 0) return;
        dragged.current = false;
        if (
          !enabled ||
          (e.target as Element).closest("button:not(.layer-main)")
        )
          return;
        stop.current();
        const row = e.currentTarget,
          list = row.parentElement!,
          pointer = e.pointerId,
          x = e.clientX,
          y = e.clientY;
        let destination: HTMLElement | undefined;
        const ac = new AbortController(),
          options = { capture: true, signal: ac.signal };
        function reset() {
          ac.abort();
          row.classList.remove("moving");
          destination?.classList.remove("insertAbove", "insertBelow");
          if (row.hasPointerCapture(pointer))
            row.releasePointerCapture(pointer);
          stop.current = () => {};
        }
        function locate(e: PointerEvent) {
          if (e.pointerId !== pointer) return;
          if (!dragged.current) {
            if (Math.hypot(e.clientX - x, e.clientY - y) < 5 || !e.buttons)
              return;
            dragged.current = true;
            row.classList.add("moving");
            row.setPointerCapture(pointer);
          }
          destination?.classList.remove("insertAbove", "insertBelow");
          const bounds = list.getBoundingClientRect();
          if (e.clientY < bounds.top + 26) list.scrollTop -= 16;
          if (e.clientY > bounds.bottom - 26) list.scrollTop += 16;
          destination =
            document
              .elementFromPoint(e.clientX, e.clientY)
              ?.closest<HTMLElement>("[data-layer]") ?? undefined;
          if (destination?.parentElement !== list) destination = undefined;
          if (destination && destination !== row)
            destination.classList.add(
              destination.offsetTop < row.offsetTop
                ? "insertAbove"
                : "insertBelow",
            );
        }
        window.addEventListener("pointermove", locate, options);
        window.addEventListener(
          "pointerup",
          (e) => {
            if (e.pointerId !== pointer) return;
            if (dragged.current) locate(e);
            const target = destination?.dataset.layer;
            reset();
            if (target && target !== id) move(target);
          },
          options,
        );
        row.addEventListener(
          "lostpointercapture",
          (e) => {
            if (e.target === row) reset();
          },
          options,
        );
        window.addEventListener("pointercancel", reset, options);
        window.addEventListener(
          "keydown",
          (e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              reset();
            }
          },
          options,
        );
        window.addEventListener("blur", reset, options);
        stop.current = reset;
      }}
    >
      {reserveGrip && (
        <span
          className="grip"
          style={enabled ? undefined : { visibility: "hidden" }}
          aria-hidden="true"
          title="Drag the card to change layer order"
        >
          <GripVertical />
        </span>
      )}
      {children}
    </div>
  );
}
