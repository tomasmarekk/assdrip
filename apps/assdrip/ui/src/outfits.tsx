import { Button, Input } from "@assdrip/ui";
import { useState, type ReactNode } from "react";
import { Check, Trash2, Layers3, Plus, Info } from "lucide-react";
import type { Action, Session, Piece } from "./api";
import { LayerThumb } from "./layers";
import type { Viewport } from "./viewport";
import { Tool, Dialog } from "./controls";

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
  status,
}: {
  session: Session;
  run: (a: Action) => Promise<boolean | undefined>;
  busy: boolean;
  view?: Viewport;
  close: () => void;
  status: ReactNode;
}) {
  const [name, rename] = useState("");
  const [remove, confirm] = useState("");
  const [adding, add] = useState(false);
  const saved = session.outfits;
  const active = worn(session);
  const visible = session.pieces.filter((p) => p.visible).reverse();
  const duplicate = saved.some(
    (o) => o.name.toLowerCase() === name.trim().toLowerCase(),
  );
  const target = saved.find((o) => o.name === remove);
  const back = () => (saved.length ? add(false) : close());
  const thumbnail = (piece: Piece) => (
    <span className="outfitThumb">
      <LayerThumb piece={piece} ready={!busy} view={view} />
    </span>
  );
  function summary(o: Session["outfits"][number]) {
    return (
      <div key={o.name} className="row dialogItem outfitSummary">
        <span className="tileIcon">
          <Layers3 />
        </span>
        <div className="grow">
          <strong>{o.name}</strong>
          <small>
            {o.layers.length} {target ? "layers" : "visible layers"}
          </small>
        </div>
        {!target && (
          <Button
            size="sm"
            variant="ghost"
            isDisabled={busy}
            onPress={() => run({ type: "wear", name: o.name })}
          >
            Wear
          </Button>
        )}
      </div>
    );
  }
  if (target)
    return (
      <Dialog
        title={"Remove " + target.name + "?"}
        icon={<Trash2 />}
        close={() => confirm("")}
      >
        {status}
        <p>
          Remove the saved combination from this wardrobe. All{" "}
          {target.layers.length} garments remain in Layers.
        </p>
        {summary(target)}
        <div className="dialogActions">
          <Button variant="secondary" onPress={() => confirm("")}>
            Cancel
          </Button>
          <Button
            variant="danger"
            isDisabled={busy}
            onPress={async () => {
              if (await run({ type: "forgetOutfit", name: target.name })) {
                confirm("");
                if (saved.length === 1) close();
              }
            }}
          >
            Remove outfit
          </Button>
        </div>
      </Dialog>
    );
  if (!saved.length || adding) {
    if (visible.length < 2)
      return (
        <Dialog title="Outfits" icon={<Layers3 />} close={close}>
          {status}
          <p>Show at least two garments to save a combination.</p>
          {visible.length > 0 && (
            <div className="row dialogItem outfitSingle">
              {thumbnail(visible[0])}
              <div className="grow">
                <strong>{visible[0].name}</strong>
                <small>Only visible layer</small>
              </div>
            </div>
          )}
          <div className="infoBox">
            <Info />
            Show another garment in Layers, then return to Outfits.
          </div>
          <div className="dialogActions">
            <Button variant="secondary" onPress={close}>
              Back to layers
            </Button>
            <Button isDisabled>Save combination</Button>
          </div>
        </Dialog>
      );
    return (
      <Dialog title="Outfits" icon={<Layers3 />} close={back}>
        {status}
        <p>
          Choose the layers with the eye controls, then name this combination.
        </p>
        <div className="row between outfitLabel">
          <strong>Visible now</strong>
          <small>{visible.length} garments</small>
        </div>
        <div className="outfitGrid">
          {visible.map((p) => (
            <div key={p.id} title={p.name}>
              {thumbnail(p)}
              <small>{p.name}</small>
            </div>
          ))}
        </div>
        <strong className="outfitLabel">Outfit name</strong>
        <Input
          aria-label="Outfit name"
          value={name}
          onChange={rename}
          isInvalid={duplicate}
          maxLength={60}
          placeholder="Evening suit"
        />
        {duplicate && (
          <small role="alert">
            Choose another name. This outfit already exists.
          </small>
        )}
        {!!saved.length && (
          <>
            <strong className="outfitLabel">Saved outfits</strong>
            {saved.map(summary)}
          </>
        )}
        <div className="dialogActions">
          <Button variant="secondary" onPress={back}>
            Cancel
          </Button>
          <Button
            isDisabled={busy || !name.trim() || duplicate || active !== -1}
            onPress={async () => {
              if (await run({ type: "saveOutfit", name: name.trim() })) {
                rename("");
                add(false);
              }
            }}
          >
            Save combination
          </Button>
        </div>
      </Dialog>
    );
  }
  return (
    <Dialog title="Saved outfits" icon={<Layers3 />} close={close}>
      {status}
      <p>Wear a combination to restore its layer visibility.</p>
      <div className="outfitRows">
        {saved.map((o, i) => (
          <div className="row asset" data-worn={active === i} key={o.name}>
            {thumbnail(session.pieces[o.layers.at(-1)!])}
            <div className="grow">
              <strong>{o.name}</strong>
              <small
                title={o.layers
                  .map((index) => session.pieces[index].name)
                  .join(" · ")}
              >
                {o.layers.length} garments{i === active && "  ·  Worn now"}
              </small>
            </div>
            <span className="outfitDelete">
              <Tool
                disabled={busy}
                label={"Remove " + o.name + " from saved outfits"}
                onPress={() => confirm(o.name)}
              >
                <Trash2 />
              </Tool>
            </span>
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
          </div>
        ))}
      </div>
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy || active !== -1}
        onPress={() => add(true)}
      >
        <Plus />
        Save current combination
      </Button>
      <div className="dialogActions">
        <Button onPress={close}>Done</Button>
      </div>
    </Dialog>
  );
}
