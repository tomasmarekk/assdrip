import {
  Button,
  Checkbox,
  Input,
  Label,
  TextField,
  Select,
  ListBox,
} from "@heroui/react";
import { useEffect, useState } from "react";
import { ArrowLeft, ArrowRight, FolderOpen, FolderOutput } from "lucide-react";
import { pick, type Action, type Asset, type Inventory } from "./api";

function Picker({
  assets,
  label,
  checked,
  choose,
  busy,
}: {
  assets: Asset[];
  label: string;
  checked: string[];
  choose: (v: string[]) => void;
  busy: boolean;
}) {
  const [query, search] = useState("");
  const found = assets.filter((a) =>
    a.path.toLowerCase().includes(query.trim().toLowerCase()),
  );
  return (
    <>
      <div className="row between">
        <h3>
          {label} · {checked.length} of {assets.length}
        </h3>
        <div className="row gap">
          <Button
            size="sm"
            variant="tertiary"
            isDisabled={busy || !found.length}
            onPress={() =>
              choose([...new Set([...checked, ...found.map((a) => a.path)])])
            }
          >
            {query ? "Select results" : "Select all"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            isDisabled={busy || !checked.length}
            onPress={() => choose([])}
          >
            Clear
          </Button>
        </div>
      </div>
      <TextField aria-label={"Filter " + label} value={query} onChange={search}>
        <Input placeholder="Search by name or folder" />
      </TextField>
      <div className="results">
        {found.map((a) => (
          <div className="asset" key={a.path}>
            <Checkbox
              isDisabled={busy}
              isSelected={checked.includes(a.path)}
              onChange={(on) =>
                choose(
                  on
                    ? [...checked, a.path]
                    : checked.filter((id) => id !== a.path),
                )
              }
            >
              <Checkbox.Control>
                <Checkbox.Indicator />
              </Checkbox.Control>
              <Checkbox.Content>
                <Label>{a.name}</Label>
                <small>{a.path}</small>
              </Checkbox.Content>
            </Checkbox>
          </div>
        ))}
        {!found.length && <small>No matches</small>}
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
}: {
  inventory: Inventory;
  name: string;
  back: () => void;
  busy: boolean;
  run: (a: Action) => void;
}) {
  const [people, selectPeople] = useState<string[]>([]);
  const [next, proceed] = useState(false);
  const local = inventory.assets.filter(
    (a) => a.kind === "MetaHumanWardrobeItem",
  );
  const [localOnly, switchLocal] = useState(!inventory.other);
  useEffect(() => switchLocal(!inventory.other), [inventory.other]);
  const source = localOnly ? undefined : inventory.other;
  return (
    <div className="stack">
      <div className="row between">
        <Button
          size="sm"
          variant="ghost"
          isDisabled={busy}
          onPress={() => (next ? proceed(false) : back())}
        >
          <ArrowLeft /> {next ? "Characters" : "Project"}
        </Button>
        <small>Share wardrobe · {next ? 2 : 1} of 2</small>
      </div>
      {!next ? (
        <>
          <h3>Who should get the wardrobe?</h3>
          <p>
            Choose MetaHumans from {name}. Add existing items to copies of these
            characters in a new UE {inventory.shareVersion} project. Both source
            projects stay unchanged.
          </p>
          <Picker
            label="Characters"
            assets={inventory.assets.filter(
              (a) => a.kind === "MetaHumanCharacter",
            )}
            checked={people}
            choose={selectPeople}
            busy={busy}
          />
          <Button
            isDisabled={busy || !people.length}
            onPress={() => proceed(true)}
          >
            Choose wardrobe <ArrowRight />
          </Button>
        </>
      ) : (
        <>
          <h3>
            Wardrobe for {people.length}{" "}
            {people.length === 1 ? "character" : "characters"}
          </h3>
          <div className="projectInfo stack">
            <small>{source?.file ?? name}</small>
            <div className="row tabs">
              <Button
                size="sm"
                variant="secondary"
                isDisabled={busy}
                onPress={async () => {
                  const path = await pick("project");
                  if (path) {
                    run({ type: "browseWardrobe", path });
                  }
                }}
              >
                <FolderOpen /> Choose another project
              </Button>
              {inventory.other && (
                <Button
                  size="sm"
                  variant="ghost"
                  isDisabled={busy}
                  onPress={() => switchLocal(!localOnly)}
                >
                  {source ? "Use this project" : "Use last selection"}
                </Button>
              )}
            </div>
            <small>
              Select an exported Wardrobe.uproject or use items already in the
              character project.
            </small>
          </div>
          <Items
            key={source?.file || "this"}
            assets={source?.assets || local}
            external={!!source}
            people={people}
            busy={busy}
            run={run}
          />
        </>
      )}
    </div>
  );
}

function Items({
  assets,
  external,
  people,
  busy,
  run,
}: {
  assets: Asset[];
  external: boolean;
  people: string[];
  busy: boolean;
  run: (a: Action) => void;
}) {
  const [items, choose] = useState<string[]>([]);
  const [wear, setWear] = useState("keep");
  const names = new Map<string, number>();
  for (const asset of assets)
    names.set(asset.name, (names.get(asset.name) ?? 0) + 1);
  const label = (path: string) => {
    const name = path.split("/").at(-1)!;
    return (names.get(name) ?? 0) > 1 ? path : name;
  };
  if (!assets.length)
    return (
      <p>
        No native Wardrobe Items here. Choose a project that contains outfits.
      </p>
    );
  return (
    <>
      <Picker
        label="Wardrobe Items"
        assets={assets}
        checked={items}
        busy={busy}
        choose={(v) => {
          if (!v.includes(wear)) setWear("keep");
          choose(v);
        }}
      />
      <Select
        fullWidth
        value={wear}
        onChange={(v) => setWear(String(v))}
        isDisabled={busy || !items.length}
      >
        <Label>Outfit worn on open</Label>
        <Select.Trigger>
          <Select.Value />
          <Select.Indicator />
        </Select.Trigger>
        <Select.Popover>
          <ListBox>
            <ListBox.Item id="keep" textValue="Keep current selection">
              Keep current selection <ListBox.ItemIndicator />
            </ListBox.Item>
            {items.map((path) => (
              <ListBox.Item id={path} key={path} textValue={label(path)}>
                {label(path)} <ListBox.ItemIndicator />
              </ListBox.Item>
            ))}
          </ListBox>
        </Select.Popover>
      </Select>
      <small>
        Reuses the original assets and weights. Check the fit on each character
        in MetaHuman Creator.
      </small>
      <Button
        isDisabled={busy || !items.length}
        onPress={async () => {
          const folder = await pick("export");
          if (folder)
            run({
              type: "share",
              characters: people,
              items,
              external,
              active: wear === "keep" ? null : items.indexOf(wear),
              folder,
            });
        }}
      >
        <FolderOutput /> Save new Unreal project
      </Button>
    </>
  );
}
