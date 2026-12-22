import type { ReactNode } from "react";
import { Button, Progress } from "@assdrip/ui";
import { useState } from "react";
import {
  Box,
  Check,
  FileCheck2,
  PackageCheck,
  Clock,
  UserRound,
  FolderOpen,
  Info,
  TriangleAlert,
  Plus,
  Ruler,
  Folder,
  Shirt,
  Layers3,
  CircleDashed,
  CircleCheck,
  FileBox,
  Palette,
} from "lucide-react";
import { Dialog } from "./controls";
import { cancel, pick, type Piece, type Action, type Session } from "./api";
import type { Collection } from "./publish";
import { SummaryRow } from "./wardrobe-dialogs";
import { countLabel } from "./selection";
import { LayerThumb } from "./layers";
import type { Viewport } from "./viewport";

export function ExportActions({
  label,
  submit,
  back,
  disabled,
  backLabel = "Back",
}: {
  label: string;
  submit: () => void;
  back: () => void;
  disabled: boolean;
  backLabel?: string;
}) {
  return (
    <div className="dialogActions">
      <Button variant="secondary" onPress={back}>
        {backLabel}
      </Button>
      <Button isDisabled={disabled} onPress={submit}>
        {label}
      </Button>
    </div>
  );
}
export function FileRow({
  item,
  view,
  title,
  detail,
  icon,
  children,
}: {
  item?: Piece;
  view?: Viewport;
  title: string;
  detail: string;
  icon?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="row exportRow">
      <span className="tileIcon">
        {icon ??
          (item ? (
            <LayerThumb piece={item} view={view} ready />
          ) : (
            <UserRound />
          ))}
      </span>
      <div className="grow">
        <strong title={title}>{title}</strong>
        <small title={detail}>{detail}</small>
      </div>
      {children}
    </div>
  );
}
type Actions = { back: () => void; busy: boolean; status: ReactNode };
export function ExportResult({
  back,
  busy,
  status,
  result,
  run,
}: Actions & { result: Collection; run: (a: Action) => void }) {
  const reveal = () => run({ type: "reveal", target: "export" });
  if (result.status === "skeletal")
    return (
      <Dialog title="Skeletal meshes saved" icon={<FileCheck2 />} close={back}>
        {status}
        <p>Import the garments with the matching body skeleton and pose.</p>
        <details className="exportDetails">
          <summary>
            <SummaryRow
              icon={<FileBox />}
              label="Garment meshes"
              value={
                result.meshes.length +
                (result.meshes.length === 1 ? " mesh" : " meshes")
              }
            />
          </summary>
          <small>
            {result.folder} · {result.bones} bones
          </small>
          {result.meshes.map((m) => (
            <small key={m.file}>
              {m.name} · {m.file}
            </small>
          ))}
        </details>
        <SummaryRow
          icon={<Palette />}
          label="Material settings"
          value="meshes.json"
        />
        <div className="infoBox">
          <Info />
          Check the textures and skinning after import.
        </div>
        <ExportActions
          label="Show files in Explorer"
          submit={reveal}
          disabled={busy}
          backLabel="Done"
          back={back}
        />
      </Dialog>
    );
  return (
    <Dialog
      title="Ready for review in Unreal Editor"
      icon={<PackageCheck />}
      close={back}
    >
      {status}
      <p className="nativeResult">
        Open Wardrobe.uproject and inspect the character in MetaHuman Creator.
      </p>
      <details className="exportDetails">
        <summary>
          <FileRow
            title="Wardrobe.uproject"
            detail={
              countLabel(result.characters.length, "character") +
              "  ·  " +
              countLabel(result.wardrobe.length, "Wardrobe Item") +
              (result.status === "staged"
                ? "  ·  " + countLabel(result.sizes, "fitted size")
                : "  ·  UE " + result.engine)
            }
            icon={<Box />}
          >
            <FolderOpen />
          </FileRow>
        </summary>
        <small>{result.project}</small>
        {[...result.characters, ...result.wardrobe].map((path) => (
          <small key={path}>{path}</small>
        ))}
        <p>
          Use Migrate in the Content Browser to move the assets with their
          dependencies to a project on the same engine build.
        </p>
      </details>
      {result.status === "staged" && result.editable && (
        <details className="exportDetails">
          <summary>
            <FileRow
              title="Editable copy included"
              detail="Editable / wardrobe.adwardrobe"
              icon={<Folder />}
            >
              <FolderOpen />
            </FileRow>
          </summary>
          <p>
            Share the whole project folder. Open the editable wardrobe in
            AssDrip and use Export to connect to the included project.
            Additional sizes are in Editable.
          </p>
        </details>
      )}
      {result.status === "staged" && !!result.converted?.length && (
        <p>Exported as opaque fabric · {result.converted.join(", ")}</p>
      )}
      <div className="infoBox">
        <Info />
        Keep cloth, mesh, material and character dependencies together. Test
        movement and resizing in Unreal.
      </div>
      <ExportActions
        label="Show project in Explorer"
        submit={reveal}
        disabled={busy}
        backLabel="Done"
        back={back}
      />
    </Dialog>
  );
}

