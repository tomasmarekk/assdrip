import { countLabel, visibleSelection } from "./selection";
import { AssetCheckbox, AssetPreview } from "./asset-checkbox";
import { Button, Checkbox, Badge, Input } from "@assdrip/ui";
import { useEffect, useState } from "react";
import { PanelAction } from "./panels";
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
  close: () => void;
  source?: Project;
  studio?: string | null;
  inventory?: Inventory;
  busy: boolean;
  run: (a: Action) => void;
  item?: Piece;
};

export function Projects({
  close,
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
  const readResult = async () => {
    const path = await pick("report");
    if (path) run({ type: "report", path });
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
      a.path.toLowerCase().includes(query.trim().toLowerCase()),
  );
  const selection = visibleSelection(
    results,
    tab === 0 ? people : garments,
    [
      ["MetaHumanCharacter"],
      ["MetaHumanWardrobeItem"],
      ["SkeletalMesh", "StaticMesh"],
      [],
    ][tab],
  );
  const groupName = ["characters", "wardrobe items", "meshes"][tab];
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
  if (!source)
    return (
      <div className="stack">
        <p>
          Browse a game project in a temporary copy or create a separate project
          for authoring.
        </p>
        <PanelAction
          icon={<FolderOpen />}
          title="Open Unreal project"
          subtitle="Select a .uproject file"
          onPress={open}
          isDisabled={busy}
        />
        <PanelAction
          icon={<FolderPlus />}
          title="New project"
          subtitle="Create a local authoring project"
          onPress={create}
          isDisabled={busy}
        />
        <PanelAction
          icon={<Shirt />}
          title="Share existing wardrobe"
          subtitle="Open a project first, then choose characters and garments"
          onPress={open}
          isDisabled={busy}
        />
        <PanelAction
          icon={<FileSearch />}
          title="Read a build result"
          subtitle="Open result.json"
          onPress={readResult}
          isDisabled={busy}
        />
        {studio && (
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy}
            onPress={() => run({ type: "reveal", target: "studio" })}
          >
            <FolderOpen /> Show current authoring project in Explorer
          </Button>
        )}
        <div className="dialogActions">
          <Button variant="secondary" onPress={close}>
            Cancel
          </Button>
          <Button onPress={open} isDisabled={busy}>
            Open Unreal project
          </Button>
        </div>
      </div>
    );
  return (
    <div className="projectGrid">
      <div className="stack projectSidebar">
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
        <>
          <div className="stack projectInfo">
            <div className="row between">
              <h3>{meta?.name}</h3>
              <Badge size="sm">UE {meta?.association || "custom"}</Badge>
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
                Importing keeps the game unchanged. For Tools &gt; AssDrip, use
                an authoring project.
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

          {inventory?.shareVersion && foundPeople.length > 0 && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => share(true)}
            >
              <Shirt /> Share existing wardrobe with characters
            </Button>
          )}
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
                  <span>
                    {entry.name} · {countLabel(entry.clips.length, "clip")}
                  </span>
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
          {item && meta?.paired && meta.plugin && meta.enabled !== false && (
            <div className="stack">
              <h3>Build a wardrobe item</h3>
              <Input value={slug} onChange={name} label="Asset name" />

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
              Open the highlighted .uproject file in Unreal Editor for Tools
              &gt; AssDrip. Close that editor before exporting from Studio.
            </p>
          </div>
        )}
        <Button size="sm" variant="ghost" onPress={readResult}>
          Read an Unreal build result
        </Button>
      </div>
      {source && (
        <div className="stack projectBrowser">
          <div className="row between">
            <h3>
              Content{" "}
              {inventory ? " · " + countLabel(inventory.count, "asset") : ""}
            </h3>
            <Button
              size="sm"
              variant="secondary"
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
                    onPress={() => {
                      if (tab !== i) {
                        select(i);
                        filter("");
                      }
                    }}
                  >
                    {g.name}{" "}
                    {assets.filter((a) => g.types.includes(a.kind)).length}
                  </Button>
                ))}
              </div>
              <Input
                aria-label="Filter content"
                value={query}
                onChange={filter}
                placeholder="Search asset names and folders"
              />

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
                    Import project ·{" "}
                    {countLabel(foundPeople.length, "character")} &{" "}
                    {countLabel(items.length, "wardrobe item")}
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
                    Import selected · {countLabel(people.length, "character")} &{" "}
                    {countLabel(garments.length, "garment")}
                  </Button>
                </div>
              )}
              {tab === 2 && (
                <>
                  {inventory.native && (
                    <Checkbox
                      isSelected={preferFbx}
                      onChange={useFbx}
                      isDisabled={busy}
                    >
                      <span>Use the editor’s FBX exporter for the body</span>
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
              {(tab === 1 || tab === 2 || (tab === 0 && inventory.native)) && (
                <div className="row between">
                  <Button
                    size="sm"
                    variant="secondary"
                    isDisabled={busy || !selection.count}
                    onPress={() =>
                      (tab === 0 ? selectPeople : toggle)(selection.toggle())
                    }
                  >
                    {selection.all ? "Clear visible " : "Select visible "}
                    {groupName}
                  </Button>
                  {tab !== 0 && !people.length && (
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
              <div className="results" key={tab}>
                {results.map((a) => {
                  const Icon = groups[tab].icon;
                  const person =
                    a.kind === "MetaHumanCharacter" && inventory.native;
                  const selectable =
                    person ||
                    [
                      "MetaHumanWardrobeItem",
                      "ChaosClothAsset",
                      "ChaosOutfitAsset",
                      "StaticMesh",
                      "SkeletalMesh",
                    ].includes(a.kind);
                  const selected = person ? people : garments;
                  const change = person ? selectPeople : toggle;
                  return (
                    <div className="row asset" key={a.path}>
                      {selectable ? (
                        <AssetCheckbox
                          asset={a}
                          name={a.name}
                          detail={person ? a.path : a.kind + " · " + a.path}
                          disabled={busy}
                          selected={selected.includes(a.path)}
                          onChange={(on) =>
                            change(
                              on
                                ? [...selected, a.path]
                                : selected.filter((p) => p !== a.path),
                            )
                          }
                        />
                      ) : (
                        <>
                          {a.kind === "AnimSequence" ? (
                            <Icon />
                          ) : (
                            <AssetPreview asset={a} />
                          )}
                          <div>
                            <strong>{a.name}</strong>
                            <small>
                              {a.kind} · {a.path}
                            </small>
                          </div>
                        </>
                      )}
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
        </div>
      )}
    </div>
  );
}
