import { Button, Label, Select, ListBox, Chip, Checkbox } from "@heroui/react";
import { useState } from "react";
import { FolderOutput } from "lucide-react";
import { pick, type Action, type Session } from "./api";
import type { Options } from "./character";
import { worn } from "./outfits";

export type Collection =
  | {
      project: string;
      characters: string[];
      wardrobe: string[];
      engine: string;
      status: "shared";
    }
  | {
      status: "skeletal";
      folder: string;
      meshes: { name: string; file: string }[];
      bones: number;
    }
  | {
      project: string;
      characters: string[];
      wardrobe: string[];
      sizes: number;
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
  const visible = layers.filter((p) => p.visible);
  const current = session.outfits[worn(session)];
  const [active, wear] = useState(
    current
      ? "outfit:" + current.name
      : visible.length > 1
        ? "combined"
        : (visible[0]?.id ?? "none"),
  );
  const [second, choose] = useState("none");
  const [wearers, share] = useState<string[]>([]);
  const [sizes, setSizes] = useState<string[]>([]);
  const [format, setFormat] = useState(
    session.profile?.project || !layers.length ? "native" : "fbx",
  );
  const transfer = !!missing.length && (
    <>
      <p>{missing.map((p) => p.name).join(", ")} · missing weights</p>
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={() => run({ type: "transferMissing", distance: 85 })}
      >
        Transfer missing weights · 85 mm
      </Button>
    </>
  );
  const selector = layers.length > 0 && (
    <Select fullWidth value={format} onChange={(v) => setFormat(String(v))}>
      <Label>Export format</Label>
      <Select.Trigger>
        <Select.Value />
        <Select.Indicator />
      </Select.Trigger>
      <Select.Popover>
        <ListBox>
          <ListBox.Item id="native" textValue="MetaHuman wardrobe">
            MetaHuman wardrobe
            <ListBox.ItemIndicator />
          </ListBox.Item>
          <ListBox.Item id="fbx" textValue="Skeletal meshes (.fbx)">
            Skeletal meshes (.fbx)
            <ListBox.ItemIndicator />
          </ListBox.Item>
        </ListBox>
      </Select.Popover>
    </Select>
  );
  if (result?.status === "skeletal")
    return (
      <div className="stack">
        <h3>Skeletal meshes saved</h3>
        <small>{result.folder}</small>
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy}
          onPress={() => run({ type: "reveal", target: "export" })}
        >
          Show files in Explorer
        </Button>
        <div className="results">
          {result.meshes.map((m) => (
            <div className="asset" key={m.file}>
              <strong>{m.name}</strong>
              <small>{m.file}</small>
            </div>
          ))}
        </div>
        <p>
          Import the FBX files into the Content Browser as Skeletal Meshes. Use
          a matching skeleton with the same reference pose ({result.bones}{" "}
          bones). If needed, create a skeleton with the first file and select it
          for the others.
        </p>
        <small>
          Check textures and skinning after import. The material settings are in
          meshes.json.
        </small>
      </div>
    );
  if (result)
    return (
      <div className="stack">
        <h3>Ready for review in Unreal Editor</h3>
        <p>
          {result.characters.length} character(s) · {result.wardrobe.length}{" "}
          Wardrobe Item(s) ·{" "}
          {result.status === "shared"
            ? "UE " + result.engine
            : result.sizes + " fitted size(s)"}
        </p>
        <small>{result.project}</small>
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy}
          onPress={() => run({ type: "reveal", target: "export" })}
        >
          Show Wardrobe.uproject in Explorer
        </Button>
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
          {result.status === "shared"
            ? "The original wardrobe assets were reused. "
            : "The exported assets use Unreal’s own weight transfer. "}
          Test the final assembly and fit for each intended wearer.
        </small>
      </div>
    );
  if (format === "fbx" && layers.length)
    return (
      <div className="stack">
        {selector}
        <h3>{session.name}</h3>
        <p>
          Save one skinned FBX per piece, including hidden layers. Each uses the
          current fit, your painted weights and the selected body’s skeleton. No
          motion clip is required.
        </p>
        <small>
          For projects without MetaHuman Creator or teams using a shared
          skeleton. These meshes fit this body only. FBX excludes the character
          and parametric Wardrobe Items.
        </small>
        {transfer}
        <Button
          isDisabled={busy || !!missing.length}
          onPress={async () => {
            const folder = await pick("exchange");
            if (folder) run({ type: "exchange", folder });
          }}
        >
          <FolderOutput />
          Export {layers.length} {layers.length === 1 ? "mesh" : "meshes"}
        </Button>
      </div>
    );
  if (!session.profile?.project)
    return (
      <div className="stack">
        {selector}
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
      {selector}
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
              <ListBox.Item id="none" textValue="Keep current selection">
                Keep current selection
              </ListBox.Item>
              {visible.length > 1 && !current && (
                <ListBox.Item id="combined" textValue="Combined outfit">
                  Visible layers together ({visible.length})
                  <ListBox.ItemIndicator />
                </ListBox.Item>
              )}
              {session.outfits.map((o) => (
                <ListBox.Item
                  key={"outfit:" + o.name}
                  id={"outfit:" + o.name}
                  textValue={o.name}
                >
                  Outfit · {o.name} ({o.layers.length}){" "}
                  <ListBox.ItemIndicator />
                </ListBox.Item>
              ))}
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
      {layers.length > 0 && session.peers.length > 0 && (
        <div className="stack">
          <div className="row between">
            <h3>Fitted sizes · {sizes.length + 1} / 8</h3>
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy || sizes.length >= 7}
              onPress={async () => {
                const file = await pick("size");
                if (file)
                  setSizes((old) =>
                    old.includes(file) ? old : [...old, file],
                  );
              }}
            >
              Add saved size
            </Button>
          </div>
          <small>
            One size works across bodies. For a more specific fit, add a
            wardrobe saved after Change body. Each item keeps all fitted sizes.
          </small>
          {sizes.map((path, i) => (
            <div className="row asset" key={path}>
              <div>
                <strong>Size {i + 2}</strong>
                <small>{path}</small>
              </div>
              <Button
                isDisabled={busy}
                size="sm"
                variant="ghost"
                onPress={() => setSizes((old) => old.filter((f) => f !== path))}
              >
                Remove
              </Button>
            </div>
          ))}
        </div>
      )}
      {session.peers.length > 0 && (
        <>
          <div className="row between">
            <h3>Other characters in this import</h3>
            <Button
              size="sm"
              variant="tertiary"
              onPress={() =>
                share(
                  wearers.length === session.peers.length
                    ? []
                    : session.peers.map((p) => p.hash),
                )
              }
            >
              {wearers.length === session.peers.length ? "Clear" : "Select all"}
            </Button>
          </div>
          <div className="results stack">
            {session.peers.map((p) => (
              <Checkbox
                key={p.hash}
                isSelected={wearers.includes(p.hash)}
                onChange={(v) =>
                  share(
                    v
                      ? [...wearers, p.hash]
                      : wearers.filter((h) => h !== p.hash),
                  )
                }
              >
                <Checkbox.Control>
                  <Checkbox.Indicator />
                </Checkbox.Control>
                <Checkbox.Content>
                  <Label>{p.asset.split("/").at(-1)}</Label>
                  <small>{p.asset}</small>
                </Checkbox.Content>
              </Checkbox>
            ))}
          </div>
        </>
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
      {transfer}
      {session.outfits.length > 0 && (
        <p>
          Saved outfits are included as additional Wardrobe Items. Each
          combination uses the latest version of its pieces.
        </p>
      )}
      {active === "combined" && (
        <p>
          Creates an additional Wardrobe Item with{" "}
          {visible.map((p) => p.name).join(", ")} worn together. Individual
          items stay in the collection.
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
              wearers,
              sizes,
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
