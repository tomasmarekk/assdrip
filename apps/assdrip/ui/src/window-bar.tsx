import { useEffect, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, Square, Copy, X } from "lucide-react";

export function WindowBar({
  children,
  onError,
}: {
  children: ReactNode;
  onError: (message: string) => void;
}) {
  const [maximized, setMaximized] = useState(false);
  const [active, focus] = useState(document.hasFocus());
  const win = getCurrentWindow();
  const fail = (e: unknown) => onError("Window action failed. " + String(e));
  useEffect(() => {
    let closed = false;
    const refresh = () =>
      void win
        .isMaximized()
        .then((value) => {
          if (!closed) setMaximized(value);
        })
        .catch(fail);
    refresh();
    const resize = win.onResized(refresh);
    const change = () => focus(document.hasFocus());
    window.addEventListener("focus", change);
    window.addEventListener("blur", change);
    return () => {
      closed = true;
      void resize.then((off) => off());
      window.removeEventListener("focus", change);
      window.removeEventListener("blur", change);
    };
  }, []);
  const toggle = () => void win.toggleMaximize().catch(fail);
  const Restore = maximized ? Copy : Square;
  return (
    <header
      className="windowBar"
      data-active={active}
      onMouseDown={(e) => {
        if (
          e.button !== 0 ||
          (e.target as Element).closest("button,input,select,a,[role=button]")
        )
          return;
        if (e.detail === 2) toggle();
        else void win.startDragging().catch(fail);
      }}
    >
      {children}
      <div className="captionControls">
        <button
          aria-label="Minimize"
          onClick={() => void win.minimize().catch(fail)}
        >
          <Minus />
        </button>
        <button
          aria-label={maximized ? "Restore" : "Maximize"}
          onClick={toggle}
        >
          <Restore />
        </button>
        <button
          className="closeWindow"
          aria-label="Close window"
          onClick={() => void win.close().catch(fail)}
        >
          <X />
        </button>
      </div>
    </header>
  );
}