export function ExportProgress({
  close,
  task,
  count,
  editable,
}: {
  close: () => void;
  task: { stage: string; count: number };
  count: number;
  editable: boolean;
}) {
  const preparing = task.stage === "Preparing Wardrobe Items";
  const copying = task.stage === "Copying project files";
  const stop = () => void cancel();
  return (
    <Dialog title="Creating Unreal project" icon={<Box />} close={close}>
      <p>Studio is building native packages in a new folder.</p>
      <div className="exportProgress" role="status">
        <div className="row between">
          <h3>
            {preparing
              ? "Wardrobe Items"
              : copying
                ? "Project files"
                : "Unreal Engine"}
          </h3>
          <small>
            {preparing
              ? task.count + " of " + count
              : copying
                ? task.count + " copied"
                : "Working"}
          </small>
        </div>
        <small>
          {preparing
            ? "Preparing garment meshes and cloth assets."
            : task.stage || "Checking the character and saved sizes."}
        </small>
        <Progress
          aria-label="Export progress"
          isIndeterminate={!preparing}
          maxValue={Math.max(1, count)}
          value={preparing ? task.count : undefined}
        />
      </div>
      <SummaryRow
        icon={copying ? <Check /> : <Clock />}
        label="Characters"
        value={copying ? "Built" : "Pending"}
      />
      <SummaryRow
        icon={<Clock />}
        label="Editable files"
        value={!editable ? "Excluded" : copying ? "In progress" : "Waiting"}
      />
      <div className="dialogActions">
        <Button onPress={stop}>Cancel export</Button>
      </div>
    </Dialog>
  );
}

