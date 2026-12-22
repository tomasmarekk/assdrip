import type { ReactNode } from "react";
import { useState } from "react";
import { Button, Checkbox, Input } from "@assdrip/ui";
import {
  Box,
  X,
  FolderPlus,
  Folder,
  FolderOpen,
  Info,
  ChevronDown,
  Plug,
  TriangleAlert,
  FileBox,
  Users,
  UserRound,
  ClipboardCheck,
  Check,
} from "lucide-react";
import { pick, type Action, type Project, type Piece } from "./api";
import { Dialog, Tool } from "./controls";
import { Property } from "./wardrobe-dialogs";
import { LayerThumb } from "./layers";
import type { Viewport } from "./viewport";

type Form = {
  source: Project;
  busy: boolean;
  close: () => void;
  status: ReactNode;
  run: (a: Action) => void;
};
export const basename = (path: string) =>
  path.split(/[\\/]/).filter(Boolean).at(-1) || path;
const briefPath = (path: string) =>
  path.split(/[\\/]/).filter(Boolean).slice(-2).join(" / ");
function Actions({
  close,
  disabled,
  submit,
  children,
}: {
  close: () => void;
  disabled: boolean;
  submit: () => void;
  children: ReactNode;
}) {
  return (
    <div className="dialogActions">
      <Button variant="secondary" onPress={close}>
        Cancel
      </Button>
      <Button isDisabled={disabled} onPress={submit}>
        {children}
      </Button>
    </div>
  );
}
export function NewProject({
  source,
  close,
  busy,
  status,
  run,
}: Omit<Form, "source"> & { source?: Project }) {
  const [name, edit] = useState("WardrobeStudio");
  const [engine, choose] = useState(source?.installation || "");
  const [folder, locate] = useState("");
  const valid = /^[a-zA-Z][a-zA-Z0-9_]{0,31}$/.test(name);
  const submit = () =>
    run({
      type: "createProject",
      installation: engine,
      folder: folder.replace(/[\\/]+$/, "") + "\\" + name,
    });
  return (
    <Dialog title="New Unreal project" icon={<FolderPlus />} close={close}>
      {status}
      <p>Choose a matching engine and an unused folder.</p>
      <h3 className="projectField">Project name</h3>
      <Input
        aria-label="Project name"
        value={name}
        onChange={edit}
        endContent={
          name ? (
            <Tool label="Clear project name" onPress={() => edit("")}>
              <X />
            </Tool>
          ) : undefined
        }
      />
      {!valid && (
        <small>
          Start with a letter. Use up to 32 ASCII letters, numbers or
          underscores.
        </small>
      )}
      <Button
        className="projectPath"
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={async () => {
          const p = await pick("engine");
          if (p) choose(p);
        }}
      >
        <Box />
        <span title={engine}>
          {engine
            ? basename(engine).replace(/^UE_/, "Unreal Engine ")
            : "Choose Unreal Engine"}
        </span>
        <ChevronDown />
      </Button>
      <Button
        className="projectPath"
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={async () => {
          const p = await pick("projectParent");
          if (p) locate(p);
        }}
      >
        <Folder />
        <span title={folder}>
          {folder ? briefPath(folder) : "Choose parent folder"}
        </span>
        <ChevronDown />
      </Button>
      <div className="infoBox">
        <Info />
        This project includes AssDripEditor. Open it in the matching editor to
        access Tools › AssDrip.
      </div>
      <Actions
        close={close}
        disabled={busy || !engine || !folder || !valid}
        submit={submit}
      >
        Create project
      </Actions>
    </Dialog>
  );
}
export function Reader({
  source,
  editor,
  close,
  busy,
  status,
  choose,
  fbx,
}: Omit<Form, "run"> & {
  editor?: string;
  choose: () => void;
  fbx: () => void;
}) {
  return (
    <Dialog title="Change editor" icon={<Plug />} close={close}>
      {status}
      <p>The chosen reader does not match the project build.</p>
      <Property label="Project">
        UE {source.project.association || "custom"}
      </Property>
      <Property label="Current reader">
        <span className="readerWarning">UE {editor}</span>
      </Property>
      <div className="infoBox caution">
        <TriangleAlert />
        Native authoring needs a matching editor. An FBX reference can still be
        used for mesh export.
      </div>
      <Button size="sm" variant="secondary" isDisabled={busy} onPress={fbx}>
        <FileBox />
        Use an FBX reference
      </Button>
      <Actions close={close} disabled={busy} submit={choose}>
        Choose engine
      </Actions>
    </Dialog>
  );
}
export function Captures({ source, close, busy, status, run }: Form) {
  const [checked, check] = useState<number[]>([]);
  return (
    <Dialog title="Captured bodies" icon={<Users />} close={close}>
      {status}
      <p>Choose which bodies to add to your local character library.</p>
      {source.captures.map((entry, i) => (
        <Checkbox
          className="captureRow"
          key={entry.hash}
          isSelected={checked.includes(i)}
          isDisabled={busy}
          onChange={(on) =>
            check(on ? [...checked, i] : checked.filter((n) => n !== i))
          }
        >
          <span className="row grow">
            <span className="tileIcon">
              <UserRound />
            </span>
            <span className="grow">
              <strong>{entry.name}</strong>
              <small>
                Full Body
                {entry.clips.length ? "  ·  " + entry.clips.join(", ") : ""}
              </small>
            </span>
          </span>
        </Checkbox>
      ))}
      <div className="infoBox">
        <Info />
        Imported bodies and their motion clips will be available from My
        characters. Your current outfit stays open.
      </div>
      <Actions
        close={close}
        disabled={busy || !checked.length}
        submit={() => run({ type: "importCaptures", indices: checked })}
      >
        Import selected
      </Actions>
    </Dialog>
  );
}
export function Author({
  source,
  item,
  close,
  busy,
  status,
  run,
}: Form & { item: Piece }) {
  const [slug, name] = useState(
    item.name
      .replace(/^[0-9]+[_ -]+/, "")
      .replace(/[^A-Za-z0-9_]/g, "")
      .slice(0, 40),
  );
  const valid = /^[a-zA-Z][a-zA-Z0-9_]{0,39}$/.test(slug);
  return (
    <Dialog title="Build a wardrobe item" icon={<Box />} close={close}>
      {status}
      <p>Use the character’s authoring project with AssDripEditor enabled.</p>
      <h3 className="projectField">Asset name</h3>
      <Input
        aria-label="Asset name"
        value={slug}
        onChange={name}
        endContent={
          slug ? (
            <Tool label="Clear asset name" onPress={() => name("")}>
              <X />
            </Tool>
          ) : undefined
        }
      />
      {!valid && (
        <small>
          Use up to 40 letters, numbers or underscores. Start with a letter.
        </small>
      )}
      {!item.weighted && (
        <small>Transfer weights before preparing the layer.</small>
      )}
      <Property label="Layer">{item.name}</Property>
      <Property label="Project">{basename(source.file)}</Property>
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy}
        onPress={() => run({ type: "reveal", target: "project" })}
      >
        <FolderOpen />
        Show project in Explorer
      </Button>
      <Actions
        close={close}
        disabled={busy || !item.weighted || !valid}
        submit={() =>
          run({ type: "stage", id: item.id, path: source.file, slug })
        }
      >
        Prepare for Unreal
      </Actions>
    </Dialog>
  );
}
export function AddedGarments({
  pieces,
  close,
  review,
  view,
}: {
  pieces: Piece[];
  close: () => void;
  review: () => void;
  view?: Viewport;
}) {
  return (
    <Dialog title="Added to wardrobe" icon={<ClipboardCheck />} close={close}>
      <p>Review the imported layers and check which ones need weights.</p>
      {pieces.map((item) => (
        <div key={item.id} className="row addedGarment">
          <LayerThumb piece={item} view={view} ready />
          <div className="grow">
            <strong>{item.name}</strong>
            <small>
              {item.weighted ? "Weights preserved" : "Transfer required"}
            </small>
          </div>
          {item.weighted ? <Check /> : <TriangleAlert />}
        </div>
      ))}
      <div className="infoBox caution">
        <TriangleAlert />
        Materials that cannot be read appear neutral. Check them before export.
      </div>
      <div className="dialogActions">
        <Button variant="secondary" onPress={close}>
          Close
        </Button>
        <Button onPress={review}>Review garments</Button>
      </div>
    </Dialog>
  );
}
