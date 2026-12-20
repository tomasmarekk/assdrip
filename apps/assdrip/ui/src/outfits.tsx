import { Button, Input, Label, TextField, Chip } from "@heroui/react";
import { useState } from "react";
import { Check, Trash2, Layers3 } from "lucide-react";
import type { Action, Session } from "./api";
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
}: {
  session: Session;
  run: (a: Action) => void;
  busy: boolean;
}) {
  const [name, rename] = useState("");
  const [remove, confirm] = useState("");
  const active = worn(session);
  const visible = session.pieces.filter((p) => p.visible);
  const duplicate = session.outfits.some(
    (o) => o.name.toLowerCase() === name.trim().toLowerCase(),
  );
  return (
    <div className="stack">
      <div className="row between">
        <h3>
          <Layers3 />
          Visible now
        </h3>
        <Chip size="sm">{visible.length} layers</Chip>
      </div>
      {visible.length > 0 && (
        <small>{visible.map((p) => p.name).join(" · ")}</small>
      )}
      {active !== -1 ? (
        <p>
          Wearing {session.outfits[active].name}. Change visible layers in the
          wardrobe to make another outfit.
        </p>
      ) : visible.length < 2 ? (
        <p>
          Use the eye icons to show at least two garments together. You can save
          the combination here.
        </p>
      ) : (
        <>
          <TextField value={name} onChange={rename} isInvalid={duplicate}>
            <Label>Outfit name</Label>
            <Input maxLength={60} placeholder="Evening wear" />
          </TextField>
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
      {session.outfits.length > 0 && (
        <>
          <h3>Saved outfits</h3>
          <div className="results">
            {session.outfits.map((o, i) => (
              <div className="row asset" key={o.name}>
                <div className="grow">
                  <strong>{o.name}</strong>
                  <small>
                    {o.layers
                      .map((index) => session.pieces[index].name)
                      .join(" · ")}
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
                      <Chip size="sm">
                        <Check />
                        Worn
                      </Chip>
                    ) : (
                      <Button
                        isDisabled={busy}
                        size="sm"
                        variant="secondary"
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
      <p>
        Each saved outfit uses the latest fit of its garments. Removing an
        outfit keeps the individual pieces. Save the wardrobe to keep these
        choices.
      </p>
    </div>
  );
}
