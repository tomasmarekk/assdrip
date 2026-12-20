import { Button, Checkbox, Chip, Input, Label, TextField } from "@heroui/react";
import { useState } from "react";
import {
  FolderOpen,
  Layers3,
  Shirt,
  UserRound,
  FolderPlus,
  FileSearch,
  Clapperboard,
} from "lucide-react";
import {
  pick,
  type Action,
  type Project,
  type Inventory,
  type Piece,
} from "./api";

const groups = [
  { name: "Characters", types: ["MetaHumanCharacter"], icon: UserRound },
  {
    name: "Wardrobe",
    types: [
      "MetaHumanWardrobeItem",
      "ChaosClothAsset",
      "ChaosOutfitAsset",
      "ClothingAssetCommon",
      "MetaHumanCollection",
      "MetaHumanCharacterPalette",
    ],
    icon: Shirt,
  },
  {
    name: "Meshes",
    types: ["SkeletalMesh", "StaticMesh", "Blueprint", "GroomAsset"],
    icon: Layers3,
  },
  { name: "Motion", types: ["AnimSequence"], icon: Clapperboard },
];
type Props = {
  source?: Project;
  inventory?: Inventory;
  busy: boolean;
  run: (a: Action) => void;
  item?: Piece;
};

export function Projects({ source, inventory, run, busy, item }: Props) {
  const [query, filter] = useState(""),
    [tab, select] = useState(0);
  const [motion, pickClip] = useState<string | null>(null);
  const [garments, toggle] = useState<string[]>([]);
  const [checked, check] = useState<number[]>([]);
  const [slug, name] = useState(
    item?.name.replace(/[^A-Za-z0-9_]/g, "").slice(0, 40) ?? "",
  );
  const open = async () => {
    const path = await pick("project");
    if (path) run({ type: "inspect", path });
  };
  const create = async () => {
    const installation = source?.installation ?? (await pick("engine"));
    if (!installation) return;
    const folder = await pick("studio");
    if (folder) run({ type: "createProject", installation, folder });
  };
  const assets = inventory?.assets ?? [];
  const results = assets.filter(
    (a) =>
      groups[tab].types.includes(a.kind) &&
      a.path.toLowerCase().includes(query.toLowerCase()),
  );
  const meta = source?.project;
  return (
    <div className="stack">
      <div className="row">
        <Button size="sm" isDisabled={busy} onPress={open}>
          <FolderOpen />
          Open Unreal project
        </Button>
        <Button
          size="sm"
          isDisabled={busy}
          variant="secondary"
          onPress={create}
        >
          <FolderPlus />
          New project
        </Button>
      </div>
      {!source ? (
        <p>
          Open a game project to browse its assets in a temporary copy. Create
          an authoring project to capture bodies and build wardrobe items with
          AssDripEditor.
        </p>
      ) : (
        <>
          <div className="stack projectInfo">
            <div className="row between">
              <h3>{meta?.name}</h3>
              <Chip size="sm">UE {meta?.association || "custom"}</Chip>
            </div>
            <small>{source.file}</small>
            {meta?.plugin && meta.enabled !== false ? (
              <p>
                AssDripEditor is installed. Open this copy in Unreal Editor and
                choose Tools &gt; AssDrip once loading finishes.
              </p>
            ) : (
              <p>
                Read-only project.{" "}
                {meta?.enabled === false
                  ? "AssDripEditor is disabled."
                  : "This project has no local AssDripEditor plugin."}{" "}
                You can browse its assets without installing one.
              </p>
            )}
            {meta?.wardrobe === false && (
              <small>
                Native Wardrobe Items require UE 5.6 or newer. Check Meshes for
                legacy clothing.
              </small>
            )}
            {source.notes.map((n) => (
              <small key={n}>{n}</small>
            ))}
          </div>
          {source.captures.length > 0 && (
            <>
              <h3>Captured bodies</h3>
              {source.captures.map((entry, i) => (
                <Checkbox
                  key={entry.hash}
                  isSelected={checked.includes(i)}
                  onChange={(v) =>
                    check(v ? [...checked, i] : checked.filter((n) => n !== i))
                  }
                >
                  <Checkbox.Control>
                    <Checkbox.Indicator />
                  </Checkbox.Control>
                  <Checkbox.Content>
                    <Label>
                      {entry.name} · {entry.clips.length} clips
                    </Label>
                  </Checkbox.Content>
                </Checkbox>
              ))}
              <Button
                size="sm"
                isDisabled={busy || !checked.length}
                onPress={() =>
                  run({ type: "importCaptures", indices: checked })
                }
              >
                Import selected
              </Button>
            </>
          )}
          <div className="row between">
            <h3>
              Content {inventory ? " · " + inventory.count + " assets" : ""}
            </h3>
            <Button
              size="sm"
              variant="tertiary"
              isDisabled={busy}
              onPress={async () => {
                const installation =
                  source.installation ?? (await pick("engine"));
                if (installation) run({ type: "index", installation });
              }}
            >
              <FileSearch />
              {inventory
                ? "Refresh"
                : source.installation
                  ? "Scan content"
                  : "Select engine & scan"}
            </Button>
          </div>
          {inventory && (
            <>
              <div className="row tabs">
                {groups.map((g, i) => (
                  <Button
                    size="sm"
                    variant={tab === i ? "secondary" : "ghost"}
                    key={g.name}
                    onPress={() => select(i)}
                  >
                    {g.name}{" "}
                    {assets.filter((a) => g.types.includes(a.kind)).length}
                  </Button>
                ))}
              </div>
              <TextField
                aria-label="Filter content"
                value={query}
                onChange={filter}
              >
                <Input placeholder="Search asset names and folders" />
              </TextField>
              {motion && (
                <div className="row between">
                  <small>Selected clip · {motion.split("/").at(-1)}</small>
                  <Button
                    variant="ghost"
                    size="sm"
                    onPress={() => pickClip(null)}
                  >
                    Clear
                  </Button>
                </div>
              )}
              {tab === 0 && (
                <small>
                  Import creates an editable copy with a motion preview. Choose
                  an animation under Motion or use the default walk.
                </small>
              )}
              {(tab === 1 || tab === 2) && (
                <div className="row between">
                  <Button
                    size="sm"
                    variant="tertiary"
                    isDisabled={busy}
                    onPress={() =>
                      toggle(
                        garments.length
                          ? []
                          : results
                              .filter((a) =>
                                tab === 1
                                  ? a.kind === "MetaHumanWardrobeItem"
                                  : ["StaticMesh", "SkeletalMesh"].includes(
                                      a.kind,
                                    ),
                              )
                              .map((a) => a.path),
                      )
                    }
                  >
                    {garments.length
                      ? "Clear"
                      : "Select all " +
                        (tab === 1 ? "wardrobe items" : "meshes")}
                  </Button>
                  <Button
                    size="sm"
                    isDisabled={busy || !garments.length}
                    onPress={() => run({ type: "garments", paths: garments })}
                  >
                    Add to wardrobe ({garments.length})
                  </Button>
                </div>
              )}
              <div className="results">
                {results.map((a) => {
                  const Icon = groups[tab].icon;
                  return (
                    <div className="row asset" key={a.path}>
                      {[
                        "MetaHumanWardrobeItem",
                        "ChaosClothAsset",
                        "ChaosOutfitAsset",
                        "StaticMesh",
                        "SkeletalMesh",
                      ].includes(a.kind) ? (
                        <Checkbox
                          aria-label={a.name}
                          isSelected={garments.includes(a.path)}
                          onChange={(v) =>
                            toggle(
                              v
                                ? [...garments, a.path]
                                : garments.filter((k) => k !== a.path),
                            )
                          }
                        >
                          <Checkbox.Control>
                            <Checkbox.Indicator />
                          </Checkbox.Control>
                        </Checkbox>
                      ) : (
                        <Icon />
                      )}
                      <div>
                        <strong>{a.name}</strong>
                        <small>
                          {a.kind} · {a.path}
                        </small>
                      </div>
                      {a.kind === "MetaHumanCharacter" && (
                        <Button
                          size="sm"
                          variant="secondary"
                          isDisabled={busy}
                          onPress={() =>
                            run({
                              type: "capture",
                              request: {
                                asset: a.path,
                                name: a.name,
                                clip: motion,
                              },
                            })
                          }
                        >
                          Import
                        </Button>
                      )}
                      {a.kind === "AnimSequence" && (
                        <Button
                          size="sm"
                          variant="secondary"
                          isDisabled={busy}
                          onPress={() => {
                            pickClip(a.path);
                            select(0);
                            filter("");
                          }}
                        >
                          Use clip
                        </Button>
                      )}
                    </div>
                  );
                })}
                {!results.length && <p>No matching assets</p>}
              </div>
            </>
          )}
          {item && meta?.paired && meta.plugin && meta.enabled !== false && (
            <div className="stack">
              <h3>Build a wardrobe item</h3>
              <TextField value={slug} onChange={name}>
                <Label>Asset name</Label>
                <Input />
              </TextField>
              <Button
                size="sm"
                isDisabled={!item.weighted || !slug || busy}
                onPress={() =>
                  run({ type: "stage", id: item.id, path: source.file, slug })
                }
              >
                Prepare {item.name} for Unreal
              </Button>
            </div>
          )}
        </>
      )}
      <Button
        size="sm"
        variant="ghost"
        onPress={async () => {
          const path = await pick("report");
          if (path) run({ type: "report", path });
        }}
      >
        Read an Unreal build result
      </Button>
    </div>
  );
}
