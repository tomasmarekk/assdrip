import { useEffect, useRef, useState } from "react";
import { GripVertical, Shirt } from "lucide-react";
import type { Piece } from "./api";
import type { Viewport } from "./viewport";

export function LayerThumb({
  piece,
  view,
  ready,
}: {
  piece: Piece;
  view?: Viewport;
  ready: boolean;
}) {
  const [image, set] = useState<string>();
  useEffect(() => {
    if (!ready || !view || !piece.visible) return;
    let active = true;
    const frame = requestAnimationFrame(() => {
      void view.thumbnail(piece.id)?.then((next) => {
        if (active && next) set(next);
      });
    });
    return () => {
      active = false;
      cancelAnimationFrame(frame);
    };
  }, [view, piece.id, piece.revision, piece.visible, ready]);
  return image ? <img src={image} alt="" className="thumb" /> : <Shirt />;
}

// WebView2 owns native file drops. Pointer capture keeps internal reordering
// independent of those drops and supports dragging beyond the visible list.
export function Grip({
  id,
  move,
}: {
  id: string;
  move: (target: string) => void;
}) {
  const stop = useRef<() => void>(() => {});
  useEffect(() => () => stop.current(), []);
  return (
    <span
      aria-hidden="true"
      className="grip"
      title="Drag to change layer order"
      onPointerDown={(e) => {
        if (e.button !== 0 || !e.isPrimary) return;
        e.preventDefault();
        const handle: HTMLSpanElement = e.currentTarget,
          pointer = e.pointerId;
        const row = handle.closest<HTMLElement>("[data-layer]")!,
          list = row.parentElement!;
        handle.setPointerCapture(pointer);
        let destination: HTMLElement | undefined;
        row.classList.add("moving");
        const ac = new AbortController(),
          options = { signal: ac.signal };
        function reset() {
          ac.abort();
          row.classList.remove("moving");
          destination?.classList.remove("insertAbove", "insertBelow");
          if (handle.hasPointerCapture(pointer))
            handle.releasePointerCapture(pointer);
          stop.current = () => {};
        }
        function locate(e: PointerEvent) {
          if (e.pointerId !== pointer) return;
          destination?.classList.remove("insertAbove", "insertBelow");
          const bounds = list.getBoundingClientRect();
          if (e.clientY < bounds.top + 26) list.scrollTop -= 16;
          if (e.clientY > bounds.bottom - 26) list.scrollTop += 16;
          destination =
            document
              .elementFromPoint(e.clientX, e.clientY)
              ?.closest<HTMLElement>("[data-layer]") ?? undefined;
          if (destination && destination !== row)
            destination.classList.add(
              destination.offsetTop < row.offsetTop
                ? "insertAbove"
                : "insertBelow",
            );
        }
        handle.addEventListener("pointermove", locate, options);
        handle.addEventListener(
          "pointerup",
          (e) => {
            if (e.pointerId !== pointer) return;
            locate(e);
            const target = destination?.dataset.layer;
            reset();
            if (target && target !== id) move(target);
          },
          options,
        );
        handle.addEventListener("lostpointercapture", reset, options);
        handle.addEventListener("pointercancel", reset, options);
        window.addEventListener(
          "keydown",
          (e) => {
            if (e.key === "Escape") reset();
          },
          options,
        );
        window.addEventListener("blur", reset, options);
        stop.current = reset;
      }}
    >
      <GripVertical />
    </span>
  );
}
