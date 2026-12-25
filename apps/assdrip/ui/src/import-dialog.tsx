import { useEffect, useState } from "react";
import { Button, Progress, Spinner } from "@assdrip/ui";
import {
  Check,
  CircleCheck,
  CircleDashed,
  FileBox,
  FileUp,
  FileWarning,
  Grid2x2,
  Images,
  Layers,
  Shirt,
  TriangleAlert,
} from "lucide-react";
import { Dialog } from "./controls";
import { Property, SummaryRow } from "./wardrobe-dialogs";
import { cancel, type Action } from "./api";

export type ImportOffer = {
  path: string;
  detail: string;
  original: boolean;
  geometry: boolean;
  dense: boolean;
  textures: boolean;
  repair: boolean;
};
function fileName(path: string) {
  return path.split(/[\\/]/).at(-1);
}
export function ImportDetail({
  offer,
  close,
  choose,
  run,
}: {
  offer: ImportOffer;
  close: () => void;
  choose: () => void;
  run: (action: Action) => void;
}) {
  const { path, original, geometry, detail, textures, repair } = offer;
  // Keep the original unless the author opts into mesh reduction.
  const [copy, setCopy] = useState(!original);
  const [target, setTarget] = useState(150000);
  const name = fileName(path);
  const count = detail.match(/(\d+) triangles/);
  const exit = (
    <Button variant="secondary" onPress={close}>
      Cancel
    </Button>
  );
  if (offer.dense)
    return (
      <Dialog
        title="Split this mesh before import"
        icon={<FileWarning />}
        close={close}
      >
        <p>
          This mesh is too large to reduce safely. Split the garment into
          smaller parts and import each one separately.
        </p>
        <div className="dialogItem row importLimit">
          <span className="tileIcon">
            <FileBox />
          </span>
          <div className="grow">
            <strong title={name}>{name}</strong>
            <small>{detail.split(".")[0]}</small>
          </div>
        </div>
        <div className="infoBox">
          <TriangleAlert />
          No changes were made to the wardrobe.
        </div>
        <div className="dialogActions importActions">
          {exit}
          <Button
            onPress={() => {
              close();
              choose();
            }}
          >
            Choose another file
          </Button>
        </div>
      </Dialog>
    );
  const choice = (lighter: boolean, label: string, hint: string) => (
    <label className="importOption row">
      <input
        type="radio"
        name="mesh-detail"
        checked={copy === lighter}
        onChange={() => setCopy(lighter)}
      />
      <span className="tileIcon">{lighter ? <Layers /> : <Grid2x2 />}</span>
      <span className="grow">
        <strong>{label}</strong>
        <small>{hint}</small>
      </span>
      {copy === lighter ? <CircleCheck /> : <CircleDashed />}
    </label>
  );
  const targets = (
    <>
      <h3 className="importTarget">Target triangles</h3>
      <div className="segments" role="group" aria-label="Target triangles">
        {[50000, 150000, 250000].map((n) => (
          <Button
            key={n}
            size="sm"
            aria-pressed={target === n}
            variant={target === n ? "secondary" : "ghost"}
            onPress={() => setTarget(n)}
          >
            {n.toLocaleString("en-US")}
          </Button>
        ))}
      </div>
    </>
  );
  return (
    <Dialog
      title={
        original
          ? "Choose import detail"
          : repair
            ? "Prepare a static copy"
            : textures
              ? "Smaller textures required"
              : "Reduce mesh detail"
      }
      icon={original ? <FileUp /> : <Images />}
      close={close}
    >
      {original ? (
        <>
          <p title={detail} className="importFile">
            {name}
            {count &&
              "  ·  " + Number(count[1]).toLocaleString("en-US") + " triangles"}
          </p>
          {choice(false, "Full detail", "Original mesh and supported textures")}
          {choice(
            true,
            "Working copy",
            "Lighter geometry with the original textures",
          )}
          {copy && targets}
          <p>
            {copy
              ? "Open edges are preserved. Complex seams may leave more faces. Reimport to change the resolution."
              : "All triangles are kept. Fitting and export may take longer and need more memory."}
          </p>
        </>
      ) : (
        <>
          <p title={name}>{detail}</p>
          <div className="infoBox caution importTextures">
            <TriangleAlert />
            The changes apply to the working copy. The source stays unchanged.
          </div>
          {geometry ? (
            targets
          ) : repair ? (
            <Property label="Geometry">No simplification</Property>
          ) : (
            <Property label="Geometry">Original geometry</Property>
          )}
          <Property label="Textures">
            {textures ? "Reduced for this copy" : "Original resolution"}
          </Property>
        </>
      )}
      <div className="dialogActions importActions">
        {exit}
        <Button
          onPress={() => {
            close();
            run({
              type: "add",
              path,
              copy,
              quality: copy ? { mode: "copy", target } : { mode: "original" },
            });
          }}
        >
          {copy ? "Import working copy" : "Import full detail"}
        </Button>
      </div>
    </Dialog>
  );
}

