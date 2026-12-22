import { Button, Input, Badge } from "@assdrip/ui";
import { useState } from "react";
import { Check, Trash2, Layers3, Plus } from "lucide-react";
import type { Action, Session } from "./api";
import { LayerThumb } from "./layers";
import type { Viewport } from "./viewport";
import { Tool } from "./controls";

export function worn(session: Session) {
  const count = session.pieces.filter((p) => p.visible).length;
  return session.outfits.findIndex(
    (o) =>
      o.layers.length === count &&
      o.layers.every((i) => session.pieces[i].visible),
  );
}

export function Outfits({
  session,
  run,
  busy,
  view,
  close,
}: {
  session: Session;
  run: (a: Action) => void;
  busy: boolean;
  view?: Viewport;
  close: () => void;
}) {
  const [name, rename] = useState("");
  const [remove, confirm] = useState("");
  const [adding, add] = useState(!session.outfits.length);
  const active = worn(session);
  const visible = session.pieces.filter((p) => p.visible);
  const duplicate = session.outfits.some(
    (o) => o.name.toLowerCase() === name.trim().toLowerCase(),
  );
  return (
    <div className="stack">
      {session.outfits.length > 0 && (
        <>
          <p>Wear a combination to restore its layer visibility.</p>
          <div className="results outfitRows">
            {session.outfits.map((o, i) => (
              <div className="row asset" data-worn={active === i} key={o.name}>
                {o.layers.length > 0 && (
                  <LayerThumb
                    piece={session.pieces[o.layers.at(-1)!]}
                    ready={!busy}
                    view={view}
                  />
                )}
                <div className="grow">
                  <strong>{o.name}</strong>
                  <small
                    title={o.layers
                      .map((index) => session.pieces[index].name)
                      .join(" · ")}
                  >
                    {o.layers.length} garments {i === active && " · Worn now"}
                  </small>
                </div>
                {remove === o.name ? (
                  <>
                    <Button
                      size="sm"
                      variant="ghost"
                      onPress={() => confirm("")}
                    >
                      Keep
                    </Button>
                    <Button
                      size="sm"
                      variant="danger"
                      isDisabled={busy}
                      onPress={() => {
                        confirm("");
                        run({ type: "forgetOutfit", name: o.name });
                      }}
                    >
                      Remove outfit
                    </Button>
                  </>
                ) : (
                  <>
                    {i === active ? (
                      <Check aria-label="Worn" />
                    ) : (
                      <Button
                        isDisabled={busy}
                        size="sm"
                        variant="ghost"
                        onPress={() => run({ type: "wear", name: o.name })}
                      >
                        Wear
                      </Button>
                    )}
                    <Tool
                      disabled={busy}
                      label={"Remove " + o.name + " from saved outfits"}
                      onPress={() => confirm(o.name)}
                    >
                      <Trash2 />
                    </Tool>
                  </>
                )}
              </div>
            ))}
          </div>
        </>
      )}
      {!session.outfits.length || (adding && active === -1) ? (
        <>
          {" "}
          <div className="row between">
            <h3>
              <Layers3 />
              Visible now
            </h3>
            <Badge size="sm">{visible.length} layers</Badge>
          </div>
          {visible.length > 0 && (
            <small>{visible.map((p) => p.name).join(" · ")}</small>
          )}
          {active !== -1 ? (
            <p>
              Wearing {session.outfits[active].name}. Change visible layers in
              the wardrobe to make another outfit.
            </p>
          ) : visible.length < 2 ? (
            <p>
              Use the eye icons to show at least two garments together. You can
              save the combination here.
            </p>
          ) : (
            <>
              <Input
                value={name}
                onChange={rename}
                isInvalid={duplicate}
                label="Outfit name"
                maxLength={60}
                placeholder="Evening wear"
              />

              {duplicate && (
                <small>Choose another name. This outfit already exists.</small>
              )}
              <Button
                isDisabled={busy || !name.trim() || duplicate}
                onPress={() => run({ type: "saveOutfit", name: name.trim() })}
              >
                Save combination
              </Button>
            </>
          )}
        </>
      ) : (
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy || active !== -1}
          onPress={() => add(true)}
        >
          <Plus /> Save current combination
        </Button>
      )}
      <div className="dialogActions">
        <Button onPress={close}>Done</Button>
      </div>
    </div>
  );
}
