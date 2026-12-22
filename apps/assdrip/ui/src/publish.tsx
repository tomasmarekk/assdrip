import { AssetCheckbox } from "./asset-checkbox";
import { countLabel, exportLayers } from "./selection";
import { Button, Checkbox } from "@assdrip/ui";
import { useState, useEffect, type ReactNode } from "react";
import {
  Shirt,
  Copy,
  Users,
  TriangleAlert,
  Eye,
  ChevronDown,
  Plug,
  Folder,
  Layers3,
  UserRound,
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

import { Dialog } from "./controls";
import { Property } from "./wardrobe-dialogs";
import { basename } from "./project-dialogs";
import {
  FileRow,
  SavedSizes,
  OutfitChoice,
  ExportResult,
  ExportProgress,
  ExportActions,
} from "./export-dialogs";
import type { Viewport } from "./viewport";
import "./export.css";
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
  job,
  task,
  status,
  error,
  dismiss,
  add,
  copy,
  view,
  run,
  result,
  create,
}: {
  close: () => void;
  session: Session;
  options?: Options;
  job: string;
  task: { stage: string; count: number };
  status: ReactNode;
  error: string;
  dismiss: () => void;
  add: () => void;
  copy: () => void;
  view?: Viewport;
  run: (a: Action) => Promise<boolean | undefined>;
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
  const [step, go] = useState<
    "settings" | "sizes" | "outfit" | "peers" | "weights" | "opacity"
  >("settings");
  const [project, link] = useState("");
  const [problem, setProblem] = useState<{ index: number; message: string }>();
  const [sending, send] = useState(false);
  const busy = !!job;
  const native = format === "native";
  const settings = () => {
    go("settings");
    setProblem(undefined);
  };
  const reset = () => {
    settings();
    chooseFormat(true);
  };
  useEffect(() => {
    if (!sending || busy) return;
    send(false);
    const match = /^(?:Error: )?Size (\d+)(?: · | )(.+)/.exec(error);
    if (match && sizes[Number(match[1]) - 2]) {
      setProblem({ index: Number(match[1]) - 2, message: match[2] });
      dismiss();
      go("sizes");
    }
  }, [sending, busy, error, sizes, dismiss]);
  const actions = { back: settings, busy, status };
  if (result)
    return <ExportResult {...actions} back={close} result={result} run={run} />;
  if (job === "publish")
    return (
      <ExportProgress
        close={close}
        task={task}
        count={layers.length}
        editable={editable}
      />
    );
  if (!layers.length && choosing)
    return (
      <Dialog title="Export wardrobe" icon={<Shirt />} close={close}>
        {status}
        <p>
          Add a garment to export meshes. You can also save an editable copy of
          this character and its motion.
        </p>
        <FileRow
          title={session.profile?.name || session.name}
          detail="0 garments"
        />
        <Button size="sm" isDisabled={busy} variant="secondary" onPress={copy}>
          <Copy />
          Save editable copy
        </Button>
        {session.profile?.project && (
          <Button
            size="sm"
            variant="secondary"
            isDisabled={busy}
            onPress={() => chooseFormat(false)}
          >
            <Box />
            Export character to Unreal
          </Button>
        )}
        <ExportActions
          backLabel="Cancel"
          back={close}
          disabled={busy}
          label="Add garment"
          submit={add}
        />
      </Dialog>
    );
  if (choosing)
    return (
      <Dialog title="Export" icon={<FolderOutput />} close={close}>
        {status}{" "}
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
      </Dialog>
    );
  if (step === "outfit")
    return (
      <OutfitChoice
        view={view}
        pieces={session.pieces}
        active={active}
        layers={layers}
        visible={visible}
        outfits={outfits}
        save={(id) => {
          wear(id);
          settings();
        }}
        back={settings}
      />
    );
  if (step === "peers")
    return (
      <Dialog title="Other characters" icon={<Users />} close={settings}>
        {status}
        <p>Include characters from this import in the new Unreal project.</p>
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
        {session.peers.map((p) => (
          <AssetCheckbox
            key={p.hash}
            name={p.asset.split("/").at(-1) || p.asset}
            detail={p.asset}
            disabled={busy}
            selected={wearers.includes(p.hash)}
            onChange={(v) =>
              share(
                v ? [...wearers, p.hash] : wearers.filter((h) => h !== p.hash),
              )
            }
          />
        ))}
        <div className="dialogActions">
          <Button onPress={settings}>Done</Button>
        </div>
      </Dialog>
    );
  if (step === "sizes")
    return (
      <SavedSizes
        {...actions}
        files={sizes}
        name={session.name}
        problem={problem}
        save={(list) => {
          setSizes(list);
          settings();
        }}
      />
    );
  const submit = async () => {
    if (missing.length) {
      go("weights");
      return;
    }
    if (native && transparent.length && !opaque) {
      go("opacity");
      return;
    }
    const folder = await pick(native ? "export" : "exchange");
    if (!folder) return;
    if (!native) {
      run({ type: "exchange", folder, visible_only: visibleOnly });
      return;
    }
    settings();
    approve("");
    send(true);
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
  };
  const submitLabel = native ? "Create Unreal project" : "Save FBX folder";
  if (step === "weights" && missing.length)
    return (
      <Dialog title="Transfer missing weights" icon={<Bone />} close={settings}>
        {status}
        <p>
          {missing.length === 1
            ? "One included layer still needs skin weights."
            : missing.length +
              " of the included layers still need skin weights."}
        </p>
        {missing.map((item) => (
          <FileRow
            key={item.id}
            title={item.name}
            item={item}
            view={view}
            detail={(item.fit ? "Fitted" : "Imported") + "  ·  Missing weights"}
          >
            <TriangleAlert />
          </FileRow>
        ))}
        <Button
          size="sm"
          variant="secondary"
          isDisabled={busy}
          onPress={async () => {
            if (
              await run({
                type: "transferMissing",
                distance: 85,
                visible_only: visibleOnly,
              })
            )
              settings();
          }}
        >
          <Bone />
          Transfer missing weights · 85 mm
        </Button>
        <ExportActions
          back={settings}
          disabled
          label={submitLabel}
          submit={submit}
        />
      </Dialog>
    );
  if (step === "opacity" && transparent.length)
    return (
      <Dialog title="Review transparency" icon={<Eye />} close={settings}>
        {status}
        <p>
          The solid preview is what Unreal will receive. Cutouts and translucent
          areas may appear filled in.
        </p>
        {transparent.map((item) => (
          <FileRow
            key={item.id}
            title={item.name}
            item={item}
            view={view}
            detail="Transparency will be removed"
          />
        ))}
        <Checkbox
          className="exportCheck"
          isSelected={opaque}
          onChange={(v) => approve(v ? review : "")}
        >
          <span>Use the opaque preview for this export</span>
        </Checkbox>
        <div className="infoBox caution">
          <TriangleAlert />
          Review openings in the viewport before continuing.
        </div>
        <ExportActions
          back={() => {
            approve("");
            settings();
          }}
          disabled={busy || !opaque}
          label={submitLabel}
          submit={submit}
        />
      </Dialog>
    );
  const selector = (
    <>
      <Button
        size="sm"
        className="projectPath"
        variant="secondary"
        onPress={reset}
        isDisabled={busy}
      >
        {native ? <Box /> : <Bone />}
        <span>{native ? "MetaHuman wardrobe" : "Skeletal meshes (.fbx)"}</span>
        <ChevronDown />
      </Button>
      <Checkbox
        className="exportCheck"
        isSelected={
          canChoose ? visibleOnly : visible.length === layers.length && !native
        }
        isDisabled={busy || !canChoose}
        onChange={(v) => {
          setScope(v);
          wear(initial);
          approve("");
        }}
      >
        <span>
          Visible layers only · {visible.length} of {session.pieces.length}
        </span>
      </Checkbox>
    </>
  );
  const footer = (
    <ExportActions
      backLabel="Cancel"
      back={close}
      label={submitLabel}
      submit={submit}
      disabled={
        busy ||
        (native && layers.length > 0 && !session.clip && !missing.length)
      }
    />
  );
  if (!native)
    return (
      <Dialog
        title="Export skeletal meshes"
        icon={<FolderOutput />}
        close={close}
      >
        {status}
        <p>For a shared rig or projects without MetaHuman Creator.</p>
        {selector}
        <Property label="Body">
          {session.profile?.name || session.name}
        </Property>
        <Property label="Skin weights">
          <span className={missing.length ? "readerWarning" : "exportReady"}>
            {missing.length ? "Transfer required" : "Preserved"}
          </span>
        </Property>
        <Property label="Material factors">meshes.json</Property>
        <div className="infoBox">
          <Info />
          One FBX per garment. Use the same rig and reference pose.
        </div>
        {fabricCount > 0 && (
          <small>
            FBX uses bone motion only. Save the wardrobe to keep movement maps.
          </small>
        )}
        {footer}
      </Dialog>
    );
  if (!session.profile?.project) {
    const engine = installation ?? options?.installation;
    return (
      <Dialog
        title="Connect this wardrobe to Unreal"
        icon={<Plug />}
        close={reset}
      >
        {status}
        {session.profile?.canConnect ? (
          <>
            <p>
              Choose the original character project. Studio will capture a
              private copy and compare the body before connecting.
            </p>
            <Button
              className="projectPath"
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={async () => {
                const p = await pick("project");
                if (p) link(p);
              }}
            >
              <Folder />
              <span title={project}>
                {project ? basename(project) : "Choose Wardrobe.uproject"}
              </span>
              <ChevronDown />
            </Button>
            <Button
              className="projectPath"
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={async () => {
                const p = await pick("engine");
                if (p) setInstallation(p);
              }}
            >
              <Box />
              <span title={engine ?? undefined}>
                {engine
                  ? basename(engine).replace(/^UE_/, "Unreal Engine ")
                  : "Find the installed editor automatically"}
              </span>
              <ChevronDown />
            </Button>
            <div className="infoBox">
              <Info />
              Save the connected wardrobe in a new folder. Your portable copy
              stays available.
            </div>
            <ExportActions
              back={reset}
              backLabel="Cancel"
              label="Connect wardrobe"
              disabled={!project || busy}
              submit={() =>
                run({
                  type: "reconnect",
                  project,
                  installation: engine ?? null,
                })
              }
            />
          </>
        ) : (
          <>
            <p>
              Native export needs a character created from a preset or imported
              from a compatible Unreal project.
            </p>
            <ExportActions
              back={reset}
              label="Choose a character"
              disabled={busy}
              submit={create}
            />
          </>
        )}
      </Dialog>
    );
  }
  const outfit =
    active === "combined"
      ? "Visible layers together"
      : active.startsWith("outfit:")
        ? active.slice(7) + "   ·   Saved combination"
        : (layers.find((p) => p.id === active)?.name ??
          "Keep current selection");
  return (
    <Dialog title="Export wardrobe" icon={<FolderOutput />} close={close}>
      {status}
      <p className="nativeExport">{session.name} / Unreal Engine 5.9</p>
      {layers.length > 0 && (
        <>
          {selector}
          <h3 className="projectField">Outfit worn on open</h3>
          <Button
            size="sm"
            className="projectPath"
            variant="secondary"
            onPress={() => go("outfit")}
            isDisabled={busy}
          >
            <Layers3 />
            <span>{outfit}</span>
            <ChevronDown />
          </Button>
          <div className="row equal exportMore">
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => go("sizes")}
            >
              {sizes.length
                ? countLabel(sizes.length + 1, "saved size")
                : "Add saved size"}
            </Button>
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy || !session.peers.length}
              onPress={() => go("peers")}
            >
              Other characters{wearers.length ? " · " + wearers.length : ""}
            </Button>
          </div>
        </>
      )}
      {!layers.length && session.peers.length > 0 && (
        <Button variant="secondary" onPress={() => go("peers")}>
          Other characters
        </Button>
      )}
      <label className="poseMethod exportPreset">
        <UserRound />
        <select
          aria-label="Share this wardrobe with another preset"
          value={second}
          onChange={(e) => choose(e.target.value)}
          disabled={busy || !options}
        >
          <option value="none">No additional character</option>
          {options?.names.map((id) => (
            <option key={id}>{id}</option>
          ))}
        </select>
        <ChevronDown />
      </label>
      <Checkbox
        className="exportCheck"
        isSelected={editable}
        isDisabled={busy}
        onChange={includeSources}
      >
        <span title="Includes original garments, edits, skin previews, motion, the source character and its Unreal dependencies.">
          Include editable AssDrip files
        </span>
      </Checkbox>

      <div className="infoBox">
        <Info />
        {fabricCount
          ? countLabel(fabricCount, "piece") +
            (fabricCount === 1 ? " has" : " have") +
            " painted movement. Check Chaos Cloth on a rigged character after export."
          : "Each piece and saved outfit becomes a resizable Wardrobe Item. Unreal recalculates skin weights."}
      </div>
      {layers.length > 0 && !session.clip && (
        <p>Add a compatible motion clip before export.</p>
      )}
      {footer}
    </Dialog>
  );
}