export function FitProgress({
  name,
  action,
  stage,
}: {
  name: string;
  action: Action;
  stage: string;
}) {
  const [visible, show] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => show(true), 180);
    return () => clearTimeout(timer);
  }, []);
  const [stopping, stop] = useState(false);
  if (!visible) return null;
  const halt = () => {
    if (stopping) return;
    stop(true);
    void cancel().catch(() => stop(false));
  };
  const gap = typeof action.ease === "number" ? action.ease : undefined;
  const style =
    gap === 3
      ? "Fitted"
      : gap === 8
        ? "Regular"
        : gap === 16
          ? "Relaxed"
          : "Custom";
  const exact =
    (action.pattern as { cut?: string } | undefined)?.cut === "exact";
  return (
    <Dialog title={"Fitting " + name} icon={<Shirt />} close={halt}>
      <p>
        {action.placementOnly
          ? "Checking the selected body areas without transferring weights."
          : "Checking the selected body areas and transferring movement."}
      </p>
      <div className="maskProgress fitProgress" role="status">
        <div className="row between">
          <strong>
            {stopping
              ? "Cancelling fit…"
              : action.placementOnly
                ? "Checking placement"
                : "Applying fit"}
          </strong>
        </div>
        <p>{stage || "Preparing the garment."}</p>
        <Progress aria-label="Fit progress" isIndeterminate />
      </div>
      <Property label="Fabric clearance">
        {exact
          ? "Keep placement"
          : gap === undefined
            ? "Current setting"
            : style + "  ·  " + gap + " mm"}
      </Property>
      <div className="dialogActions importActions">
        <Button isDisabled={stopping} onPress={halt}>
          {stopping ? "Cancelling…" : "Cancel fit"}
        </Button>
      </div>
    </Dialog>
  );
}
export function ImportProgress({
  action,
  body,
  task,
}: {
  action: Action;
  body?: string;
  task: { stage: string; count: number };
}) {
  const [visible, show] = useState(false);
  const [stopping, stop] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => show(true), 180);
    return () => clearTimeout(timer);
  }, []);
  if (!visible) return null;
  const validation = task.stage === "Checking working copy";
  const textures = task.stage === "Preparing textures";
  const measured =
    !!action.copy &&
    (validation || textures || task.stage === "Preparing geometry");
  const loaded = measured && (textures || validation);
  const halt = () => {
    if (!stopping) {
      stop(true);
      void cancel().catch(() => stop(false));
    }
  };
  const progress = measured ? task.count : 0;
  const name = fileName(String(action.path));
  const stage = stopping
    ? "Cancelling import…"
    : measured
      ? validation
        ? "Checking the mesh and materials."
        : textures
          ? "Preparing textures for the working copy."
          : "Processing geometry and preserving open edges."
      : task.stage || "Reading mesh and materials…";
  return (
    <Dialog title="Adding garment" icon={<FileUp />} close={halt}>
      <p>
        {action.copy ? "Preparing a working copy" : "Importing the garment"}
        {body ? " for " + body : ""}.
      </p>
      <div className="maskProgress importProgress" role="status">
        <div className="row between">
          <strong title={name}>{name}</strong>
          {measured && <small>{progress}%</small>}
        </div>
        <p>{stage}</p>
        <Progress
          aria-label="Import progress"
          value={progress}
          isIndeterminate={!measured}
          maxValue={100}
        />
      </div>
      <SummaryRow
        icon={loaded ? <Check /> : <Spinner />}
        label={loaded ? "Geometry loaded" : "Reading geometry"}
        value={loaded ? "Done" : "Working"}
      />
      <SummaryRow
        icon={loaded ? <Spinner /> : <CircleDashed />}
        label={validation ? "Checking working copy" : "Preparing textures"}
        value={loaded ? "Working" : "Queued"}
      />
      <div className="dialogActions importActions">
        <Button isDisabled={stopping} onPress={halt}>
          {stopping ? "Cancelling…" : "Cancel import"}
        </Button>
      </div>
    </Dialog>
  );
}
