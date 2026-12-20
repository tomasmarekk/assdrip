import { Button, Label, Select, ListBox, Chip } from "@heroui/react";
import { useState } from "react";
import { FolderOutput } from "lucide-react";
import { pick, type Action, type Session } from "./api";
import type { Options } from "./character";

export type Collection = {
  project: string;
  characters: string[];
  wardrobe: string[];
  status: "staged";
};
export function Publish({
  session,
  options,
  busy,
  run,
  result,
  create,
}: {
  session: Session;
  options?: Options;
  busy: boolean;
  run: (a: Action) => void;
  result?: Collection;
  create: () => void;
}) {
  const layers = session.pieces;
  const missing = layers.filter((p) => !p.weighted);
  const [active, wear] = useState(layers.find((p) => p.visible)?.id ?? "none");
  const [second, choose] = useState("none");
  if (result)
    return (
      <div className="stack">
        <h3>Ready for review in Unreal Editor</h3>
        <p>
          {result.characters.length} character(s) · {result.wardrobe.length}{" "}
          Wardrobe Item(s)
        </p>
        <small>{result.project}</small>
        <div className="results">
          {[...result.characters, ...result.wardrobe].map((path) => (
            <div key={path} className="asset">
              <strong>{path.split("/").at(-1)}</strong>
              <small>{path}</small>
            </div>
          ))}
        </div>
        <p>
          Open Wardrobe.uproject, then open a character under AssDrip /
          Characters. Select an outfit in the wardrobe and check it in motion.
        </p>
        <p>
          Use Migrate in the Content Browser to move the character or individual
          Wardrobe Items and their dependencies to another project on the same
          engine build.
        </p>
        <small>
          The exported assets use Unreal’s own weight transfer. Test the final
          assembly and fit for each intended wearer.
        </small>
      </div>
    );
  if (!session.profile?.project)
    return (
      <div className="stack">
        <p>
          Choose a character created in this app or import a MetaHuman from an
          Unreal project. Older captures need their original paired project for
          native builds.
        </p>
        <Button onPress={create}>Choose a character</Button>
      </div>
    );
  return (
    <div className="stack">
      <div className="row between">
        <h3>{session.name}</h3>
        <Chip size="sm">
          {layers.length} {layers.length === 1 ? "piece" : "pieces"}
        </Chip>
      </div>
      <p>
        Build a separate Unreal project with the character and every wardrobe
        item, including hidden layers. Your game stays unchanged.
      </p>
      {layers.length > 0 && (
        <Select fullWidth value={active} onChange={(v) => wear(String(v))}>
          <Label>Outfit worn on open</Label>
          <Select.Trigger>
            <Select.Value />
            <Select.Indicator />
          </Select.Trigger>
          <Select.Popover>
            <ListBox>
              <ListBox.Item id="none" textValue="None">
                None
              </ListBox.Item>
              {layers.map((l, i) => (
                <ListBox.Item key={l.id} id={l.id} textValue={l.name}>
                  {i + 1} · {l.name}
                  <ListBox.ItemIndicator />
                </ListBox.Item>
              ))}
            </ListBox>
          </Select.Popover>
        </Select>
      )}
      {options && (
        <Select fullWidth value={second} onChange={(v) => choose(String(v))}>
          <Label>Share this wardrobe with another preset</Label>
          <Select.Trigger>
            <Select.Value />
            <Select.Indicator />
          </Select.Trigger>
          <Select.Popover>
            <ListBox>
              <ListBox.Item id="none" textValue="No additional character">
                No additional character
              </ListBox.Item>
              {options.names.map((n) => (
                <ListBox.Item key={n} id={n} textValue={n}>
                  {n}
                  <ListBox.ItemIndicator />
                </ListBox.Item>
              ))}
            </ListBox>
          </Select.Popover>
        </Select>
      )}
      {!!missing.length && (
        <p>
          Transfer weights before export for{" "}
          {missing.map((p) => p.name).join(", ")}.
        </p>
      )}
      {layers.length > 0 && !session.clip && (
        <p>Add a compatible motion clip before export.</p>
      )}
      <small>
        Each piece becomes a separate parametric Wardrobe Item. One outfit can
        be active in the Outfits slot. Requires the matching UE 5.9 build.
      </small>
      <Button
        isDisabled={
          busy || !!missing.length || (!session.clip && layers.length > 0)
        }
        onPress={async () => {
          const folder = await pick("export");
          if (folder)
            run({
              type: "publish",
              folder,
              active: active === "none" ? null : active,
              second: second === "none" ? null : second,
            });
        }}
      >
        <FolderOutput />
        Create Unreal project
      </Button>
    </div>
  );
}