export function SavedSizes({
  back,
  busy,
  status,
  files,
  save,
  name,
  problem,
}: Actions & {
  files: string[];
  save: (files: string[]) => void;
  name: string;
  problem?: { index: number; message: string };
}) {
  const [chosen, set] = useState(files);
  const [warning, warn] = useState(problem);
  const [error, fail] = useState("");
  const number = (i: number) => "Size " + String(i + 2).padStart(2, "0");
  const remove = (i: number) => {
    set(chosen.filter((_, k) => k !== i));
    warn(undefined);
    fail("");
  };
  async function add(i = chosen.length) {
    const path = await pick("size");
    if (!path) return;
    if (
      chosen.some((p, k) => p.toLowerCase() === path.toLowerCase() && k !== i)
    ) {
      fail("This saved size is already included.");
      return;
    }
    if (warning && path === chosen[i]) return;
    const next = [...chosen];
    next[i] = path;
    set(next);
    warn(undefined);
    fail("");
  }
  const row = (path: string, i: number) => {
    const parts = path.split(/[\\/]/);
    return (
      <FileRow
        key={path}
        title={number(i) + "  ·  " + (parts.at(-2) || parts.at(-1))}
        detail={path}
      >
        <Button
          size="sm"
          isDisabled={busy}
          variant="ghost"
          onPress={() => remove(i)}
        >
          Remove
        </Button>
      </FileRow>
    );
  };
  if (warning)
    return (
      <Dialog
        title={number(warning.index) + " needs attention"}
        icon={<TriangleAlert />}
        close={back}
      >
        <p>{warning.message}</p>
        {row(chosen[warning.index], warning.index)}
        <div className="infoBox caution">
          <TriangleAlert />
          {/movement|fabric/i.test(warning.message)
            ? "Use the same movement map on every size. Keep an anchored edge on each moving section."
            : "Check the source garments, layer names, material edits and character for this size."}
        </div>
        {error && <p role="alert">{error}</p>}
        <Button
          size="sm"
          variant="secondary"
          onPress={() => void add(warning.index)}
        >
          <FolderOpen />
          Replace saved size
        </Button>
        <ExportActions
          back={() => warn(undefined)}
          disabled
          label="Continue"
          submit={() => {}}
        />
      </Dialog>
    );
  return (
    <Dialog title="Saved sizes" icon={<Ruler />} close={back}>
      {status}
      <p className="savedSizes">
        One size can fit several bodies. Add fitted wardrobes to improve the
        result for specific shapes.
      </p>
      <FileRow title="Size 01  ·  Current" detail={name}>
        <Check />
      </FileRow>
      {chosen.map(row)}
      {error && <p role="alert">{error}</p>}
      <Button
        size="sm"
        variant="secondary"
        isDisabled={busy || chosen.length >= 7}
        onPress={() => void add()}
      >
        <Plus />
        Add saved size
      </Button>
      <div className="infoBox">
        <Info />
        Use the same original garments and matching material edits for every
        size.
      </div>
      <ExportActions
        label={"Use " + countLabel(chosen.length + 1, "size")}
        submit={() => save(chosen)}
        disabled={busy}
        back={back}
      />
    </Dialog>
  );
}
export function OutfitChoice({
  pieces,
  view,
  active,
  layers,
  visible,
  outfits,
  save,
  back,
}: {
  pieces: Piece[];
  active: string;
  layers: Piece[];
  visible: Piece[];
  outfits: Session["outfits"];
  save: (s: string) => void;
  back: () => void;
  view?: Viewport;
}) {
  const [picked, choose] = useState(active);
  const options = [
    {
      id: "none",
      name: "Keep current selection",
      detail: "Existing outfit slot",
      icon: <Shirt />,
    },
    ...(visible.length > 1
      ? [
          {
            id: "combined",
            name: "Visible layers together",
            detail:
              countLabel(visible.length, "garment") + " in one combination",
            icon: <Layers3 />,
          },
        ]
      : []),
    ...outfits.map((o) => ({
      id: "outfit:" + o.name,
      name: o.name,
      detail: "Saved outfit",
      icon: pieces[o.layers[0]] ? (
        <LayerThumb piece={pieces[o.layers[0]]} view={view} ready />
      ) : (
        <Layers3 />
      ),
    })),
  ];
  return (
    <Dialog title="Outfit worn on open" icon={<Layers3 />} close={back}>
      <p>Choose which outfit the character wears when the project opens.</p>
      <div className="exportChoices">
        {options.map((o) => (
          <Button
            size="sm"
            variant="ghost"
            aria-pressed={picked === o.id}
            key={o.id}
            className="exportOption"
            onPress={() => choose(o.id)}
          >
            <FileRow title={o.name} detail={o.detail} icon={o.icon}>
              {picked === o.id ? <CircleCheck /> : <CircleDashed />}
            </FileRow>
          </Button>
        ))}

        <select
          aria-label="Wear one garment"
          value={layers.some((l) => l.id === picked) ? picked : ""}
          onChange={(e) => choose(e.target.value)}
        >
          <option value="" disabled>
            One garment…
          </option>
          {layers.map((l) => (
            <option key={l.id} value={l.id}>
              {l.name}
            </option>
          ))}
        </select>
      </div>
      <div className="infoBox">
        <Info />
        The individual items remain available. Only one Wardrobe Item is active
        in the Outfits slot.
      </div>
      <ExportActions
        label="Use combination"
        submit={() => save(picked)}
        back={back}
        disabled={false}
      />
    </Dialog>
  );
}
