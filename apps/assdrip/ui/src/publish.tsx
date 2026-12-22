import { AssetCheckbox } from "./asset-checkbox";
import { countLabel, exportLayers } from "./selection";
import { Button, Select, Badge } from "@assdrip/ui";
import { useState } from "react";
import {
  FolderOutput,
  Box,
  Bone,
  CheckCircle2,
  Circle,
  Info,
} from "lucide-react";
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
      editable: boolean;
      converted?: string[];
      status: "staged";
    };
export function Publish({
  close,
  session,
  options,
  busy,
  run,
  result,
  create,
}: {
  close: () => void;
  session: Session;
  options?: Options;
  busy: boolean;
  run: (a: Action) => void;
  result?: Collection;
  create: () => void;
}) {
  const [scope, setScope] = useState<boolean>();
  const { layers, visible, outfits, visibleOnly, canChoose } = exportLayers(
    session,
    scope,
  );
  const fabricCount = layers.filter((p) => p.movement).length;
  const missing = layers.filter((p) => !p.weighted);
  const transparent = layers.filter((p) => p.opacityReview);
  const review = JSON.stringify(transparent.map((p) => [p.id, p.revision]));
  const [approval, approve] = useState("");
  const opaque = transparent.length > 0 && approval === review;
  const current = session.outfits[worn(session)];
  const initial = current
    ? "outfit:" + current.name
    : visible.length > 1
      ? "combined"
      : (visible[0]?.id ?? "none");
  const [active, wear] = useState(initial);
  const [second, choose] = useState("none");
  const [wearers, share] = useState<string[]>([]);
  const [sizes, setSizes] = useState<string[]>([]);
  const [editable, includeSources] = useState(false);
  const [installation, setInstallation] = useState<string | null>(null);
  const [format, setFormat] = useState(
    session.profile?.project || session.profile?.canConnect || !layers.length
      ? "native"
      : "fbx",
  );
  const [choosing, chooseFormat] = useState(true);
  const transfer = !!missing.length && (
    <>
      <p>{missing.map((p) => p.name).join(", ")} · missing weights</p>
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={() =>
          run({
            type: "transferMissing",
            distance: 85,
            visible_only: visibleOnly,
          })
        }
      >
        Transfer missing weights · 85 mm
      </Button>
    </>
  );
  const selector = layers.length > 0 && (
    <>
      <Button
        variant="secondary"
        size="sm"
        isDisabled={busy}
        onPress={() => chooseFormat(true)}
      >
        Change format ·{" "}
        {format === "fbx" ? "Skeletal meshes" : "MetaHuman wardrobe"}
      </Button>
      {canChoose && (
        <AssetCheckbox
          name={`Visible layers only (${visible.length} of ${session.pieces.length})`}
          detail={
            visibleOnly
              ? "Skip hidden originals and outfits that use them. The same selection applies to each fitted size."
              : "Export the full wardrobe, including hidden layers."
          }
          disabled={busy}
          selected={visibleOnly}
          onChange={(v) => {
            setScope(v);
            wear(initial);
            approve("");
          }}
        />
      )}
    </>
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
          {countLabel(result.characters.length, "character")} ·{" "}
          {countLabel(result.wardrobe.length, "Wardrobe Item")} ·{" "}
          {result.status === "shared"
            ? "UE " + result.engine
            : countLabel(result.sizes, "fitted size")}
        </p>
        <small>{result.project}</small>
        {result.status === "staged" && !!result.converted?.length && (
          <p>Exported as opaque fabric · {result.converted.join(", ")}</p>
        )}
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy}
          onPress={() => run({ type: "reveal", target: "export" })}
        >
          Show Wardrobe.uproject in Explorer
        </Button>
        {result.status === "staged" && result.editable && (
          <div className="projectInfo stack">
            <h3>Editable copy included</h3>
            <p>
              Share the whole project folder. In AssDrip, open
              Editable/wardrobe.adwardrobe to continue fitting. Choose Export to
              connect to the included Wardrobe.uproject on another computer.
            </p>
            {result.sizes > 1 && (
              <small>Additional size folders are inside Editable.</small>
            )}
          </div>
        )}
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
  if (choosing && layers.length)
    return (
      <div className="stack">
        <p>Choose the format that matches your target rig.</p>
        {(["native", "fbx"] as const).map((f) => (
          <Button
            variant="ghost"
            key={f}
            aria-pressed={format === f}
            className="panelAction format"
            onPress={() => setFormat(f)}
          >
            <span className="tileIcon">
              {f === "native" ? <Box /> : <Bone />}
            </span>
            <span className="grow">
              <strong>
                {f === "native"
                  ? "MetaHuman wardrobe"
                  : "Skeletal meshes (.fbx)"}
              </strong>
              <small>
                {f === "native"
                  ? "Resizable outfits in a new Unreal project"
                  : "Original weights on a shared rig"}
              </small>
            </span>
            {format === f ? <CheckCircle2 /> : <Circle />}
          </Button>
        ))}
        <div className="infoBox">
          <Info />
          Unreal recalculates weights for resizable outfits. Choose FBX to
          preserve the painted weights on this body.
        </div>
        <div className="dialogActions">
          <Button variant="secondary" onPress={close}>
            Cancel
          </Button>
          <Button isDisabled={busy} onPress={() => chooseFormat(false)}>
            Continue
          </Button>
        </div>
      </div>
    );
  if (format === "fbx" && layers.length)
    return (
      <div className="stack">
        {selector}
        <h3>{session.name}</h3>
        <p>
          Save one skinned FBX per selected piece. Each uses the current fit,
          your painted weights and the selected body’s skeleton. No motion clip
          is required.
        </p>
        <small>
          For projects without MetaHuman Creator or teams using a shared
          skeleton. These meshes fit this body only. FBX excludes the character
          and parametric Wardrobe Items.
        </small>
        {fabricCount > 0 && (
          <small>
            FBX uses bone motion only. Choose Unreal to include Chaos Cloth or
            save the wardrobe to keep your movement maps.
          </small>
        )}
        {transfer}
        <Button
          isDisabled={busy || !!missing.length}
          onPress={async () => {
            const folder = await pick("exchange");
            if (folder)
              run({ type: "exchange", folder, visible_only: visibleOnly });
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
        {session.profile?.canConnect && (
          <>
            <h3>Connect this wardrobe to Unreal</h3>
            <p>
              Select Wardrobe.uproject from the shared collection. AssDrip will
              capture the original character in a private copy and compare the
              mesh, skeleton and motion before keeping your edits.
            </p>
            <small>
              Keep Editable/Source with the project. Use the matching UE 5.9
              build and save your connected wardrobe to a new folder.
            </small>
            <Button
              isDisabled={busy}
              onPress={async () => {
                const project = await pick("project");
                if (project)
                  run({
                    type: "reconnect",
                    project,
                    installation: installation ?? options?.installation ?? null,
                  });
              }}
            >
              Connect from Wardrobe.uproject
            </Button>
            <div className="row between">
              <small>
                {installation ??
                  options?.installation ??
                  "Find the installed editor automatically"}
              </small>
              <Button
                variant="ghost"
                size="sm"
                isDisabled={busy}
                onPress={async () => {
                  const path = await pick("engine");
                  if (path) setInstallation(path);
                }}
              >
                Change editor
              </Button>
            </div>
          </>
        )}
        {!session.profile?.canConnect && (
          <p>
            Native export needs a character created from a preset or imported
            from a compatible Unreal project.
          </p>
        )}
        <Button variant="secondary" isDisabled={busy} onPress={create}>
          Choose a character
        </Button>
      </div>
    );
  return (
    <div className="stack">
      {selector}
      <div className="row between">
        <h3>{session.name}</h3>
        <Badge size="sm">
          {layers.length} {layers.length === 1 ? "piece" : "pieces"}
        </Badge>
      </div>
      <p>
        Build a separate Unreal project with the character and selected items.
        Your game stays unchanged.
      </p>
      {layers.length > 0 && (
        <Select
          value={active}
          onChange={(v) => wear(String(v))}
          label="Outfit worn on open"
          items={[
            { id: "none", label: "Keep current selection" },
            ...(visible.length > 1 && !current
              ? [
                  {
                    id: "combined",
                    label: "Visible layers together (" + visible.length + ")",
                  },
                ]
              : []),
            ...outfits.map((o) => ({
              id: "outfit:" + o.name,
              label: "Outfit · " + o.name + " (" + o.layers.length + ")",
            })),
            ...layers.map((l, i) => ({
              id: l.id,
              label: i + 1 + " · " + l.name,
            })),
          ]}
        />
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
              variant="secondary"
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
              <AssetCheckbox
                key={p.hash}
                name={p.asset.split("/").at(-1) || p.asset}
                detail={p.asset}
                disabled={busy}
                selected={wearers.includes(p.hash)}
                onChange={(v) =>
                  share(
                    v
                      ? [...wearers, p.hash]
                      : wearers.filter((h) => h !== p.hash),
                  )
                }
              />
            ))}
          </div>
        </>
      )}
      {options && (
        <Select
          value={second}
          onChange={(v) => choose(String(v))}
          label="Share this wardrobe with another preset"
          items={[
            { id: "none", label: "No additional character" },
            ...options.names.map((id) => ({ id, label: id })),
          ]}
        />
      )}
      {transfer}
      {outfits.length > 0 && (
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
      {transparent.length > 0 && (
        <div className="projectInfo stack">
          <h3>Review transparency</h3>
          <p>
            {transparent.map((p) => p.name).join(", ")} · The viewport shows the
            solid fabric that Unreal will receive. Cutouts and sheer panels may
            look filled in.
          </p>
          <AssetCheckbox
            name="Use the opaque preview for this export"
            detail="Drops transparency from the Unreal materials. Original files stay unchanged."
            disabled={busy}
            selected={opaque}
            onChange={(v) => approve(v ? review : "")}
          />
        </div>
      )}
      <AssetCheckbox
        name="Include editable AssDrip files"
        detail="Includes original garments, edits, skin previews, motion, the source character and its Unreal dependencies."
        disabled={busy}
        selected={editable}
        onChange={includeSources}
      />
      {fabricCount > 0 && (
        <small>
          Chaos Cloth · {fabricCount} {fabricCount === 1 ? "piece" : "pieces"}{" "}
          with movement. Check the loose areas on a rigged character. MetaHuman
          Creator skips cloth simulation in previews without Face DNA.
        </small>
      )}
      {!!layers.length && (
        <small>
          Unreal recalculates skin weights for resizable outfits. Choose FBX for
          an exact copy of your painted weights on this body.
        </small>
      )}
      <small>
        Each piece becomes a separate parametric Wardrobe Item. One outfit can
        be active in the Outfits slot. Requires the matching UE 5.9 build.
      </small>
      <Button
        isDisabled={
          busy ||
          !!missing.length ||
          (!session.clip && layers.length > 0) ||
          (transparent.length > 0 && !opaque)
        }
        onPress={async () => {
          const folder = await pick("export");
          if (folder) {
            approve("");
            run({
              type: "publish",
              visible_only: visibleOnly,
              folder,
              editable,
              opaque,
              wearers,
              sizes,
              active: active === "none" ? null : active,
              second: second === "none" ? null : second,
            });
          }
        }}
      >
        <FolderOutput />
        Create Unreal project
      </Button>
    </div>
  );
}
