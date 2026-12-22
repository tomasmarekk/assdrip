import { useEffect, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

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
          <svg width="16" height="16" aria-hidden="true" fill="currentColor">
            <rect x="2.5" y="7.5" width="11" height="1" rx=".1" />
          </svg>
        </button>
        <button
          aria-label={maximized ? "Restore" : "Maximize"}
          onClick={toggle}
        >
          <svg
            width="16"
            height="16"
            aria-hidden="true"
            stroke="currentColor"
            fill="none"
          >
            {maximized ? (
              <>
                <rect x="5" y="3" width="8" height="8" rx="1" />
                <rect
                  className="frontWindow"
                  x="3"
                  y="5"
                  width="8"
                  height="8"
                  rx="1"
                />
              </>
            ) : (
              <rect x="3" y="3" width="10" height="10" rx="1" />
            )}
          </svg>
        </button>
        <button
          className="closeWindow"
          aria-label="Close window"
          onClick={() => void win.close().catch(fail)}
        >
          <svg width="16" height="16" aria-hidden="true" fill="currentColor">
            <rect
              x="1.25"
              y="7.55"
              width="13.5"
              height=".9"
              rx=".45"
              transform="rotate(45 8 8)"
            />
            <rect
              x="1.25"
              y="7.55"
              width="13.5"
              height=".9"
              rx=".45"
              transform="rotate(-45 8 8)"
            />
          </svg>
        </button>
      </div>
    </header>
  );
}
