import {
  NewProject,
  Reader,
  Author,
  Captures,
  basename,
} from "./project-dialogs";
import { Dialog, Tool } from "./controls";
import type { ReactNode } from "react";
import "./projects.css";
import { countLabel, visibleSelection } from "./selection";
import { AssetCheckbox, AssetPreview } from "./asset-checkbox";
import { Button, Checkbox, Badge, Input, Spinner } from "@assdrip/ui";
import { useEffect, useState } from "react";
import { PanelAction } from "./panels";
import { Share } from "./share";
import {
  FolderOpen,
  X,
  Box,
  RefreshCw,
  Settings2,
  Info,
  Share2,
  FileCheck2,
  Activity,
  Search,
  Download,
  Plus,
  Layers3,
  Shirt,
  UserRound,
  FolderPlus,
  FileSearch,
  Clapperboard,
} from "lucide-react";
import {
  cancel,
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
  error: string;
  dismiss: () => void;
  close: () => void;
  source?: Project;
  studio?: string | null;
  inventory?: Inventory;
  busy: boolean;
  reading: boolean;
  status: ReactNode;
  run: (a: Action) => void;
  item?: Piece;
};

export function Projects({
  error,
  dismiss,
  close,
  source,
  studio,
  inventory,
  run,
  busy,
  reading,
  status,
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
  const open = async () => {
    const path = await pick("project");
    if (path) run({ type: "inspect", path });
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
      (a.name + " " + a.path)
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
  );
  const selection = visibleSelection(
    results,
    tab === 0 ? people : garments,
    [
      ["MetaHumanCharacter"],
      ["MetaHumanWardrobeItem", "ChaosClothAsset", "ChaosOutfitAsset"],
      ["SkeletalMesh", "StaticMesh"],
      [],
    ][tab],
  );
  const groupName = ["characters", "wardrobe", "meshes", "motion"][tab];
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
  const [dialog, openDialog] = useState<
    "new" | "engine" | "captures" | "author"
  >();
  const back = () => openDialog(undefined);
  const index = async (change = false) => {
    const installation =
      (!change && source?.installation) || (await pick("engine"));
    if (installation) {
      back();
      run({ type: "index", installation });
    }
  };
  if (dialog === "new")
    return (
      <NewProject
        source={source}
        close={back}
        status={status}
        busy={busy}
        run={run}
      />
    );
  if (!source)
    return (
      <Dialog icon={<Box />} title="Unreal Engine" close={close}>
        {status}
        <div className="stack">
          <p>
            Browse a game project in a temporary copy or create a separate
            project for authoring.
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
            onPress={() => openDialog("new")}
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
      </Dialog>
    );
  if (dialog === "engine")
    return (
      <Reader
        source={source}
        editor={editor}
        close={back}
        status={status}
        busy={busy}
        choose={() => void index(true)}
        fbx={() => {
          useFbx(true);
          select(2);
          filter("");
          back();
        }}
      />
    );
  if (dialog === "captures")
    return (
      <Captures
        source={source}
        close={back}
        status={status}
        busy={busy}
        run={run}
      />
    );
  if (dialog === "author" && item)
    return (
      <Author
        source={source}
        item={item}
        close={back}
        status={status}
        busy={busy}
        run={run}
      />
    );
  if (sharing && inventory?.shareVersion && meta)
    return (
      <Share
        name={meta.name}
        inventory={inventory}
        busy={busy}
        status={status}
        run={run}
        conflict={
          /Different packages share the same path (.+?)\. Rename one/.exec(
            error,
          )?.[1]
        }
        dismiss={dismiss}
        back={() => share(false)}
      />
    );
  const clear = () => {
    selectPeople([]);
    toggle([]);
    pickClip(null);
  };
  const canShare = !!inventory?.shareVersion && foundPeople.length > 0;
  const singleMotion = tab === 3;
  const selectedClip = singleMotion && results.some((a) => a.path === motion);
  const summary = [
    people.length && countLabel(people.length, "character"),
    garments.length && countLabel(garments.length, "garment"),
    motion && motion.split("/").at(-1),
  ]
    .filter(Boolean)
    .join("  ·  ");
  const selecting = people.length || garments.length;
  const importing = () =>
    people.length
      ? batch(people, garments)
      : run({ type: "garments", paths: garments });
  const project = source.project;
  const connected = project.plugin && project.enabled !== false;
  return (
    <Dialog title="Unreal Engine" icon={<Box />} close={close}>
      {!reading && status}
      <div className="projectGrid">
        <div className="projectHeading">
          {inventory && (
            <Badge size="sm">
              {inventory.count.toLocaleString("en-US")} assets
            </Badge>
          )}
          <Button
            size="sm"
            isDisabled={busy}
            variant="secondary"
            onPress={() => void index()}
          >
            <RefreshCw />
            {inventory
              ? "Refresh"
              : source.installation
                ? "Scan content"
                : "Select engine & scan"}
          </Button>
        </div>
        <div className="stack projectSidebar">
          <Button size="sm" isDisabled={busy} onPress={open}>
            <FolderOpen />
            Open Unreal project
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy}
            onPress={() => openDialog("new")}
          >
            <FolderPlus />
            New project
          </Button>
          <hr />
          <div className="row between projectName">
            <h3 title={project.name}>{project.name}</h3>
            <small>UE {project.association || "custom"}</small>
          </div>
          <small title={source.file}>{basename(source.file)}</small>
          <div className="row between reader">
            <span>Reader</span>
            <span className={inventory?.native ? "success" : ""}>
              {editor || "Not scanned"}
              {inventory?.native ? "  ·  Creator enabled" : ""}
            </span>
          </div>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy}
            onPress={() =>
              editor && editor !== project.association
                ? openDialog("engine")
                : void index(true)
            }
          >
            <Settings2 />
            Change editor
          </Button>
          {editor && editor !== project.association && (
            <small>
              Reading a copy in UE {editor}. To keep the project version, choose
              the matching editor.
            </small>
          )}
          {connected ? (
            <>
              <div className="infoBox">
                <Info />
                Open the project in its matching editor and choose Tools ›
                AssDrip.
              </div>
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
            <div className="infoBox readOnly">
              <Info />
              <div>
                <strong>Read-only project</strong>
                <span>
                  Studio reads a temporary copy. Your game and Content folder
                  stay unchanged.
                </span>
              </div>
            </div>
          )}
          {project.enabled === false && (
            <small>AssDripEditor is disabled.</small>
          )}
          {project.wardrobe === false && (
            <small>
              Native Wardrobe Items require UE 5.6 or newer. Choose a skeletal
              body under Meshes for mesh export.
            </small>
          )}
          {source.notes.map((n) => (
            <small key={n}>{n}</small>
          ))}
          {source.captures.length > 0 && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => openDialog("captures")}
            >
              Captured bodies
            </Button>
          )}
          {item && project.paired && connected && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => openDialog("author")}
            >
              Build a wardrobe item
            </Button>
          )}
          {studio && studio !== source.file && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => run({ type: "reveal", target: "studio" })}
            >
              <FolderOpen />
              Show authoring project
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            className="projectLink"
            isDisabled={busy || !canShare}
            onPress={() => share(true)}
          >
            <Share2 />
            Share existing wardrobe
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="projectLink"
            isDisabled={busy}
            onPress={readResult}
          >
            <FileCheck2 />
            Read a build result
          </Button>
        </div>
        <div className="stack projectBrowser">
          <div className="fitEase" role="group" aria-label="Asset type">
            {groups.map((g, i) => (
              <Button
                size="sm"
                key={g.name}
                variant="ghost"
                aria-pressed={tab === i}
                isDisabled={busy}
                onPress={() => {
                  if (tab !== i) {
                    select(i);
                    filter("");
                  }
                }}
              >
                {g.name}
                <span>
                  {assets.filter((a) => g.types.includes(a.kind)).length}
                </span>
              </Button>
            ))}
          </div>
          <Input
            aria-label="Filter content"
            value={query}
            onChange={filter}
            placeholder="Search asset names and folders"
            startContent={<Search />}
            endContent={
              query ? (
                <Tool label="Reset search" onPress={() => filter("")}>
                  <X />
                </Tool>
              ) : undefined
            }
          />
          {reading || !inventory || !results.length ? (
            <div className="emptyAssets" role="status">
              <span className="tileIcon">
                {reading ? <Spinner /> : <Search />}
              </span>
              <h3>
                {reading
                  ? "Reading project content"
                  : inventory
                    ? "No matching assets"
                    : "Scan project content"}
              </h3>
              <p>
                {reading
                  ? "Building a temporary index of project assets."
                  : inventory
                    ? "Try another name or clear the search."
                    : "Choose a matching editor and scan a copy of the project."}
              </p>
              {query && !reading && (
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => filter("")}
                >
                  <X />
                  Clear search
                </Button>
              )}
            </div>
          ) : (
            <>
              <div className="row between selectAssets">
                <Checkbox
                  isSelected={singleMotion ? selectedClip : selection.all}
                  isDisabled={
                    busy ||
                    (singleMotion
                      ? results.length !== 1
                      : !selection.count || (tab === 0 && !inventory.native))
                  }
                  onChange={() =>
                    singleMotion
                      ? pickClip(selectedClip ? null : results[0].path)
                      : (tab === 0 ? selectPeople : toggle)(selection.toggle())
                  }
                >
                  <span
                    title={
                      singleMotion
                        ? "Choose one clip for the import. Filter to a single result to select it here."
                        : undefined
                    }
                  >
                    Select visible {groupName}
                  </span>
                </Checkbox>
                <Button
                  size="sm"
                  variant="ghost"
                  onPress={clear}
                  isDisabled={busy}
                >
                  Clear selection
                </Button>
              </div>
              {tab === 0 && !inventory.native && (
                <small>
                  Use Meshes for a skeletal reference, or choose the matching UE
                  5.9 build for native MetaHuman Characters.
                </small>
              )}
              {tab === 2 &&
                (inventory.native ? (
                  <Checkbox
                    className="exportReference"
                    isSelected={preferFbx}
                    onChange={useFbx}
                    isDisabled={busy}
                  >
                    <span title="Reference bodies support mesh export only. Choose a clip on the same skeleton under Motion.">
                      Use the editor’s FBX exporter for the body
                    </span>
                  </Checkbox>
                ) : (
                  <small>
                    FBX references support mesh export only. Choose a clip on
                    the same skeleton under Motion.
                  </small>
                ))}
              <div className="results" key={tab + ":" + query}>
                {results.map((a) => {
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
                  const active = singleMotion
                    ? motion === a.path
                    : selected.includes(a.path);
                  const folder = a.path.split("/").filter(Boolean).slice(0, -1);
                  if (
                    folder.length > 1 &&
                    folder[0] === "Game" &&
                    !singleMotion
                  )
                    folder.shift();
                  const detail = [a.kind, folder.join(" / ")]
                    .filter(Boolean)
                    .join("    /    ");
                  return (
                    <div
                      key={a.path}
                      className="row asset"
                      data-selected={active}
                      title={a.path}
                    >
                      {selectable ? (
                        <AssetCheckbox
                          asset={a}
                          name={a.name}
                          detail={detail}
                          disabled={busy}
                          selected={active}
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
                          {singleMotion ? (
                            <span className="tileIcon">
                              <Activity />
                            </span>
                          ) : (
                            <AssetPreview asset={a} />
                          )}
                          <div className="assetDetails grow">
                            <span>{a.name}</span>
                            <small>{detail}</small>
                          </div>
                        </>
                      )}
                      {a.kind === "SkeletalMesh" && (
                        <Button
                          variant={active ? "secondary" : "ghost"}
                          size="sm"
                          isDisabled={busy}
                          onPress={() =>
                            batch(
                              [a.path],
                              garments.filter((g) => g !== a.path),
                              reference,
                            )
                          }
                        >
                          Use body
                        </Button>
                      )}
                      {person && (
                        <Button
                          size="sm"
                          variant={active ? "secondary" : "ghost"}
                          isDisabled={busy}
                          onPress={() => batch([a.path], garments)}
                        >
                          Import
                        </Button>
                      )}
                      {tab === 1 && selectable && (
                        <Button
                          size="sm"
                          variant={active ? "secondary" : "ghost"}
                          isDisabled={busy}
                          onPress={() =>
                            run({ type: "garments", paths: [a.path] })
                          }
                        >
                          Add to wardrobe
                        </Button>
                      )}
                      {singleMotion && (
                        <Button
                          size="sm"
                          variant={active ? "secondary" : "ghost"}
                          isDisabled={busy}
                          aria-pressed={active}
                          onPress={() => {
                            pickClip(active ? null : a.path);
                            if (!active) {
                              select(
                                foundPeople.length && inventory.native ? 0 : 2,
                              );
                              filter("");
                            }
                          }}
                        >
                          Use clip
                        </Button>
                      )}
                    </div>
                  );
                })}
              </div>
            </>
          )}
        </div>
      </div>
      <div className="dialogActions projectActions">
        <small className="grow" title={summary}>
          {reading
            ? "Reading a copy of " + project.name
            : summary
              ? summary + " selected"
              : "No assets selected"}
        </small>
        {reading ? (
          <Button size="sm" variant="secondary" onPress={() => void cancel()}>
            Cancel
          </Button>
        ) : (
          <>
            <Button size="sm" variant="secondary" onPress={close}>
              Cancel
            </Button>
            {inventory?.native && foundPeople.length > 0 && (
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy}
                onPress={() => batch(foundPeople, items)}
                aria-description={
                  countLabel(foundPeople.length, "character") +
                  " and " +
                  countLabel(items.length, "wardrobe item")
                }
              >
                <Download />
                Import project
              </Button>
            )}
            <Button
              size="sm"
              isDisabled={busy || !selecting}
              onPress={importing}
            >
              <Plus />
              {!people.length && garments.length
                ? "Add to wardrobe"
                : "Import selected"}
            </Button>
          </>
        )}
      </div>
    </Dialog>
  );
}
