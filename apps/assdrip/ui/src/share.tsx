import { AssetPreview } from "./asset-checkbox";
import { Button, Checkbox, Input } from "@assdrip/ui";
import { useEffect, useState, type ReactNode } from "react";
import {
  Users,
  Shirt,
  FolderOpen,
  FolderSearch,
  FolderOutput,
  Info,
  Search,
  X,
  TriangleAlert,
  Layers3,
  ChevronDown,
} from "lucide-react";
import { pick, type Action, type Asset, type Inventory } from "./api";
import { Dialog, Tool } from "./controls";
import { countLabel } from "./selection";
import { SummaryRow } from "./wardrobe-dialogs";
import { ExportActions } from "./export-dialogs";
import { basename } from "./project-dialogs";
import "./share.css";

type Common = {
  busy: boolean;
  run: (a: Action) => void;
  status: ReactNode;
  back: () => void;
};
type Selection = {
  assets: Asset[];
  checked: string[];
  choose: (paths: string[]) => void;
  busy: boolean;
  query: string;
  filter: (s: string) => void;
  characters?: boolean;
  compact?: boolean;
};
function Picker({
  assets,
  checked,
  choose,
  busy,
  query,
  filter,
  characters,
  compact,
}: Selection) {
  const term = query.trim().toLowerCase();
  const found = assets.filter((a) => a.path.toLowerCase().includes(term));
  const title = characters ? "Filter characters" : "Filter Wardrobe Items";
  const names = new Set<string>(),
    duplicates = new Set<string>();
  for (const a of assets) {
    if (names.has(a.name)) duplicates.add(a.name);
    names.add(a.name);
  }
  return (
    <>
      {!compact && (
        <>
          <Input
            aria-label={title}
            placeholder={title}
            value={query}
            onChange={filter}
            startContent={<Search />}
            endContent={
              query ? (
                <Tool label="Reset search" onPress={() => filter("")}>
                  <X />
                </Tool>
              ) : undefined
            }
          />
          <div className="row equal shareSelection">
            <Button
              size="sm"
              isDisabled={busy || !found.length}
              variant="secondary"
              onPress={() =>
                choose([...new Set([...checked, ...found.map((a) => a.path)])])
              }
            >
              {term ? "Select results" : "Select all"}
            </Button>
            <Button
              size="sm"
              isDisabled={busy || !checked.length}
              variant="secondary"
              onPress={() => choose([])}
            >
              Clear selection
            </Button>
          </div>
        </>
      )}
      <div className="shareRows">
        {found.map((a) => (
          <Checkbox
            key={a.path}
            className="captureRow"
            isDisabled={busy}
            isSelected={checked.includes(a.path)}
            onChange={(v) =>
              choose(
                v
                  ? [...checked, a.path]
                  : checked.filter((id) => id !== a.path),
              )
            }
          >
            <span className="row grow" title={a.path}>
              <AssetPreview asset={a} />
              <span className="grow">
                <strong>{a.name}</strong>
                <small>
                  {term || compact || duplicates.has(a.name)
                    ? a.path
                        .replace(/^\/Game\//, "")
                        .split("/")
                        .slice(0, -1)
                        .join(" / ") || a.path
                    : characters
                      ? "MetaHumanCharacter"
                      : "Native Wardrobe Item"}
                </small>
              </span>
            </span>
          </Checkbox>
        ))}
        {!found.length && <p>No matches</p>}
      </div>
    </>
  );
}
export function Share({
  inventory,
  name,
  back,
  busy,
  run,
  status,
  conflict,
  dismiss,
}: Common & {
  inventory: Inventory;
  name: string;
  conflict?: string;
  dismiss: () => void;
}) {
  const [people, select] = useState<string[]>([]),
    [next, proceed] = useState(false),
    [query, filter] = useState("");
  const [localOnly, switchLocal] = useState(!inventory.other);
  useEffect(() => switchLocal(!inventory.other), [inventory.other]);
  const source = localOnly ? undefined : inventory.other;
  const local = inventory.assets.filter(
    (a) => a.kind === "MetaHumanWardrobeItem",
  );
  const chooseProject = async () => {
    const path = await pick("project");
    if (path) {
      dismiss();
      run({ type: "browseWardrobe", path });
    }
  };
  if (!next)
    return (
      <Dialog
        title="Who should get the wardrobe?"
        icon={<Users />}
        close={back}
      >
        {status}
        <p className={query ? "shareFilter" : "sharePeople"}>
          {"Share wardrobe  ·  1 of 2    /    "}
          {query ? people.length + " selected" : name}
        </p>
        <Picker
          assets={inventory.assets.filter(
            (a) => a.kind === "MetaHumanCharacter",
          )}
          checked={people}
          choose={select}
          busy={busy}
          characters
          query={query}
          filter={filter}
        />
        {!query && (
          <div className="infoBox">
            <Info />
            Existing items will be assigned to copies of these characters.
          </div>
        )}
        <ExportActions
          backLabel="Cancel"
          back={back}
          label="Choose wardrobe"
          disabled={busy || !people.length}
          submit={() => proceed(true)}
        />
      </Dialog>
    );
  return (
    <Items
      key={source?.file || "this"}
      busy={busy}
      run={run}
      status={status}
      back={() => proceed(false)}
      people={people}
      assets={source?.assets ?? local}
      name={source ? basename(source.file) : name}
      external={!!source}
      conflict={conflict}
      dismiss={dismiss}
      chooseProject={chooseProject}
      toggle={inventory.other ? () => switchLocal(!localOnly) : undefined}
    />
  );
}
function Items({
  conflict,
  dismiss,
  assets,
  name,
  external,
  toggle,
  people,
  chooseProject,
  busy,
  run,
  status,
  back,
}: Common & {
  assets: Asset[];
  name: string;
  conflict?: string;
  dismiss: () => void;
  external: boolean;
  toggle?(): void;
  people: string[];
  chooseProject: () => void;
}) {
  const [items, set] = useState<string[]>([]),
    [wear, setWear] = useState(""),
    [query, filter] = useState("");
  const compact = external && assets.length <= 3;
  const choose = (v: string[]) => {
    if (!v.includes(wear)) setWear("");
    set(v);
  };
  const save = async () => {
    const folder = await pick("export");
    if (folder)
      run({
        type: "share",
        characters: people,
        items,
        external,
        active: wear ? items.indexOf(wear) : null,
        folder,
      });
  };
  if (conflict)
    return (
      <Dialog
        title="Project paths conflict"
        icon={<TriangleAlert />}
        close={dismiss}
      >
        <p>
          Two different assets have the same package path. The transfer stopped
          before creating the new project.
        </p>
        <div className="shareConflict">
          <strong>{basename(conflict)}</strong>
          <small>{conflict}</small>
        </div>
        <div className="infoBox shareError">
          <TriangleAlert />
          Select another source project or resolve the package names in Unreal.
        </div>
        <ExportActions
          backLabel="Cancel"
          back={dismiss}
          label="Choose another project"
          submit={chooseProject}
          disabled={busy}
        />
      </Dialog>
    );
  if (!assets.length)
    return (
      <Dialog
        title="No native Wardrobe Items"
        icon={<FolderSearch />}
        close={back}
      >
        {status}
        <p>
          This project contains no outfits to share. Select an exported
          Wardrobe.uproject or another project containing native items.
        </p>
        <SummaryRow
          icon={<Users />}
          label="Recipients"
          value={people.length + " selected"}
        />
        <ExportActions
          back={back}
          disabled={busy}
          label="Choose another project"
          submit={chooseProject}
        />
      </Dialog>
    );
  return (
    <Dialog
      title={"Wardrobe for " + countLabel(people.length, "character")}
      icon={external ? <FolderOutput /> : <Shirt />}
      close={back}
    >
      {status}
      <div
        className={"row between " + (compact ? "shareExternal" : "shareItems")}
      >
        <p title={name}>
          {"Share wardrobe  ·  2 of 2    /    "}
          {name}
        </p>
        {toggle && (
          <div className="row">
            {compact && (
              <Tool
                label="Choose another project"
                onPress={chooseProject}
                disabled={busy}
              >
                <FolderOpen />
              </Tool>
            )}
            <Button
              size="sm"
              isDisabled={busy}
              variant="ghost"
              onPress={toggle}
            >
              {external ? "Use local items" : "Use last selection"}
            </Button>
          </div>
        )}
      </div>
      {!compact && (
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy}
          onPress={chooseProject}
        >
          <FolderOpen />
          Choose another project
        </Button>
      )}
      <Picker
        assets={assets}
        checked={items}
        choose={choose}
        query={query}
        filter={filter}
        busy={busy}
        compact={compact}
      />
      <h3 className="projectField">Outfit worn on open</h3>
      <label className="poseMethod shareWear">
        <Layers3 />
        <select
          aria-label="Outfit worn on open"
          value={wear}
          onChange={(e) => setWear(e.target.value)}
          disabled={busy || !items.length}
        >
          <option value="">Keep current selection</option>
          {items.map((path) => {
            const title = basename(path);
            return (
              <option value={path} key={path}>
                {items.some((i) => i !== path && basename(i) === title)
                  ? path
                  : title}
              </option>
            );
          })}
        </select>
        <ChevronDown />
      </label>
      {compact && (
        <div className="infoBox">
          <Info />
          The original assets and weights are reused. Check the fit on each
          recipient in MetaHuman Creator.
        </div>
      )}
      <ExportActions
        back={back}
        disabled={busy || !items.length}
        label="Save new Unreal project"
        submit={save}
      />
    </Dialog>
  );
}
