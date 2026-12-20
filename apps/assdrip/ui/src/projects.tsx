import { Button, Checkbox, Chip, Input, Label, TextField } from "@heroui/react";
import { useEffect, useState } from "react";
import { Share } from "./share";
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
  studio?: string | null;
  inventory?: Inventory;
  busy: boolean;
  run: (a: Action) => void;
  item?: Piece;
};

export function Projects({
  source,
  studio,
  inventory,
  run,
  busy,
  item,
}: Props) {
  const [query, filter] = useState(""),
    [tab, select] = useState(0);
  const [motion, pickClip] = useState<string | null>(null);
  const [preferFbx, useFbx] = useState(false);
  const [sharing, share] = useState(false);
  const reference = preferFbx || !inventory?.native;
  const [people, selectPeople] = useState<string[]>([]);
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
  const editor = inventory?.engine.match(/^5\.\d+/)?.[0];
  useEffect(() => {
    filter("");
    toggle([]);
    pickClip(null);
    selectPeople([]);
    useFbx(false);
    if (
      inventory &&
      (!inventory.native ||
        !inventory.assets.some((a) => a.kind === "MetaHumanCharacter")) &&
      inventory.assets.some((a) => a.kind === "SkeletalMesh")
    ) {
      select(2);
    } else select(0);
  }, [inventory?.assets]);
  const results = assets.filter(
    (a) =>
      groups[tab].types.includes(a.kind) &&
      a.path.toLowerCase().includes(query.toLowerCase()),
  );
  const meta = source?.project;
  const foundPeople = assets
    .filter((a) => a.kind === "MetaHumanCharacter")
    .map((a) => a.path);
  const items = assets
    .filter((a) => a.kind === "MetaHumanWardrobeItem")
    .map((a) => a.path);
  const batch = (characters: string[], clothes: string[], reference = false) =>
    run({
      type: "importProject",
      characters,
      garments: clothes,
      clip: motion,
      reference,
    });
  if (sharing && inventory?.shareVersion && meta)
    return (
      <Share
        name={meta.name}
        inventory={inventory}
        busy={busy}
        run={run}
        back={() => share(false)}
      />
    );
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
      {studio && studio !== source?.file && (
        <div className="stack projectInfo">
          <div className="row between">
            <h3>Current character’s authoring project</h3>
            <Button
              size="sm"
              isDisabled={busy}
              variant="secondary"
              onPress={() => run({ type: "reveal", target: "studio" })}
            >
              <FolderOpen />
              Show in Explorer
            </Button>
          </div>
          <p>
            Open the highlighted .uproject file in Unreal Editor for Tools &gt;
            AssDrip. Close that editor before exporting from Studio.
          </p>
        </div>
      )}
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
            {source.installation && (
              <div className="row between">
                <small>
                  {editor ? "Reader · UE " + editor : "Unreal project reader"}
                  {inventory?.native ? " · Creator enabled" : ""}
                </small>
                <Button
                  size="sm"
                  variant="ghost"
                  isDisabled={busy}
                  onPress={async () => {
                    const installation = await pick("engine");
                    if (installation) run({ type: "index", installation });
                  }}
                >
                  Change editor
                </Button>
              </div>
            )}
            {editor && editor !== meta?.association && (
              <small>
                Reading a copy in UE {editor}. Native assets created in that
                editor require UE {editor} or newer. Select your game's editor
                to keep its version.
              </small>
            )}
            {meta?.plugin && meta.enabled !== false ? (
              <>
                <p>
                  This project contains AssDripEditor. Open it in the matching
                  Unreal Editor and choose Tools &gt; AssDrip once loading
                  finishes.
                </p>
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={busy}
                  onPress={() => run({ type: "reveal", target: "project" })}
                >
                  Show project in Explorer
                </Button>
              </>
            ) : (
              <p>
                Read-only project.{" "}
                {meta?.enabled === false
                  ? "AssDripEditor is disabled."
                  : "This project has no local AssDripEditor plugin."}{" "}
                The AssDrip menu is available in an authoring project. You can
                import here without changing your game.
              </p>
            )}
            {meta?.wardrobe === false && (
              <small>
                Native Wardrobe Items require UE 5.6 or newer. Under Meshes,
                choose a skeletal body for fitting, then import clothing meshes.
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
              {inventory.shareVersion && foundPeople.length > 0 && (
                <Button
                  size="sm"
                  variant="secondary"
                  isDisabled={busy}
                  onPress={() => share(true)}
                >
                  <Shirt /> Share existing wardrobe with characters
                </Button>
              )}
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
              {tab === 0 && inventory.native && (
                <small>
                  The first character opens in Studio. Switch to the others from
                  Character. Choose a clip under Motion or use the default walk.
                </small>
              )}
              {tab === 0 && !inventory.native && (
                <small>
                  This editor can read skeletal references. Open Meshes to
                  choose a body, or scan a copy with the matching UE 5.9 build
                  for native MetaHuman Characters.
                </small>
              )}
              {inventory.native &&
                foundPeople.length > 0 &&
                tab === 0 &&
                !people.length &&
                !garments.length &&
                !query && (
                  <Button
                    size="sm"
                    isDisabled={busy}
                    onPress={() => batch(foundPeople, items)}
                  >
                    Import project · {foundPeople.length} characters &{" "}
                    {items.length} wardrobe items
                  </Button>
                )}
              {people.length > 0 && (
                <div className="row between">
                  <Button
                    size="sm"
                    variant="ghost"
                    isDisabled={busy}
                    onPress={() => {
                      selectPeople([]);
                      toggle([]);
                    }}
                  >
                    Clear selection
                  </Button>
                  <Button
                    size="sm"
                    isDisabled={busy}
                    onPress={() => batch(people, garments)}
                  >
                    Import selected · {people.length} characters &{" "}
                    {garments.length} garments
                  </Button>
                </div>
              )}
              {tab === 0 && inventory.native && !!results.length && (
                <Button
                  size="sm"
                  variant="tertiary"
                  isDisabled={busy}
                  onPress={() =>
                    selectPeople(
                      people.length ? [] : results.map((a) => a.path),
                    )
                  }
                >
                  {people.length
                    ? "Clear characters"
                    : "Select all visible characters"}
                </Button>
              )}
              {tab === 2 && (
                <>
                  {inventory.native && (
                    <Checkbox
                      isSelected={preferFbx}
                      onChange={useFbx}
                      isDisabled={busy}
                    >
                      <Checkbox.Control>
                        <Checkbox.Indicator />
                      </Checkbox.Control>
                      <Checkbox.Content>
                        <Label>
                          Use the editor’s FBX exporter for the body
                        </Label>
                      </Checkbox.Content>
                    </Checkbox>
                  )}
                  <small>
                    Select clothing meshes, then click Use body on the
                    character.
                    {reference
                      ? " FBX references work without AssDripEditor. Choose a clip on the same skeleton under Motion."
                      : " Choose a clip under Motion or use the default walk."}{" "}
                    Reference bodies support mesh export only.
                  </small>
                </>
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
                  {!people.length && (
                    <Button
                      size="sm"
                      isDisabled={busy || !garments.length}
                      onPress={() => run({ type: "garments", paths: garments })}
                    >
                      Add to wardrobe ({garments.length})
                    </Button>
                  )}
                </div>
              )}
              <div className="results">
                {results.map((a) => {
                  const Icon = groups[tab].icon;
                  return (
                    <div className="row asset" key={a.path}>
                      {a.kind === "MetaHumanCharacter" && inventory.native ? (
                        <Checkbox
                          aria-label={a.name}
                          isDisabled={busy}
                          isSelected={people.includes(a.path)}
                          onChange={(v) =>
                            selectPeople(
                              v
                                ? [...people, a.path]
                                : people.filter((p) => p !== a.path),
                            )
                          }
                        >
                          <Checkbox.Control>
                            <Checkbox.Indicator />
                          </Checkbox.Control>
                        </Checkbox>
                      ) : [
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
                      {a.kind === "SkeletalMesh" && !people.length && (
                        <Button
                          size="sm"
                          isDisabled={busy || garments.includes(a.path)}
                          variant="secondary"
                          onPress={() => batch([a.path], garments, reference)}
                        >
                          Use body
                        </Button>
                      )}
                      {a.kind === "MetaHumanCharacter" &&
                        inventory.native &&
                        !people.length && (
                          <Button
                            size="sm"
                            variant="secondary"
                            isDisabled={busy}
                            onPress={() => batch([a.path], garments)}
                          >
                            {garments.length
                              ? `Import + ${garments.length}`
                              : "Import"}
                          </Button>
                        )}
                      {a.kind === "AnimSequence" && (
                        <Button
                          size="sm"
                          variant="secondary"
                          isDisabled={busy}
                          onPress={() => {
                            pickClip(a.path);
                            select(
                              foundPeople.length && inventory.native ? 0 : 2,
                            );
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
