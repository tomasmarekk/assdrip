import { createRoot } from "react-dom/client";
import { useEffect, useRef, useState } from "react";
import { Button, Input, Label, Spinner, TextField } from "@heroui/react";
import {
  Activity,
  ArrowUp,
  ArrowDown,
  Box,
  Bone,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Eye,
  EyeOff,
  FilePlus2,
  FolderOutput,
  FolderOpen,
  Focus,
  Grid2x2,
  Layers3,
  Library,
  Maximize2,
  Move3D,
  Paintbrush,
  Plus,
  Redo2,
  Save,
  Shirt,
  SlidersHorizontal,
  Sun,
  Trash2,
  Undo2,
  UserRound,
  X,
} from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  cancel,
  pick,
  progress,
  send,
  type Action,
  type Session,
  type Project,
  type Inventory,
  type Report,
} from "./api";
import { Viewport } from "./viewport";
import { Dialog, Inspector, Timeline, Tool, Range } from "./controls";
import { Character, type Options } from "./character";
import { Publish, type Collection } from "./publish";
import { Projects } from "./projects";
import { Outfits, worn } from "./outfits";
import { MotionLibrary } from "./motion-library";
import { BrushPanel } from "./brush-panel";
import {
  continuesBrush,
  brushRefresh,
  quickAction,
  shortcut,
  sliderCommand,
} from "./session";
import { LayerCard, LayerThumb } from "./layers";
import { GarmentLibrary } from "./garment-library";
import { Fitting } from "./fitting";
import { MaskEditor } from "./mask-editor";
import type { Proposal } from "./coverage";
import "./style.css";
import "./garment-library.css";

type Panel =
  | "outfits"
  | "publish"
  | "creator"
  | "fitPreset"
  | "refit"
  | "unreal"
  | "body"
  | "clips"
  | "new"
  | "workingCopy"
  | "discard"
  | "remove"
  | null;
const jobs: Record<string, string> = {
  add: "Reading garment",
  tailor: "Fitting and applying weights",
  openCopy: "Fitting a copy with openings",
  openAccessory: "Fitting an accessory copy",
  extractItem: "Separating the selected item",
  attachRigid: "Attaching accessory",
  exchange: "Writing skeletal meshes and their materials",
  publish: "Building native wardrobe items and collecting dependencies",
  reconnect: "Connecting the shared wardrobe to a private Unreal project",
  garments: "Reading clothing from a data-only copy",
  transferMissing: "Transferring missing weights",
  importProject: "Importing characters and garments from a private copy",
  capture: "Preparing the MetaHuman, materials and motion in Unreal",
  presets: "Looking for installed characters",
  index: "Reading Unreal assets in a temporary project",
  browseWardrobe: "Looking for native Wardrobe Items",
  share: "Sharing existing outfits with character copies",
  start: "Opening your workspace",
  scan: "Checking motion",
  solve: "Processing the garment",
  neckline: "Fitting the collar and straps",
  switch: "Fitting the wardrobe to another body",
  fabric: "Updating fabric movement",
  importCaptures: "Importing bodies and motion",
  save: "Saving your wardrobe",
};
function App() {
  const [data, setData] = useState<Session>(),
    [selected, select] = useState(""),
    [panel, show] = useState<Panel>(null);
  const [error, warn] = useState(""),
    [note, notify] = useState(""),
    [busy, setBusy] = useState(""),
    [task, setTask] = useState({ stage: "", count: 0 });
  const [source, setSource] = useState<Project>(),
    [inventory, setInventory] = useState<Inventory>();
  const [copyOffer, offerCopy] = useState<{
    path: string;
    detail: string;
    original: boolean;
    geometry: boolean;
    target: number;
  }>();
  const [collection, setCollection] = useState<Collection>();
  const [options, setOptions] = useState<Options>();
  const [scan, setScan] = useState<{ id: unknown; value: Report }>();
  const [query, filter] = useState(""),
    [name, setName] = useState("");
  const [body, reveal] = useState(true),
    [grid, toggleGrid] = useState(false),
    [wire, toggleWire] = useState(false),
    [hair, showHair] = useState(true),
    [light, expose] = useState(2.2),
    [settings, adjust] = useState(false);
  const [view, setView] = useState<Viewport>();
  const [isolated, isolate] = useState("");
  useEffect(() => {
    if (!isolated) return;
    const back = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented) isolate("");
    };
    window.addEventListener("keydown", back);
    return () => window.removeEventListener("keydown", back);
  }, [isolated]);
  const [separate, layering] = useState(true);
  const [browsing, browse] = useState(false);
  const [spacing, setSpacing] = useState(false);
  const [mask, review] = useState<Proposal>();
  const [setup, arrange] = useState<{
    id: string;
    added: boolean;
    adjust?: number;
  }>();
  const brushing = data?.brushing;
  const [removing, targetRemoval] = useState<string>();
  async function closeBrush(discard = false) {
    const id = refs.current.data?.brushing;
    if (!id) return true;
    return run({ type: "endBrush", id, discard }, refs.current.view);
  }
  const [focusBrush, setFocusBrush] = useState(true);
  const [brushPreview, previewBrush] = useState(false);
  function openBrush(id: string) {
    previewBrush(false);
    setFocusBrush(true);
    void run({ type: "beginBrush", id });
  }
  const canvas = useRef<HTMLCanvasElement>(null),
    running = useRef(false),
    pending = useRef<() => void>(() => {});
  const item = data?.pieces.find((p) => p.id === selected);
  const fitting =
    setup &&
    view &&
    item &&
    item.id === setup.id &&
    (item.fit ? setup.adjust === item.revision : setup.adjust === undefined) &&
    item.visible &&
    data?.profile
      ? setup
      : null;
  const editing = !!item?.visible && brushing === item.id;
  const painting = editing && !brushPreview;
  useEffect(() => {
    view?.clearMark();
  }, [selected, scan, view]);
  useEffect(() => {
    if (editing) notify("");
  }, [editing, selected]);
  useEffect(() => {
    if (view && !busy && !editing && !panel && !fitting && !mask)
      return view.pickGarment(select);
  }, [busy, editing, panel, view, fitting, mask]);
  useEffect(() => {
    if (
      !isolated ||
      (editing && brushPreview) ||
      !view ||
      !data ||
      fitting ||
      busy ||
      selected !== isolated ||
      !item?.visible
    )
      return;
    return view.isolate(isolated);
  }, [
    view,
    isolated,
    selected,
    data,
    fitting,
    busy,
    item,
    editing,
    brushPreview,
  ]);
  useEffect(() => {
    if (fitting || selected !== isolated || !item?.visible) isolate("");
  }, [selected, fitting, item?.visible]);
  const resultLayer = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (resultLayer.current && selected !== resultLayer.current) {
      notify("");
      resultLayer.current = undefined;
    }
  }, [selected]);
  const refs = useRef({
    data,
    selected,
    view,
    panel,
    fitting: fitting || mask,
  });
  refs.current = { data, selected, view, panel, fitting: fitting || mask };
  async function run(action: Action, viewport = view) {
    if (running.current) return;
    warn("");
    notify("");
    resultLayer.current =
      action.type === "solve" || action.type === "neckline"
        ? String(action.id)
        : undefined;
    setBusy(action.type);
    setTask({ stage: "", count: 0 });
    running.current = true;
    const before = refs.current;
    try {
      const active = before.data?.brushing;
      if (active && !continuesBrush(active, action)) {
        const closed = await send({
          type: "endBrush",
          id: active,
          discard: false,
        });
        setData(closed);
      }
      let current = await send(action);
      if (action.type === "add" && !action.copy) {
        const options = current.result as {
          offer?: string;
          original?: boolean;
          geometry?: boolean;
        } | null;
        const offer = options?.offer;
        if (offer) {
          offerCopy({
            path: String(action.path),
            detail: offer,
            original: !!options?.original,
            geometry: options?.geometry ?? true,
            target: options?.original ? 0 : 150000,
          });
          show("workingCopy");
          return false;
        }
      }
      if (action.type === "reviewMask") {
        isolate("");
        reveal(true);
        setScan(undefined);
        select(String(action.id));
        review(current.result as Proposal);
        return true;
      }
      if (action.type === "saveToLibrary") {
        notify(current.message);
        return true;
      }
      if (current.starter) setOptions(current.starter);
      setData(current);
      if (
        action.type === "inspect" ||
        action.type === "createProject" ||
        (action.type === "start" && current.result)
      ) {
        const project = current.result as Project;
        setSource(project);
        setInventory(undefined);
        show("unreal");
        if (project.installation && action.type !== "createProject") {
          setBusy("index");
          current = await send({
            type: "index",
            installation: project.installation,
          });
          setInventory(current.result as Inventory);
        }
      } else if (action.type === "browseWardrobe") {
        const other = current.result as Inventory["other"];
        setInventory((v) => v && { ...v, other });
      } else if (["publish", "exchange", "share"].includes(action.type)) {
        setCollection(current.result as Collection);
        show("publish");
      } else if (action.type === "presets")
        setOptions((current.result as Options) || undefined);
      else if (action.type === "index") {
        setSource(
          (project) =>
            project && {
              ...project,
              installation: String(action.installation),
            },
        );
        setInventory(current.result as Inventory);
      } else if (action.type === "scan")
        setScan({ id: action.id, value: current.result as Report });
      else if (
        ![
          "show",
          "rename",
          "save",
          "reveal",
          "moveLayer",
          "reorder",
          "saveOutfit",
          "forgetOutfit",
          "solo",
          "wear",
        ].includes(action.type)
      )
        setScan(undefined);
      const next =
        current.pieces.some((p) => p.id === before.selected) &&
        action.type !== "add" &&
        action.type !== "openAccessory" &&
        action.type !== "openCopy" &&
        action.type !== "extractItem" &&
        action.type !== "tryOn"
          ? before.selected
          : (current.pieces.at(-1)?.id ?? "");
      select(
        action.type === "reorder" && !before.fitting
          ? String(action.id)
          : ["open", "start", "importProject", "wear", "solo"].includes(
                action.type,
              )
            ? ([...current.pieces].reverse().find((p) => p.visible)?.id ??
              current.pieces[0]?.id ??
              "")
            : action.type === "garments"
              ? (current.pieces[before.data?.pieces.length ?? 0]?.id ?? next)
              : next,
      );
      if (
        [
          "new",
          "open",
          "add",
          "openCopy",
          "openAccessory",
          "extractItem",
          "tryOn",
          "remove",
          "wear",
          "garments",
          "capture",
          "importProject",
        ].includes(action.type)
      )
        filter("");
      if (
        current.message &&
        (action.type !== "brush" || current.message.startsWith("No "))
      )
        notify(current.message);
      if (
        [
          "new",
          "open",
          "add",
          "reconnect",
          "refreshAppearance",
          "switch",
          "motion",
          "garments",
          "capture",
          "importProject",
          "importCaptures",
          "wear",
          "remove",
        ].includes(action.type)
      )
        show(null);
      if (
        [
          "place",
          "add",
          "openCopy",
          "openAccessory",
          "extractItem",
          "tryOn",
          "solve",
          "history",
          "switch",
          "new",
          "open",
          "transferMissing",
        ].includes(action.type)
      )
        viewport?.seek(null);
      // Opening another wardrobe can reuse the same profile and pose.
      // Keep the saved masks, never the previous wardrobe's preview switch.
      if (
        ["start", "new", "open", "importProject", "wear"].includes(
          action.type,
        ) ||
        !current.pieces.some((piece) => piece.movement)
      )
        viewport?.resetFabric();
      await viewport?.sync(
        current,
        action.type === "setMaterials" ||
          action.type === "setLayering" ||
          action.type === "gravity"
          ? {
              id: String(action.id),
              revision: Number(action.revision),
              layering: action.type === "setLayering",
            }
          : brushRefresh(
              action,
              active,
              before.data?.pieces.find((p) => p.id === active)?.revision,
            ),
        action.type === "open",
      );
      if (
        ["add", "tryOn", "extractItem"].includes(action.type) &&
        current.profile &&
        next &&
        !current.pieces.at(-1)?.fit
      ) {
        browse(false);
        arrange({ id: next, added: true });
      }
      return true;
    } catch (e) {
      warn(String(e));
    } finally {
      setBusy("");
      running.current = false;
    }
  }
  function guard(task: () => void, refit = false) {
    if (refs.current.data?.dirty) {
      pending.current = task;
      show(refit ? "refit" : "discard");
    } else task();
  }
  function createAction(action: Action) {
    if (action.type === "capture" || action.type === "importProject")
      guard(() => void run(action), action.refit === true);
    else void run(action);
  }
  function open(path: string) {
    if (/\.uproject$/i.test(path))
      void run({ type: "inspect", path }, refs.current.view);
    else if (/\.(obj|fbx|glb|gltf)$/i.test(path))
      void run({ type: "add", path }, refs.current.view);
    else if (/\.json$/i.test(path))
      void run({ type: "motion", path }, refs.current.view);
    else guard(() => void run({ type: "open", path }, refs.current.view));
  }
  async function choose(kind: string) {
    try {
      const path = await pick(kind);
      if (!path) return;
      if (kind === "garment")
        void run({ type: "add", path }, refs.current.view);
      else open(path);
    } catch (e) {
      warn(String(e));
    }
  }
  async function save(copy = false) {
    const folder =
      copy || !refs.current.data?.saved ? await pick("wardrobe") : null;
    if (!folder && (copy || !refs.current.data?.saved)) return;
    return run({ type: "save", folder }, refs.current.view);
  }
  function history(redo: boolean) {
    const { selected: id, view } = refs.current;
    const piece = refs.current.data?.pieces.find((p) => p.id === id);
    if (piece && (redo ? piece.canRedo : piece.canUndo) !== false)
      void run({ type: "history", id, redo }, view);
  }
  useEffect(() => {
    let viewport: Viewport;
    try {
      viewport = new Viewport(canvas.current!);
    } catch (e) {
      warn("Could not start GPU rendering. " + e);
      return;
    }
    viewport.onLayerProblem = (problem) =>
      warn("Could not preview layer spacing. " + problem);
    viewport.onSpacing = setSpacing;
    setView(viewport);
    void run({ type: "start" }, viewport);
    const win = getCurrentWindow();
    const drag = win.onDragDropEvent((e) => {
      if (
        !refs.current.fitting &&
        e.payload.type === "drop" &&
        e.payload.paths[0]
      )
        open(e.payload.paths[0]);
    });
    const close = win.onCloseRequested((e) => {
      e.preventDefault();
      if (running.current) {
        warn("Finish or cancel the current task before closing.");
        return;
      }
      guard(() => void win.destroy());
    });
    const keys = (e: KeyboardEvent) => {
      if (
        refs.current.fitting ||
        refs.current.panel ||
        running.current ||
        e.isComposing ||
        ((e.target as HTMLElement)?.closest(
          "input,textarea,select,[contenteditable=true]",
        ) &&
          !sliderCommand(e, e.target))
      )
        return;
      if (e.code === "Space" && !(e.target as HTMLElement)?.closest("button")) {
        e.preventDefault();
        viewport.toggle();
      }
      if (e.key === "Escape" && !e.defaultPrevented) browse(false);
      if (e.code === "Home") viewport.frame();
      if (
        shortcut(e, "g") &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey &&
        !e.repeat
      ) {
        void closeBrush();
        browse((v) => !v);
      }
      if (e.key.toLowerCase() === "f") viewport.frame(refs.current.selected);
      if (e.ctrlKey) {
        if (shortcut(e, "s")) {
          e.preventDefault();
          void save(e.shiftKey);
        }
        if (shortcut(e, "z") || shortcut(e, "y")) {
          e.preventDefault();
          history(e.shiftKey || shortcut(e, "y"));
        }
        if (shortcut(e, "o")) {
          e.preventDefault();
          void choose("open");
        }
      }
    };
    window.addEventListener("keydown", keys);
    return () => {
      window.removeEventListener("keydown", keys);
      void drag.then((f) => f());
      void close.then((f) => f());
      viewport.dispose();
    };
  }, []);
  useEffect(() => {
    view?.settings(body, grid, wire, light, hair);
  }, [body, grid, wire, light, hair, view]);
  useEffect(() => {
    if (!busy || quickAction(busy)) return;
    let alive = true;
    const interval = setInterval(
      () =>
        void progress().then((t) => {
          if (alive) setTask(t);
        }),
      500,
    );
    return () => {
      alive = false;
      clearInterval(interval);
    };
  }, [busy]);
  const [details, expand] = useState(false);
  const notice = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (notice.current) notice.current.scrollTop = 0;
  }, [note, details, error]);
  useEffect(() => expand(false), [note]);
  const status = (
    <>
      {busy && !quickAction(busy) && (
        <div className="notice row" role="status" aria-live="polite">
          <Spinner size="sm" className="taskSpinner" />
          <span className="noticeText">
            {task.stage || jobs[busy] || "Working"}
            {task.count > 0 ? " · " + task.count : ""}
          </span>
          {[
            "index",
            "reconnect",
            "scan",
            "solve",
            "tailor",
            "transferMissing",
            "switch",
            "publish",
            "garments",
            "capture",
            "importProject",
            "importCaptures",
            "reviewMask",
            "add",
            "saveToLibrary",
            "tryOn",
            "save",
          ].includes(busy) && (
            <Button size="sm" variant="tertiary" onPress={() => void cancel()}>
              Cancel
            </Button>
          )}
        </div>
      )}
      {(error || note) && (
        <div
          ref={notice}
          className={"notice row " + (error ? "error" : "")}
          role="status"
        >
          <span className="noticeText">
            {error || (details ? note : note.split("\n")[0])}
            {!error && note.includes("\n") && (
              <Button
                size="sm"
                variant="ghost"
                onPress={() => expand(!details)}
              >
                {details ? "Hide details" : "Details"}
              </Button>
            )}
          </span>
          <Tool
            label="Dismiss"
            onPress={() => {
              warn("");
              notify("");
            }}
          >
            <X />
          </Tool>
        </div>
      )}
    </>
  );
  const cards = data?.cards ?? [];
  const portrait = cards.find((c) => c.hash === data?.profile?.hash)?.thumbnail;
  const reference = cards.find(
    (card) => card.hash === data?.profile?.hash,
  )?.reference;
  const bodyLabel = reference ? "Reference mesh" : "Full Body";
  const starter = options?.names.includes("Ada") ? "Ada" : options?.names[0];
  const items = data?.pieces ?? [];
  const layerIndex = items.findIndex((p) => p.id === selected);
  const removeIndex = items.findIndex((p) => p.id === removing);
  const victim = items[removeIndex];
  const affected =
    data?.outfits.filter((o) => o.layers.includes(removeIndex)) ?? [];
  const dropped = affected.filter(({ layers }) => {
    const rest = layers.filter((i) => i !== removeIndex);
    return (
      rest.length < 2 ||
      data?.outfits.some(
        (o) =>
          o.layers.length === rest.length &&
          o.layers.every((v, i) => v === rest[i]),
      )
    );
  });
  const currentOutfit = data?.outfits[worn(data)];
  const shown = items
    .slice()
    .reverse()
    .filter((p) => p.name.toLowerCase().includes(query.toLowerCase()));
  const title = data?.name || "Untitled";
  return (
    <main
      className={
        "editor" +
        (fitting
          ? " setup withLayers"
          : mask
            ? " setup"
            : browsing
              ? " browsing"
              : "")
      }
    >
      <header>
        <div className="brand">
          <svg width="26" height="26" viewBox="0 0 128 128" aria-hidden="true">
            <path
              fill="currentColor"
              d="M17 103L58 22H75L112 103H90L65 49L39 103Z"
            />
            <circle fill="currentColor" cx="65" cy="94" r="9" />
          </svg>
          AssDrip
        </div>
        {mask ? (
          <>
            <span className="subtle">Body visibility</span>
            <ChevronRight />
            <strong>{item?.name}</strong>
          </>
        ) : fitting ? (
          <>
            <span className="subtle">
              {item?.fit ? "Adjust fit" : "Garment setup"}
            </span>
            <ChevronRight />
            <strong>{item?.name}</strong>
            <div className="spacer" />
            <Button
              size="sm"
              variant="tertiary"
              isDisabled={!!busy}
              onPress={() => arrange(undefined)}
            >
              {item?.fit
                ? "Discard changes"
                : fitting.added
                  ? "Keep original & exit"
                  : "Exit setup"}
            </Button>
          </>
        ) : (
          <>
            <div className="row gap">
              <Tool label="New character" onPress={() => show("new")}>
                <FilePlus2 />
              </Tool>
              <Tool
                label="Open wardrobe or Unreal project (Ctrl+O)"
                onPress={() => void choose("open")}
              >
                <FolderOpen />
              </Tool>
              <Tool label="Save wardrobe (Ctrl+S)" onPress={() => void save()}>
                <Save />
              </Tool>
              <Tool
                label="Save an editable copy with the body and available preview textures"
                onPress={() => void save(true)}
              >
                <Copy />
              </Tool>
            </div>
            <div className="divider" />
            <div className="row gap">
              <Tool
                label="Undo"
                disabled={!item || editing || item.canUndo === false}
                onPress={() => history(false)}
              >
                <Undo2 />
              </Tool>
              <Tool
                label="Redo"
                disabled={!item || editing || item.canRedo === false}
                onPress={() => history(true)}
              >
                <Redo2 />
              </Tool>
            </div>
            <div className="crumb">
              <span>Wardrobe</span>
              <ChevronRight />
              {title}
              {data?.dirty && <i aria-label="Unsaved changes" />}
            </div>
            <div className="spacer" />
            <Button
              size="sm"
              variant="secondary"
              isDisabled={!data?.profile || !!busy}
              onPress={() => {
                setCollection(undefined);
                show("publish");
                if (!options && data?.profile?.project)
                  void run({ type: "presets", installation: null });
              }}
            >
              <FolderOutput />
              Export
            </Button>
            <Button
              size="sm"
              variant="secondary"
              onPress={() => show("unreal")}
            >
              <Box />
              Unreal Engine
            </Button>
            <Button size="sm" onPress={() => void choose("garment")}>
              <Plus />
              Add garment
            </Button>
          </>
        )}
      </header>
      {!mask && (
        <aside className="left">
          {!fitting && (
            <div className="section">
              <div className="row between">
                <h2>Character</h2>
                <Tool label="New character" onPress={() => show("new")}>
                  <Plus />
                </Tool>
              </div>
              <Button
                className="person"
                variant="tertiary"
                onPress={() => show("body")}
              >
                <div className="portrait">
                  {portrait ? (
                    <img src={"data:image/png;base64," + portrait} alt="" />
                  ) : (
                    <UserRound />
                  )}
                </div>
                <div className="grow">
                  <strong>{data?.profile ? title : "Choose a body"}</strong>
                  <small>
                    {data?.profile
                      ? (reference ? "FBX reference · " : "MetaHuman · ") +
                        data.profile.name
                      : "Open body library"}
                  </small>
                </div>
                <ChevronDown />
              </Button>
              <div className="row between">
                <span className="row subtle">
                  <UserRound />
                  {bodyLabel}
                </span>
                {data?.profile?.hair && (
                  <Tool
                    label={
                      hair
                        ? "Hide hair and facial hair"
                        : "Show hair and facial hair"
                    }
                    active={hair}
                    onPress={() => showHair(!hair)}
                  >
                    <UserRound />
                  </Tool>
                )}
                <Tool
                  label={body ? "Hide body" : "Show body"}
                  onPress={() => reveal(!body)}
                >
                  {body ? <Eye /> : <EyeOff />}
                </Tool>
              </div>
            </div>
          )}
          <div className="section shelf">
            <div className="row between">
              <h2>
                Layers <span className="quantity">{items.length}</span>
              </h2>
              {!fitting && (
                <Tool
                  label="Add garment"
                  onPress={() => void choose("garment")}
                >
                  <Plus />
                </Tool>
              )}
            </div>
            {!fitting && items.length > 1 && (
              <Button
                size="sm"
                className="outfitPicker"
                variant="secondary"
                isDisabled={!!busy}
                onPress={() => show("outfits")}
              >
                <Layers3 />
                <span>{currentOutfit?.name ?? "Outfits"}</span>
                <small>{data?.outfits.length}</small>
                <ChevronRight />
              </Button>
            )}
            {!fitting &&
              data?.profile &&
              items.length > 1 &&
              items.some((p) => p.visible && !p.weighted) && (
                <Button
                  size="sm"
                  variant="tertiary"
                  isDisabled={!!busy}
                  onPress={() =>
                    void run({
                      type: "transferMissing",
                      distance: 85,
                      visible_only: true,
                    })
                  }
                >
                  Transfer missing weights (
                  {items.filter((p) => p.visible && !p.weighted).length})
                </Button>
              )}
            {items.length > 4 && (
              <TextField
                value={query}
                onChange={filter}
                aria-label="Search wardrobe"
              >
                <Input placeholder="Search wardrobe" />
              </TextField>
            )}
            {items.length > 1 && (
              <div className="layeringHint">
                <small>Outer layers first · Drag to reorder</small>
                <Button
                  size="sm"
                  isDisabled={painting}
                  variant="secondary"
                  aria-pressed={separate}
                  aria-busy={separate && spacing}
                  onPress={() => {
                    view?.layering(!separate);
                    layering(!separate);
                  }}
                >
                  {spacing && separate && !painting ? (
                    <>
                      <Spinner size="sm" className="taskSpinner" />
                      Spacing layers…
                    </>
                  ) : (
                    <>
                      <Layers3 />
                      {painting
                        ? "Editing source"
                        : separate
                          ? "Spacing on · Preview"
                          : "Spacing off · Preview"}
                    </>
                  )}
                </Button>
              </div>
            )}
            <div className="pieces">
              {shown.map((p) => (
                <LayerCard
                  key={p.id}
                  id={p.id}
                  selected={p.id === selected}
                  enabled={items.length > 1 && !busy}
                  move={(target) => {
                    void run({ type: "reorder", id: p.id, target });
                  }}
                >
                  <button
                    type="button"
                    className="layer-main row"
                    disabled={!!busy}
                    onClick={async () => {
                      if (p.visible && !editing) view?.highlight(p.id);
                      if (fitting || selected === p.id) return;
                      if (editing && !(await closeBrush())) return;
                      select(p.id);
                    }}
                  >
                    <LayerThumb piece={p} view={view} ready={!busy} />
                    <span className="grow">
                      <strong title={p.name}>
                        {p.name.replace(/^(.+) · (Left|Right)$/, "$2 · $1")}
                      </strong>
                      <small
                        title={
                          (p.detail ?? 100) < 100
                            ? "Triangle target · " +
                              p.detail +
                              "% of " +
                              p.faces.toLocaleString("en")
                            : p.faces.toLocaleString("en") + " triangles"
                        }
                      >
                        <span
                          className="layerState"
                          title={
                            fitting && selected === p.id
                              ? "In setup"
                              : p.weighted
                                ? "Weighted"
                                : p.fit
                                  ? "Fitted"
                                  : "Imported"
                          }
                        >
                          {fitting && selected === p.id ? (
                            <Move3D aria-label="In setup" />
                          ) : p.weighted ? (
                            <Bone aria-label="Weighted" />
                          ) : p.fit ? (
                            <Check aria-label="Fitted" />
                          ) : (
                            <Box aria-label="Imported" />
                          )}
                        </span>
                        {(p.detail ?? 100) < 100 && !p.visible
                          ? p.detail + "%"
                          : new Intl.NumberFormat("en", {
                              notation: "compact",
                              maximumFractionDigits: 1,
                            }).format(view?.detailCount(p.id) ?? p.faces)}
                      </small>
                    </span>
                  </button>
                  <Tool
                    label={(p.visible ? "Hide " : "Show ") + p.name}
                    disabled={!!busy || fitting?.id === p.id}
                    onPress={() =>
                      void run({ type: "show", id: p.id, visible: !p.visible })
                    }
                  >
                    {p.visible ? <Eye /> : <EyeOff />}
                  </Tool>
                  <Tool
                    label={"Remove " + p.name}
                    disabled={!!busy}
                    onPress={() => {
                      targetRemoval(p.id);
                      show("remove");
                    }}
                  >
                    <Trash2 />
                  </Tool>
                </LayerCard>
              ))}
              {!items.length && (
                <div className="empty">
                  <Shirt />
                  <strong>Dress your character</strong>
                  <small>
                    Drop an OBJ, FBX, glTF or GLB here to get started.
                  </small>
                  <Button
                    variant="secondary"
                    size="sm"
                    onPress={() => void choose("garment")}
                  >
                    Choose a garment
                  </Button>
                </div>
              )}
            </div>
          </div>
          {!fitting && (
            <div className="leftBottom">
              <Button
                size="sm"
                variant={browsing ? "secondary" : "ghost"}
                aria-pressed={browsing}
                isDisabled={!!busy}
                onPress={() => {
                  void closeBrush();
                  browse(!browsing);
                }}
              >
                <Library /> My garments <kbd>G</kbd>
              </Button>
              <Button variant="ghost" size="sm" onPress={() => show("clips")}>
                <Activity />
                Motion library
                <ChevronRight />
              </Button>
            </div>
          )}
        </aside>
      )}
      <section className="stage">
        <canvas ref={canvas} aria-label="Garment fitting viewport" />
        <div className="camera">
          <Tool label="Frame character (Home)" onPress={() => view?.frame()}>
            <Maximize2 />
          </Tool>
          <Tool
            label="Frame selection (F)"
            disabled={!item}
            onPress={() => view?.frame(selected)}
          >
            <Focus />
          </Tool>
          {item?.visible && !fitting && !mask && (
            <Tool
              active={!!isolated}
              label={isolated ? "Exit isolation (Esc)" : "Isolate garment"}
              onPress={() => isolate(isolated ? "" : item.id)}
            >
              <Shirt />
            </Tool>
          )}
          <Tool
            label="Ground grid"
            active={grid}
            onPress={() => toggleGrid(!grid)}
          >
            <Grid2x2 />
          </Tool>
          <Tool
            label="Wireframe"
            active={wire}
            onPress={() => toggleWire(!wire)}
          >
            <Layers3 />
          </Tool>
          <Tool
            label="Lighting"
            active={settings}
            onPress={() => adjust(!settings)}
          >
            <Sun />
          </Tool>
        </div>
        {settings && (
          <div className="lighting">
            <small>Key light</small>
            <Range
              value={light}
              min={0}
              max={5}
              step={0.1}
              change={expose}
              label="Key light"
            />
          </div>
        )}
        {!data?.profile && !items.length && !busy && (
          <div className="onboard">
            <h1>Start a wardrobe</h1>
            {starter ? (
              <>
                <p>
                  Create {starter} with your installed MetaHuman data and a walk
                  preview. Unreal may take a few minutes the first time.
                </p>
                <Button
                  fullWidth
                  onPress={() =>
                    createAction({
                      type: "capture",
                      request: { preset: starter, name: starter },
                    })
                  }
                >
                  <UserRound /> Start with {starter}
                </Button>
              </>
            ) : (
              <p>
                Choose a MetaHuman, open an Unreal project or drop a garment
                into the viewport.
              </p>
            )}
            <div className="row tabs">
              <Button
                variant={starter ? "ghost" : "primary"}
                onPress={() => show("new")}
              >
                {starter ? "All characters" : "New character"}
              </Button>
              <Button variant="secondary" onPress={() => show("unreal")}>
                Unreal Engine
              </Button>
            </div>
          </div>
        )}
        {!panel && <div className="overlay">{status}</div>}
        <div className="viewLabel">
          {mask || fitting || (item && !item.fit && !editing && !isolated)
            ? "Alt + drag to orbit · Scroll to zoom · Right drag to pan"
            : editing && brushPreview
              ? "Outfit preview · Drag to orbit · V to resume brushing"
              : isolated
                ? "Isolated · Esc to return"
                : painting
                  ? "Alt + drag to orbit · V to preview · Esc to cancel"
                  : "Drag to orbit · Scroll to zoom · Right drag to pan"}
        </div>
      </section>
      {mask && view && item ? (
        <MaskEditor
          view={view}
          item={item}
          proposal={mask}
          busy={!!busy}
          finish={async (a) => {
            if (!a || (await run(a))) {
              warn("");
              review(undefined);
            }
          }}
        />
      ) : fitting && item && view ? (
        <Fitting
          key={item.id}
          item={item}
          view={view}
          pieces={items}
          busy={!!busy}
          added={fitting.added}
          arms={data?.profile?.arms}
          bones={data?.profile?.boneNames ?? []}
          clipName={item.weighted ? data?.clip?.name : undefined}
          run={run}
          finish={async (a) => {
            if (!a || (await run(a))) arrange(undefined);
          }}
        />
      ) : (
        <>
          {browsing ? (
            <GarmentLibrary
              item={item}
              view={view}
              profile={data?.profile?.hash}
              busy={!!busy}
              run={run}
              close={() => browse(false)}
              add={() => void choose("garment")}
            />
          ) : (
            <aside className={editing ? "right editing" : "right"}>
              {!editing && (
                <div className="row between inspectorTitle">
                  <h2>
                    <SlidersHorizontal />
                    Inspector
                  </h2>
                  <Tool
                    label="My garments (G)"
                    disabled={!!busy}
                    onPress={() => browse(true)}
                  >
                    <Library />
                  </Tool>
                  {item && (
                    <>
                      <Tool
                        label="Sculpt and paint weights"
                        disabled={!item.visible || !!busy}
                        onPress={() => openBrush(item.id)}
                      >
                        <Paintbrush />
                      </Tool>
                      <Tool
                        label="Remove from wardrobe"
                        onPress={() => {
                          targetRemoval(item.id);
                          show("remove");
                        }}
                      >
                        <Trash2 />
                      </Tool>
                    </>
                  )}
                </div>
              )}
              {item &&
                item.visible &&
                item.fit &&
                !editing &&
                data?.profile && (
                  <div className="section">
                    <Button
                      size="sm"
                      variant="secondary"
                      isDisabled={!!busy || item.frozen > 0}
                      onPress={() =>
                        arrange({
                          id: item.id,
                          added: false,
                          adjust: item.revision,
                        })
                      }
                    >
                      <Move3D /> Move fitted garment
                    </Button>
                    <small>
                      {item.frozen
                        ? "Unfreeze points before moving the whole garment."
                        : "Keep the current shape, weights and fabric map."}
                    </small>
                  </div>
                )}
              {item &&
                item.visible &&
                !item.fit &&
                !editing &&
                data?.profile && (
                  <div className="section">
                    <Button
                      size="sm"
                      isDisabled={!!busy}
                      onPress={() => arrange({ id: item.id, added: false })}
                    >
                      <Shirt />
                      Guided fit
                    </Button>
                  </div>
                )}
              {item && items.length > 1 && !editing && (
                <div className="row between layerTools">
                  <Button
                    size="sm"
                    variant="tertiary"
                    isDisabled={
                      !!busy ||
                      (item.visible &&
                        items.filter((p) => p.visible).length === 1)
                    }
                    onPress={() => void run({ type: "solo", id: item.id })}
                  >
                    Show only
                  </Button>
                  <div className="row gap">
                    <Tool
                      disabled={!!busy || layerIndex === items.length - 1}
                      label="Move layer up"
                      onPress={() =>
                        void run({ type: "moveLayer", id: item.id, down: true })
                      }
                    >
                      <ArrowUp />
                    </Tool>
                    <Tool
                      disabled={!!busy || layerIndex <= 0}
                      label="Move layer down"
                      onPress={() =>
                        void run({
                          type: "moveLayer",
                          id: item.id,
                          down: false,
                        })
                      }
                    >
                      <ArrowDown />
                    </Tool>
                  </div>
                </div>
              )}
              {item && editing ? (
                <BrushPanel
                  key={item.id}
                  item={item}
                  view={view}
                  enabled={!busy && !panel}
                  preview={brushPreview}
                  previewBrush={previewBrush}
                  spacing={separate && spacing}
                  clip={data?.clip?.name}
                  focus={focusBrush && !isolated}
                  toggleFocus={
                    !isolated &&
                    items.some((p) => p.visible && p.id !== item.id)
                      ? () => setFocusBrush(!focusBrush)
                      : undefined
                  }
                  close={(discard) => void closeBrush(discard)}
                  run={run}
                  profile={data?.profile}
                />
              ) : item ? (
                <Inspector
                  key={item.id}
                  pieces={items}
                  previewSpacing={separate}
                  view={view}
                  motion={!!data?.clip}
                  brush={() => openBrush(item.id)}
                  enabled={!busy && !panel}
                  item={item}
                  run={run}
                  report={scan?.id === item.id ? scan.value : undefined}
                  solve={(mode, distance) =>
                    void run({
                      type: "solve",
                      id: item.id,
                      mode,
                      distance,
                      passes: 4,
                    })
                  }
                />
              ) : (
                <div className="section">
                  <h3>{title}</h3>
                  {data?.profile && (
                    <small>
                      {bodyLabel} · {data.profile.faces.toLocaleString("en")}{" "}
                      faces · {data.profile.bones} bones
                    </small>
                  )}
                  <p>
                    Select a garment to adjust its placement, fit and skin
                    weights.
                  </p>
                </div>
              )}
            </aside>
          )}
          <Timeline
            view={view}
            clip={data?.clip}
            hasFabric={
              !!data?.pieces.some((piece) => piece.visible && piece.movement)
            }
            choose={() => show("clips")}
            disabled={!!busy}
          />
        </>
      )}
      {panel && (
        <Dialog
          close={() => show(null)}
          title={
            {
              publish: "Export wardrobe",
              outfits: "Outfits",
              creator: "Create a MetaHuman",
              fitPreset: "Create a MetaHuman for this wardrobe",
              refit: "Keep the current fit?",
              new: "New character",
              body: "Change body",
              unreal: "Unreal Engine",
              clips: "Motion library",
              workingCopy: "Choose import quality",
              discard: "Unsaved changes",
              remove: "Remove garment?",
            }[panel]
          }
        >
          {status}
          {panel === "outfits" && data && (
            <Outfits session={data} busy={!!busy} run={run} />
          )}
          {panel === "publish" && data && (
            <Publish
              session={data}
              busy={!!busy}
              run={run}
              options={options}
              result={collection}
              create={() => show("new")}
            />
          )}
          {panel === "unreal" && (
            <Projects
              key={source?.file}
              run={createAction}
              busy={!!busy}
              source={source}
              studio={data?.profile?.project}
              inventory={inventory}
              item={item}
            />
          )}
          {panel === "workingCopy" && copyOffer && (
            <>
              <div className="copyPreview">
                <Shirt size={19} />
                <strong>{copyOffer.path.split(/[\\/]/).at(-1)}</strong>
              </div>
              <p>
                {copyOffer.detail.replace(/\b\d{4,}\b/g, (value) =>
                  Number(value).toLocaleString("en-US"),
                )}
              </p>
              <fieldset className="importDetail" disabled={!!busy}>
                <legend>Geometry for your wardrobe and exports</legend>
                {copyOffer.original && (
                  <label>
                    <input
                      type="radio"
                      name="mesh-detail"
                      checked={!copyOffer.target}
                      onChange={() => offerCopy({ ...copyOffer, target: 0 })}
                    />
                    <span>
                      <strong>Full detail</strong>
                      <small>
                        Keep all triangles and original textures. Fitting and
                        export may take longer and need more memory.
                      </small>
                    </span>
                  </label>
                )}
                <label>
                  <input
                    type="radio"
                    name="mesh-detail"
                    checked={!!copyOffer.target}
                    onChange={() => offerCopy({ ...copyOffer, target: 150000 })}
                  />
                  <span>
                    <strong>Working copy</strong>
                    <small>
                      {copyOffer.geometry
                        ? "Reduce triangle count for faster editing. Small details can change. Open edges may keep the count above the target."
                        : "Keep the mesh and reduce texture resolution to fit in memory."}
                    </small>
                  </span>
                </label>
                {copyOffer.geometry && !!copyOffer.target && (
                  <div
                    className="row gap"
                    role="group"
                    aria-label="Target triangles"
                  >
                    {[50000, 150000, 250000].map((n) => (
                      <Button
                        key={n}
                        size="sm"
                        className="grow"
                        aria-pressed={copyOffer.target === n}
                        variant={
                          copyOffer.target === n ? "primary" : "secondary"
                        }
                        onPress={() => offerCopy({ ...copyOffer, target: n })}
                      >
                        {n.toLocaleString("en-US")}
                      </Button>
                    ))}
                  </div>
                )}
              </fieldset>
              <small>
                The source file stays untouched. Add it again to choose a
                different resolution.
              </small>
              <div className="row gap">
                <Button
                  isDisabled={!!busy}
                  variant="ghost"
                  onPress={() => show(null)}
                >
                  Cancel
                </Button>
                <Button
                  isDisabled={!!busy}
                  onPress={() => {
                    const { path, target } = copyOffer;
                    show(null);
                    void run({
                      type: "add",
                      path,
                      copy: !!target,
                      quality: target
                        ? { mode: "copy", target }
                        : { mode: "original" },
                    });
                  }}
                >
                  {copyOffer.target ? (
                    <>
                      <Copy size={15} />
                      Create working copy
                    </>
                  ) : (
                    <>
                      <Box size={15} />
                      Use full detail
                    </>
                  )}
                </Button>
              </div>
            </>
          )}
          {(panel === "discard" || panel === "refit") && (
            <>
              <p>
                {panel === "refit"
                  ? "Your pieces and outfits will move to the new body. Save this fit first to keep both versions."
                  : "Save the changes to your wardrobe before continuing?"}
              </p>
              <div className="row">
                <Button
                  isDisabled={!!busy}
                  variant="ghost"
                  onPress={() => show(null)}
                >
                  Keep editing
                </Button>
                <Button
                  isDisabled={!!busy}
                  variant={panel === "refit" ? "secondary" : "danger"}
                  onPress={() => {
                    show(null);
                    pending.current();
                  }}
                >
                  {panel === "refit"
                    ? "Refit without saving"
                    : "Discard changes"}
                </Button>
                <Button
                  isDisabled={!!busy}
                  onPress={async () => {
                    const next = pending.current;
                    if (
                      (await save()) &&
                      pending.current === next &&
                      (refs.current.panel === "refit" ||
                        refs.current.panel === "discard")
                    ) {
                      show(null);
                      next();
                    }
                  }}
                >
                  Save &amp; continue
                </Button>
              </div>
            </>
          )}
          {panel === "remove" && victim && (
            <>
              <div className="stack removalSummary">
                <p>
                  Remove <strong>{victim.name}</strong> from this wardrobe? The
                  original file stays in place.
                </p>
                {affected.length > dropped.length && (
                  <p>
                    These outfits will still be available without this layer.{" "}
                    <strong>
                      {affected
                        .filter((o) => !dropped.includes(o))
                        .map((o) => o.name)
                        .join(", ")}
                    </strong>
                  </p>
                )}
                {dropped.length > 0 && (
                  <p>
                    These combinations would have fewer than two garments or
                    duplicate another outfit and will be removed.{" "}
                    <strong>{dropped.map((o) => o.name).join(", ")}</strong>
                  </p>
                )}
                <div className="row end">
                  <Button variant="ghost" onPress={() => show(null)}>
                    Cancel
                  </Button>
                  <Button
                    variant="danger"
                    isDisabled={!!busy}
                    onPress={() => void run({ type: "remove", id: victim.id })}
                  >
                    Remove garment
                  </Button>
                </div>
              </div>
            </>
          )}
          {(panel === "creator" || panel === "fitPreset") && (
            <Character
              busy={!!busy}
              options={options}
              name={panel === "creator" ? name : ""}
              refit={panel === "fitPreset"}
              run={createAction}
              back={() => show(panel === "creator" ? "new" : "body")}
            />
          )}
          {(panel === "new" || panel === "body") && (
            <div className="stack">
              {panel === "new" ? (
                <TextField value={name} onChange={setName}>
                  <Label>Character name</Label>
                  <Input placeholder="Use the preset name" />
                </TextField>
              ) : (
                <p>
                  Fitted pieces are resized as a new wardrobe. Save your current
                  work first to keep both versions.
                </p>
              )}
              <Button
                isDisabled={!!busy}
                onPress={() => {
                  show(
                    panel === "body" && items.length ? "fitPreset" : "creator",
                  );
                  if (!options)
                    void run({ type: "presets", installation: null });
                }}
              >
                <Plus />
                Create from Unreal presets
              </Button>
              {panel === "body" && data?.profile?.canRefreshAppearance && (
                <div className="stack">
                  <small>
                    This wardrobe has an older preview. Update skin and hair
                    from this character’s library entry. Clothes and motion stay
                    in place.
                  </small>
                  <Button
                    size="sm"
                    isDisabled={!!busy}
                    onPress={() => void run({ type: "refreshAppearance" })}
                  >
                    Use library appearance
                  </Button>
                </div>
              )}
              {cards.length > 0 && <h3>My characters</h3>}
              {cards.map((card) => (
                <Button
                  className="choice"
                  key={card.hash}
                  variant="tertiary"
                  isDisabled={
                    !!busy ||
                    (panel === "body" && data?.profile?.hash === card.hash)
                  }
                  onPress={() =>
                    guard(
                      () =>
                        void run(
                          panel === "new"
                            ? {
                                type: "new",
                                hash: card.hash,
                                name: name || card.name,
                              }
                            : { type: "switch", hash: card.hash },
                        ),
                      panel === "body" && items.length > 0,
                    )
                  }
                >
                  {card.thumbnail ? (
                    <img
                      className="assetPreview"
                      alt=""
                      loading="lazy"
                      src={"data:image/png;base64," + card.thumbnail}
                    />
                  ) : (
                    <UserRound />
                  )}
                  <strong>{card.name}</strong>
                  <small>
                    {card.height_cm.toFixed(1)} cm ·{" "}
                    {card.studio
                      ? "Studio"
                      : card.reference
                        ? "FBX reference"
                        : "Capture"}{" "}
                    · UE {card.engine}
                  </small>
                  {data?.profile?.hash === card.hash && <Check />}
                </Button>
              ))}
              {!cards.length && (
                <p>
                  Choose a local preset or import a character from your Unreal
                  project.
                </p>
              )}
              <Button variant="secondary" onPress={() => show("unreal")}>
                Connect Unreal project
              </Button>
            </div>
          )}
          {panel === "clips" && data && (
            <MotionLibrary
              data={data}
              busy={!!busy}
              run={run}
              open={() => void choose("motion")}
            />
          )}
        </Dialog>
      )}
    </main>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
