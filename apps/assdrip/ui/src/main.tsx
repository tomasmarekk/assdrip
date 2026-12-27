import { AddedGarments } from "./project-dialogs";
import wordmark1x from "./wordmark.png";
import wordmark from "./wordmark.svg";
import { createRoot } from "react-dom/client";
import { useEffect, useRef, useState } from "react";
import { PanelHeading, PanelAction } from "./panels";
import { WindowBar } from "./window-bar";
import {
  UIProvider,
  Badge,
  Tooltip,
  Switch,
  Button,
  Input,
  Spinner,
  Progress,
} from "@assdrip/ui";
import {
  Activity,
  MapPin,
  PanelLeftOpen,
  PanelLeftClose,
  Users,
  Ellipsis,
  CircleAlert,
  ArrowLeftRight,
  Pencil,
  Info,
  Axis3D,
  Mouse,
  Radius,
  FileUp,
  UserRoundPlus,
  Search,
  PersonStanding,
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
  Rows3,
  Maximize,
  Move3D,
  Plus,
  Redo2,
  Save,
  Shirt,
  SlidersHorizontal,
  Sun,
  Trash2,
  Paintbrush,
  Undo2,
  UserRound,
  X,
} from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  cancel,
  pick,
  progress,
  send as dispatch,
  type Action,
  type Piece,
  type Session,
  type Project,
  type Inventory,
  type Report,
} from "./api";
import { Viewport } from "./viewport";
import { Dialog, Inspector, Timeline, Tool, Range } from "./controls";
import { Character, type Options } from "./character";
import { Publish, type Collection } from "./publish";
import { BuildReview, type BuildView } from "./build-review";
import { Projects } from "./projects";
import { Outfits, worn } from "./outfits";
import { PlaybackPanel } from "./playback-panel";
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
import {
  ImportDetail,
  ImportProgress,
  FitProgress,
  type ImportOffer,
} from "./import-dialog";
import { Fitting, type ManualSetup } from "./fitting";
import { currentStack, type StackReport } from "./stack-check";
import { MaskEditor, CheckingCoverage } from "./mask-editor";
import { masksToReview, type Proposal } from "./coverage";
import {
  ViewportFeedback,
  CaptureProgress,
  FailureDialog,
  Property,
  ReferenceOverview,
  SaveSummary,
  type Failure,
} from "./wardrobe-dialogs";
import "./style.css";
import "./garment-library.css";
import "./workspace.css";

type Panel =
  | "outfits"
  | "publish"
  | "creator"
  | "fitPreset"
  | "refit"
  | "unreal"
  | "imported"
  | "body"
  | "clips"
  | "save"
  | "copy"
  | "new"
  | "workingCopy"
  | "discard"
  | "switchLayer"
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
  checkOutfit: "Checking outfit",
  solve: "Processing the garment",
  neckline: "Fitting the collar and straps",
  switch: "Fitting the wardrobe to another body",
  fabric: "Updating fabric movement",
  importCaptures: "Importing bodies and motion",
  save: "Saving your wardrobe",
  saveCopy: "Saving an editable copy",
};
function App() {
  const [data, setData] = useState<Session>(),
    [selected, select] = useState(""),
    [panel, show] = useState<Panel>(null);
  const [error, warn] = useState(""),
    [note, notify] = useState(""),
    [libraryWarning, listWarning] = useState(""),
    [busy, setBusy] = useState(""),
    [task, setTask] = useState({ stage: "", count: 0 });
  const [source, setSource] = useState<Project>(),
    [inventory, setInventory] = useState<Inventory>();
  const [copyOffer, offerCopy] = useState<ImportOffer>();
  const [fitJob, setFitJob] = useState<{ name: string; action: Action }>();
  const [fittedItem, showFitResult] = useState<Piece>();
  const [imported, showImported] = useState<Piece[]>();
  const [adding, setAdding] = useState<Action>();
  const [build, setBuild] = useState<BuildView>();
  const [collection, setCollection] = useState<Collection>();
  const [options, setOptions] = useState<Options>();
  const [transferFailure, setTransferFailure] = useState<{
    id: string;
    detail: string;
  }>();
  const [scan, setScan] = useState<{
    id: unknown;
    value: Report;
    revision: number;
  }>();
  const [outfitCheck, setOutfitCheck] = useState<StackReport>();
  const [issue, fail] = useState<Failure>();
  const [saveFolder, locate] = useState<string>();
  const [skipRefresh, skip] = useState(false);
  const [capturing, setCapture] = useState("");
  const [draftPreset, setPreset] = useState("");
  const [query, filter] = useState(""),
    [name, setName] = useState("");
  const [body, reveal] = useState(true),
    [grid, toggleGrid] = useState(false),
    [wire, toggleWire] = useState(false),
    [hair, showHair] = useState(true),
    [tuckHair, setTuckHair] = useState(true),
    [grain, setGrain] = useState(true),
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
  const [expanded, expandWardrobe] = useState(false);
  const [libraryMode, browse] = useState<boolean | "save">(false);
  const browsing = !!libraryMode;
  const [appearance, inspectBody] = useState(false);
  useEffect(() => {
    if (browsing) inspectBody(false);
  }, [browsing]);
  const [feedbackHidden, hideFeedback] = useState(false);
  const [savedNotice, confirmSave] = useState<{
    copy: boolean;
    detail: string;
  }>();
  const [gpuError, setGpuError] = useState("");
  const [attempt, retry] = useState(0);
  const [spacing, setSpacing] = useState(false);
  const [mask, review] = useState<Proposal>();
  const [checkingCoverage, setCheckingCoverage] = useState(false);
  const [changedMasks, setChangedMasks] = useState(new Set<string>());
  const [setup, arrange] = useState<{
    id: string;
    added: boolean;
    adjust?: number;
  }>();
  const manualSetups = useRef(new Map<string, ManualSetup>());
  const brushing = data?.brushing;
  const [nextLayer, requestLayer] = useState<string>();
  const [removing, targetRemoval] = useState<string>();
  async function closeBrush(discard = false) {
    const id = refs.current.data?.brushing;
    if (!id) return true;
    return run({ type: "endBrush", id, discard }, refs.current.view);
  }
  const [focusBrush, setFocusBrush] = useState(true);
  const [brushPreview, previewBrush] = useState(false);
  const [fabricTarget, setFabricTarget] = useState<string>();
  const [playback, showPlayback] = useState(false);
  const [motionMismatch, setMotionMismatch] = useState(false);
  const [motionSource, setMotionSource] = useState<"project" | "stock">();
  const [initialTool, setInitialTool] = useState<"inflate" | "loosen" | "thaw">(
    "inflate",
  );
  function openBrush(id: string, tool: typeof initialTool = "inflate") {
    setInitialTool(tool);
    previewBrush(false);
    setFocusBrush(true);
    void run({ type: "beginBrush", id });
  }
  const scanPin = useRef<HTMLDivElement>(null);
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
    (!item.fit || data?.profile)
      ? setup
      : null;
  const editing = !!item?.visible && brushing === item.id;
  const painting = editing && !brushPreview;
  useEffect(() => {
    if (!view) return;
    let reference = view.time.reference;
    return view.watchTime((time) => {
      if (reference === time.reference) return;
      reference = time.reference;
      showPlayback(
        !reference && !refs.current.data?.brushing && !refs.current.fitting,
      );
    });
  }, [view]);
  useEffect(() => {
    if (panel !== "clips") {
      setMotionSource(undefined);
      setMotionMismatch(false);
    }
  }, [panel]);
  useEffect(
    () => showPlayback(false),
    [selected, editing, browsing, appearance],
  );
  useEffect(() => {
    view?.clearMark();
  }, [selected, view]);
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
    if (mask || fitting || selected !== isolated || !item?.visible) isolate("");
  }, [selected, fitting, item?.visible]);
  const resultLayer = useRef<string | undefined>(undefined);
  useEffect(() => {
    showFitResult((previous) =>
      previous?.id === selected ? previous : undefined,
    );
    if (resultLayer.current && selected !== resultLayer.current) {
      notify("");
      resultLayer.current = undefined;
    }
  }, [selected]);
  const refs = useRef({
    issue,
    data,
    selected,
    view,
    panel,
    fitting: fitting || mask,
  });
  refs.current = {
    issue,
    data,
    selected,
    view,
    panel,
    fitting: fitting || mask,
  };
  const send = (command: Action) =>
    dispatch(command, (warning, reply) => {
      // Some dialogs consume only the action result. Update recovered lists
      // before dismissing the warning, even when they skip setData(reply).
      if (libraryWarning || warning) {
        setData((previous) =>
          previous && previous.profile?.hash === reply.profile?.hash
            ? { ...previous, cards: reply.cards, clips: reply.clips }
            : previous,
        );
      }
      listWarning(warning);
    });
  async function run(action: Action, viewport = view) {
    if (running.current) return;
    warn("");
    notify("");
    setTransferFailure(undefined);
    hideFeedback(false);
    confirmSave(undefined);
    resultLayer.current =
      action.type === "solve" || action.type === "neckline"
        ? String(action.id)
        : undefined;
    if (action.type === "capture") {
      const request = action.request as { name: string };
      setCapture(request.name);
    }
    setCheckingCoverage(
      action.type === "reviewMask" && !!action.automatic && !action.fitted,
    );
    setBusy(action.type);
    if (action.type === "checkOutfit") setOutfitCheck(undefined);
    setTask({ stage: "", count: 0 });
    running.current = true;
    const before = refs.current;
    let dispatched = false;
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
      if (action.type === "add") setAdding(action);
      if (action.type === "tailor" && item)
        setFitJob({ name: item.name, action });
      let current = await send(action);
      setFitJob(undefined);
      if (action.type === "add") setAdding(undefined);
      dispatched = true;
      if (action.type === "checkOutfit") {
        setOutfitCheck(current.result as StackReport);
        return true;
      }
      if (action.type === "add" && !action.copy) {
        const options = current.result as {
          offer?: string;
          original?: boolean;
          geometry?: boolean;
          dense?: boolean;
          textures?: boolean;
          repair?: boolean;
        } | null;
        const offer = options?.offer;
        if (offer) {
          offerCopy({
            path: String(action.path),
            detail: offer,
            original: !!options?.original,
            geometry: options?.geometry ?? true,
            dense: !!options?.dense,
            textures: options?.textures ?? !options?.original,
            repair: !!options?.repair,
          });
          show("workingCopy");
          return false;
        }
      }
      if (action.type === "stage" || action.type === "report") {
        const response = current.result as BuildView;
        if (response) {
          const pending =
            build?.kind === "pending"
              ? build
              : build?.kind === "mismatch"
                ? build.pending
                : undefined;
          if (response.kind === "mismatch" && pending)
            setBuild({ ...response, pending });
          else if (response.kind === "review")
            setBuild({ ...response, paired: !!action.expected });
          else setBuild(response);
          show("unreal");
        }
        return true;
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
      if (
        outfitCheck &&
        (["open", "new", "start", "importProject", "wear"].includes(action.type) ||
          !currentStack(outfitCheck, current.profile?.hash, current.pieces))
      )
        setOutfitCheck(undefined);
      setChangedMasks((previous) =>
        masksToReview(previous, before.data, current, action),
      );
      // Reopening a saved position should also restore its selected type
      // and attachment. Discard these hints when a layer or rig is replaced.
      if (
        ["new", "open", "start", "importProject", "wear"].includes(
          action.type,
        ) ||
        (before.data?.profile &&
          before.data.profile.hash !== current.profile?.hash)
      ) {
        manualSetups.current.clear();
      } else {
        for (const id of manualSetups.current.keys()) {
          const piece = current.pieces.find((p) => p.id === id);
          if (
            !piece ||
            (action.type === "place" && !action.reset && action.id === id)
          )
            manualSetups.current.delete(id);
        }
      }
      setData(current);
      showFitResult(
        action.type === "tailor" && !action.placementOnly
          ? current.pieces.find(
              (p) => p.id === action.id && p.fit && p.weighted,
            )
          : undefined,
      );
      // BeginBrush only opens a history group. Syncing its unchanged mesh
      // would discard the reference marker before the first sculpt stroke.
      if (
        action.type === "beginBrush" &&
        !active &&
        viewport?.reviewFrame !== undefined &&
        current.brushing === action.id &&
        scan?.id === action.id &&
        current.pieces.find((p) => p.id === action.id)?.revision ===
          scan?.revision
      )
        return true;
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
        setScan({
          id: action.id,
          value: current.result as Report,
          revision: current.pieces.find((p) => p.id === action.id)!.revision,
        });
      else if (action.type === "solve" && scan?.id === action.id) {
        // Keep the old plot for comparison. Its markers must not be used on new geometry.
        viewport?.clearMark();
      } else if (
        ![
          "show",
          "rename",
          "save",
          "saveCopy",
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
      if (
        [
          "new",
          "open",
          "capture",
          "switch",
          "add",
          "tryOn",
          "importProject",
          "wear",
          "remove",
        ].includes(action.type)
      )
        inspectBody(false);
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
      if (action.type === "garments") {
        const beforeIds = new Set(before.data?.pieces.map((p) => p.id));
        const added = current.pieces.filter((p) => !beforeIds.has(p.id));
        showImported(added);
        show(added.length ? "imported" : null);
      }
      if (action.type === "save" || action.type === "saveCopy")
        confirmSave({
          copy: action.type === "saveCopy",
          detail: current.message,
        });
      else if (
        current.message &&
        !["publish", "exchange", "share"].includes(action.type) &&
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
          action.type === "setFabricResponse" ||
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
        next &&
        !current.pieces.at(-1)?.fit
      ) {
        browse(false);
        arrange({ id: next, added: true });
      }
      return true;
    } catch (e) {
      const detail = String(e);
      if (action.type === "add" && /import cancelled/i.test(detail))
        return false;
      if (
        !dispatched &&
        (action.type === "save" || action.type === "saveCopy") &&
        !/cancelled/i.test(detail)
      )
        fail({ kind: "save", copy: action.type === "saveCopy", detail });
      else if (
        !dispatched &&
        action.type === "open" &&
        /\.adwardrobe$/i.test(String(action.path))
      )
        fail({ kind: "open", path: String(action.path), detail });
      else if (
        !dispatched &&
        (action.type === "switch" || action.refit) &&
        /different body topology or bone order/i.test(detail)
      )
        fail({ kind: "refit", detail });
      else if (
        !dispatched &&
        action.type === "solve" &&
        action.mode === "transfer" &&
        before.data?.pieces.some(
          (p) => p.id === action.id && p.fit && !p.weighted,
        ) &&
        !/cancelled/i.test(detail)
      )
        setTransferFailure({ id: String(action.id), detail });
      else if (
        !dispatched &&
        action.type === "motion" &&
        /AD_PROFILE_MISMATCH|Clip belongs to (another profile|a different body)/i.test(
          detail,
        )
      ) {
        setMotionMismatch(true);
        show("clips");
      } else warn(detail);
    } finally {
      setFitJob(undefined);
      setAdding(undefined);
      setCheckingCoverage(false);
      setBusy("");
      setCapture("");
      running.current = false;
    }
  }
  const [refitTarget, setRefitTarget] = useState("");
  function guard(task: () => void, refitTarget = "") {
    if (refs.current.data?.dirty) {
      pending.current = task;
      setRefitTarget(refitTarget);
      show(refitTarget ? "refit" : "discard");
    } else task();
  }
  function createAction(action: Action) {
    if (action.type === "capture" || action.type === "importProject")
      guard(
        () => void run(action),
        action.refit
          ? (action.request as { name?: string } | undefined)?.name ||
              "Selected body"
          : "",
      );
    else void run(action);
  }
  function open(path: string) {
    if (/\.uproject$/i.test(path))
      void run({ type: "inspect", path }, refs.current.view);
    else if (/\.(obj|fbx|glb|gltf)$/i.test(path))
      void run({ type: "add", path }, refs.current.view);
    else if (/\.json$/i.test(path))
      void run({ type: "motion", path }, refs.current.view);
    else if (/\.(adwardrobe|assdrip)$/i.test(path))
      guard(() => void run({ type: "open", path }, refs.current.view));
    else fail({ kind: "unsupported" });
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
  async function chooseEngine() {
    try {
      const installation = await pick("engine");
      if (installation) await run({ type: "presets", installation });
    } catch (e) {
      warn(String(e));
    }
  }
  function requestSave(copy = false) {
    locate(undefined);
    if (copy || !refs.current.data?.saved) show(copy ? "copy" : "save");
    else void save();
  }
  async function chooseDestination() {
    try {
      return await pick("wardrobe");
    } catch (e) {
      warn(String(e));
      return null;
    }
  }
  async function save(copy = false, destination?: string) {
    const folder =
      destination ??
      (copy || !refs.current.data?.saved ? await chooseDestination() : null);
    if (!folder && (copy || !refs.current.data?.saved)) return;
    return run({ type: copy ? "saveCopy" : "save", folder }, refs.current.view);
  }
  async function retryIssue(issue: Failure) {
    fail(undefined);
    if (issue.kind === "unsupported") return choose("browse");
    if (issue.kind === "open") return open(issue.path);
    if (issue.kind === "refit") return show("body");
    const next = pending.current;
    const dest = await chooseDestination();
    if (!dest || !(await save(issue.copy, dest))) return;
    const proceed =
      refs.current.panel === "discard" || refs.current.panel === "refit";
    show(null);
    if (proceed && next === pending.current) next();
  }
  function history(redo: boolean) {
    const { selected: id, view } = refs.current;
    const piece = refs.current.data?.pieces.find((p) => p.id === id);
    if (piece && (redo ? piece.canRedo : piece.canUndo) !== false)
      void run({ type: "history", id, redo }, view);
  }
  useEffect(() => {
    let viewport: Viewport | undefined;
    try {
      viewport = new Viewport(canvas.current!, scanPin.current!);
      viewport.onLayerProblem = (problem) =>
        warn("Could not preview layer spacing. " + problem);
      viewport.onSpacing = setSpacing;
      setView(viewport);
    } catch (e) {
      setGpuError(String(e));
    }
    // A renderer retry must not reopen the file, discard edits or repeat startup IPC.
    if (!refs.current.data) void run({ type: "start" }, viewport);
    else if (viewport)
      void viewport.sync(refs.current.data).catch((e) => warn(String(e)));
    const win = getCurrentWindow();
    const drag = win.onDragDropEvent((e) => {
      if (
        !refs.current.fitting &&
        refs.current.panel !== "workingCopy" &&
        refs.current.panel !== "imported" &&
        !refs.current.issue &&
        !running.current &&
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
        refs.current.issue ||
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
        viewport?.toggle();
      }
      if (e.key === "Escape" && !e.defaultPrevented) browse(false);
      if (e.code === "Home") viewport?.frame(undefined, 0);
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
      if (e.key.toLowerCase() === "f") viewport?.frame(refs.current.selected);
      if (e.ctrlKey) {
        if (shortcut(e, "s")) {
          e.preventDefault();
          requestSave(e.shiftKey);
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
      viewport?.dispose();
    };
  }, [attempt]);
  useEffect(() => {
    view?.settings(body, grid, wire, light, hair, tuckHair, grain);
  }, [body, grid, wire, light, hair, tuckHair, grain, view]);
  useEffect(() => {
    if (!busy || quickAction(busy)) return;
    let alive = true;
    const interval = setInterval(
      () =>
        void progress().then((t) => {
          if (alive) setTask(t);
        }),
      busy === "add" || busy === "tailor" || busy === "adjustFit" ? 120 : 500,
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
  }, [note, details, error, libraryWarning]);
  useEffect(() => expand(false), [note]);
  const status = (
    <>
      {busy &&
        !fitJob &&
        !adding &&
        !checkingCoverage &&
        !quickAction(busy) && (
          <div className="notice row" role="status" aria-live="polite">
            <Spinner />
            <span className="noticeText">
              {task.stage || jobs[busy] || "Working"}
              {task.count > 0 ? " · " + task.count : ""}
            </span>
            {[
              "index",
              "reconnect",
              "scan",
              "checkOutfit",
              "solve",
              "tailor",
              "adjustFit",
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
              "saveCopy",
            ].includes(busy) && (
              <Button
                size="sm"
                variant="secondary"
                onPress={() => void cancel()}
              >
                Cancel
              </Button>
            )}
          </div>
        )}
      {(error || note || libraryWarning) && (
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
            {libraryWarning && (
              <>
                {(error || note) && <br />}
                {libraryWarning}
              </>
            )}
          </span>
          <Tool
            label="Dismiss"
            onPress={() => {
              warn("");
              notify("");
              listWarning("");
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
  const removeIndex = items.findIndex((p) => p.id === removing);
  const victim = items[removeIndex];
  const requested = items.find((p) => p.id === nextLayer);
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
  const title = data?.name || "New wardrobe";
  const choosingPreset = panel === "creator" || panel === "fitPreset";
  const creating = choosingPreset && !!options?.names.length;
  useEffect(() => {
    if (panel !== "body") skip(false);
  }, [panel]);
  const welcome = !creating && !data?.profile && !items.length;
  const locked = !!(mask || fitting || busy || creating || gpuError);
  const [picked, pickCard] = useState("");
  const [customName, toggleName] = useState(false);
  const legacy =
    panel === "body" && data?.profile?.canRefreshAppearance && !skipRefresh;
  const displaySettings =
    settings &&
    !editing &&
    !mask &&
    !fitting &&
    !creating &&
    !welcome &&
    !browsing;
  const hidden =
    !!data?.profile &&
    !body &&
    !items.some((p) => p.visible) &&
    !editing &&
    !browsing &&
    !appearance;
  const playbackAvailable =
    !browsing &&
    !appearance &&
    !displaySettings &&
    !editing &&
    !hidden &&
    (!item || fabricTarget === item.id);
  const standardPanel =
    panel &&
    panel !== "publish" &&
    panel !== "unreal" &&
    panel !== "imported" &&
    panel !== "clips" &&
    panel !== "outfits" &&
    panel !== "workingCopy";
  const playbackActive = playback && playbackAvailable && !!view;
  const visibility = (
    <>
      <Switch isSelected={body} onChange={reveal}>
        Show body
      </Switch>
      {data?.profile?.hair && (
        <>
          <Switch isSelected={hair} onChange={showHair}>
            Hair and facial hair
          </Switch>
          {hair && items.some((p) => p.visible && p.weighted) && (
            <Switch isSelected={tuckHair} onChange={setTuckHair}>
              Tuck hair under hats
            </Switch>
          )}
        </>
      )}
    </>
  );
  const lighting = (
    <>
      <h3>Lighting</h3>
      <div className="measure">
        <div className="measureField">
          <span>Key light</span>
          <output>{Math.round(light * 20)}%</output>
        </div>
        <Range
          label="Key light"
          value={light}
          min={0}
          max={5}
          step={0.05}
          change={expose}
        />
      </div>
    </>
  );
  const cardChoice =
    cards.find(
      (c) =>
        c.hash === picked &&
        (panel !== "body" || c.hash !== data?.profile?.hash),
    ) ?? cards.find((c) => panel !== "body" || c.hash !== data?.profile?.hash);
  return (
    <main
      className={
        "editor" +
        (welcome ? " welcome" : creating ? " creating" : "") +
        (fitting
          ? " setup withLayers"
          : mask
            ? " setup"
            : browsing
              ? " browsing"
              : "")
      }
    >
      <WindowBar onError={warn}>
        <div className="brand">
          <picture>
            <source media="(resolution: 1dppx)" srcSet={wordmark1x} />
            <img
              src={wordmark}
              width="96"
              height="16"
              alt="AssDrip"
              draggable={false}
            />
          </picture>
        </div>
        <div className="divider" />
        <div className="row gap fileTools">
          <Tool
            disabled={locked}
            label="New character"
            onPress={() => show("new")}
          >
            <FilePlus2 />
          </Tool>
          <Tool
            disabled={locked}
            label="Open wardrobe or Unreal project (Ctrl+O)"
            onPress={() => void choose("open")}
          >
            <FolderOpen />
          </Tool>
          <Tool
            disabled={locked || welcome}
            label="Save wardrobe (Ctrl+S)"
            onPress={() => requestSave()}
          >
            <Save />
          </Tool>
          <Tool
            disabled={locked || welcome}
            label="Save an editable copy with the body and available preview textures"
            onPress={() => requestSave(true)}
          >
            <Copy />
          </Tool>
          <button
            type="button"
            className="moreFiles"
            aria-label="More file actions"
            popoverTarget="fileActions"
          >
            <Ellipsis />
          </button>
          <div
            className="fileActions"
            id="fileActions"
            popover="auto"
            onClick={(e) => e.currentTarget.hidePopover()}
          >
            <Button
              size="sm"
              variant="ghost"
              isDisabled={locked}
              onPress={() => show("new")}
            >
              <FilePlus2 />
              New character
            </Button>
            <Button
              size="sm"
              variant="ghost"
              isDisabled={locked || welcome}
              onPress={() => requestSave(true)}
            >
              <Copy />
              Save a copy
            </Button>
          </div>
          <div className="divider" />
          <Tool
            label="Undo"
            disabled={locked || !item || editing || item.canUndo === false}
            onPress={() => history(false)}
          >
            <Undo2 />
          </Tool>
          <Tool
            label="Redo"
            disabled={locked || !item || editing || item.canRedo === false}
            onPress={() => history(true)}
          >
            <Redo2 />
          </Tool>
        </div>
        <div className="divider" />
        <div className="crumb">
          <span>Wardrobe</span>
          <ChevronRight />
          <strong>{creating ? "Create character" : title}</strong>
          {data?.dirty && <i aria-label="Unsaved changes" />}
        </div>
        <div className="spacer" />
        <Tooltip content="Export">
          <Button
            className="compactAction"
            aria-label="Export"
            size="sm"
            variant="secondary"
            isDisabled={!data?.profile || locked}
            onPress={() => {
              setCollection(undefined);
              show("publish");
              if (!options && data?.profile?.project)
                void run({ type: "presets", installation: null });
            }}
          >
            <FolderOutput />
            <span>Export</span>
          </Button>
        </Tooltip>
        <Tooltip content="Unreal Engine">
          <Button
            className="compactAction"
            aria-label="Unreal Engine"
            size="sm"
            variant="secondary"
            isDisabled={locked}
            onPress={() => show("unreal")}
          >
            <Box />
            <span>Unreal Engine</span>
          </Button>
        </Tooltip>
        <Button
          size="sm"
          isDisabled={locked}
          onPress={() => void choose("garment")}
        >
          <Plus />
          Add garment
        </Button>
      </WindowBar>
      {!welcome && (
        <aside
          className="left"
          inert={creating}
          data-expanded={expanded}
          data-editing={editing}
        >
          <div className="railToggle">
            <Tool
              label={expanded ? "Collapse wardrobe" : "Expand wardrobe"}
              onPress={() => expandWardrobe(!expanded)}
            >
              {expanded ? <PanelLeftClose /> : <PanelLeftOpen />}
            </Tool>
          </div>
          <div className="rail">
            <Tool
              label="Change body"
              disabled={locked}
              onPress={() => show("body")}
            >
              <UserRound />
            </Tool>
            <Tool label="Layers" onPress={() => expandWardrobe(true)}>
              <Layers3 />
            </Tool>
            <Tool
              label="Add garment"
              disabled={locked}
              onPress={() => void choose("garment")}
            >
              <Plus />
            </Tool>
            <Tool
              label={body ? "Hide body" : "Show body"}
              onPress={() => reveal(!body)}
            >
              {body ? <Eye /> : <EyeOff />}
            </Tool>
            {item && (
              <button
                className="railItem"
                aria-label={"Show " + item.name + " in wardrobe"}
                onClick={() => expandWardrobe(true)}
              >
                <LayerThumb piece={item} view={view} ready={!busy} />
              </button>
            )}
            <div className="spacer" />
            <Tool
              label="My garments"
              disabled={locked}
              active={browsing}
              onPress={() => {
                void closeBrush();
                inspectBody(false);
                browse(!browsing);
              }}
            >
              <Rows3 />
            </Tool>
            <Tool
              label="Motion library"
              disabled={locked}
              onPress={() => show("clips")}
            >
              <Activity />
            </Tool>
          </div>
          <div className="section characterCard">
            <div className="row between">
              <h2>Character</h2>
              <Tool
                disabled={locked}
                label="New character"
                onPress={() => show("new")}
              >
                <Plus />
              </Tool>
            </div>
            <Button
              className="person"
              isDisabled={locked}
              variant="secondary"
              onPress={() => show("body")}
            >
              <UserRound className="compactPerson" />
              {!creating && (portrait || !items.length) ? (
                <div className="portrait">
                  {portrait ? (
                    <img src={"data:image/png;base64," + portrait} alt="" />
                  ) : (
                    <UserRound />
                  )}
                </div>
              ) : null}
              <div className="grow">
                <strong>
                  {creating
                    ? draftPreset || options?.names[0]
                    : data?.profile
                      ? title
                      : "Choose a body"}
                </strong>
                <small>
                  {creating
                    ? "Preset preview"
                    : data?.profile
                      ? reference
                        ? "FBX reference"
                        : "MetaHuman"
                      : "Open body library"}
                </small>
              </div>
              <ChevronDown />
            </Button>
            <div
              className={
                "row between bodyControls" +
                (item && !appearance ? " secondaryAppearance" : "")
              }
            >
              <span className="row subtle bodyType">
                <PersonStanding />
                {bodyLabel}
              </span>
              {data?.profile && (
                <Tool
                  label="Appearance"
                  active={appearance}
                  disabled={locked || editing}
                  onPress={() => {
                    adjust(false);
                    if (!appearance) {
                      browse(false);
                      view?.frameHead();
                    } else view?.frame(undefined, 0);
                    inspectBody(!appearance);
                  }}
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
          <div className="section shelf">
            <div className="row between">
              <h2>
                Layers <span className="quantity">{items.length}</span>
              </h2>
              {!fitting && !mask && (
                <Tool
                  label="Add garment"
                  onPress={() => void choose("garment")}
                >
                  <Plus />
                </Tool>
              )}
            </div>
            {items.length > 1 && (
              <div
                className="row layerSummary"
                title="Outer layers first · Drag to reorder"
              >
                {!mask && !fitting && (
                  <Button
                    size="sm"
                    className="outfitPicker"
                    variant="ghost"
                    isDisabled={!!busy}
                    onPress={() => show("outfits")}
                  >
                    <Layers3 />
                    <span>{currentOutfit?.name ?? "Outfits"}</span>
                    <ChevronRight />
                  </Button>
                )}
                <Button
                  size="sm"
                  className="spacingToggle"
                  isDisabled={painting || !!mask}
                  variant="ghost"
                  aria-pressed={separate}
                  aria-busy={separate && spacing}
                  onPress={() => {
                    view?.layering(!separate);
                    layering(!separate);
                  }}
                >
                  {spacing && separate && !painting ? (
                    <Spinner />
                  ) : painting ? (
                    "Editing source"
                  ) : separate ? (
                    "Spacing on"
                  ) : (
                    "Spacing off"
                  )}
                </Button>
              </div>
            )}
            {!mask &&
              !fitting &&
              data?.profile &&
              items.length > 1 &&
              items.some((p) => p.visible && !p.weighted) && (
                <Button
                  size="sm"
                  variant="secondary"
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
            {(items.length > 4 || !!query) && (
              <Input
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
                aria-label="Search wardrobe"
                placeholder="Search wardrobe"
              />
            )}
            <div className="pieces">
              {items.length > 0 && !shown.length && (
                <div className="searchMiss">
                  <div className="infoBox">
                    <Info />
                    <div>
                      <strong>No layers found</strong>
                      <small>Try a different layer name.</small>
                    </div>
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    onPress={() => filter("")}
                  >
                    <X />
                    Clear search
                  </Button>
                </div>
              )}
              {shown.map((p) => (
                <LayerCard
                  key={p.id}
                  id={p.id}
                  selected={p.id === selected}
                  enabled={items.length > 1 && !busy && !mask}
                  reserveGrip={items.length > 1}
                  move={(target) => {
                    void run({ type: "reorder", id: p.id, target });
                  }}
                >
                  <button
                    type="button"
                    className="layer-main row"
                    disabled={!!busy}
                    onClick={async () => {
                      adjust(false);
                      inspectBody(false);
                      showPlayback(false);
                      if (p.visible && !editing) view?.highlight(p.id);
                      if (mask || fitting || selected === p.id) return;
                      if (editing && (item?.canUndo || item?.canRedo)) {
                        requestLayer(p.id);
                        show("switchLayer");
                        return;
                      }
                      if (editing && !(await closeBrush())) return;
                      select(p.id);
                    }}
                  >
                    <span className="layerPreview">
                      <LayerThumb piece={p} view={view} ready={!busy} />
                    </span>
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
                    disabled={!!mask || !!busy || fitting?.id === p.id}
                    onPress={() =>
                      void run({ type: "show", id: p.id, visible: !p.visible })
                    }
                  >
                    {p.visible ? <Eye /> : <EyeOff />}
                  </Tool>
                  <Tool
                    label={"Remove " + p.name}
                    disabled={!!mask || !!busy}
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
                  <span className="tileIcon">
                    <Shirt />
                  </span>
                  <strong>Dress your character</strong>
                  <small>
                    Drop an OBJ, FBX, glTF or GLB into the viewport.
                  </small>
                  <Button
                    variant="secondary"
                    size="sm"
                    onPress={() => void choose("garment")}
                  >
                    <FolderOpen /> Choose a garment
                  </Button>
                </div>
              )}
            </div>
          </div>
          {!fitting && !mask && (
            <div className="leftBottom">
              <Button
                size="sm"
                variant={browsing ? "secondary" : "ghost"}
                aria-label="My garments"
                aria-keyshortcuts="G"
                aria-pressed={browsing}
                isDisabled={!!busy}
                onPress={() => {
                  void closeBrush();
                  inspectBody(false);
                  browse(!browsing);
                }}
              >
                <Rows3 /> My garments <kbd>G</kbd>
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
      <section className="stage" inert={creating}>
        <canvas ref={canvas} aria-label="Garment fitting viewport" />
        <div ref={scanPin} hidden className="scanLocation">
          <span>
            <MapPin />
            <span />
          </span>
        </div>
        <span className="viewName">
          <Box /> Perspective
        </span>
        <button className="frontView" onClick={() => view?.frame(undefined, 0)}>
          <Axis3D /> Front <kbd>Home</kbd>
        </button>
        <div className="camera">
          <Tool
            label="Frame character (Home)"
            onPress={() => view?.frame(undefined, 0)}
          >
            <Maximize />
          </Tool>
          <Tool
            label="Frame selection (F)"
            disabled={!item}
            onPress={() => view?.frame(selected)}
          >
            <Focus />
          </Tool>
          <span className="divider" />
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
        {settings && !displaySettings && (
          <div className="lighting">
            <div className="row between">
              <small>Key light</small>
              {item?.visible && !fitting && !mask && (
                <Tool
                  active={!!isolated}
                  label={isolated ? "Exit isolation (Esc)" : "Isolate garment"}
                  onPress={() => isolate(isolated ? "" : item.id)}
                >
                  <Shirt />
                </Tool>
              )}
            </div>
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
        {gpuError ? (
          feedbackHidden ? (
            <Button
              className="retryViewport"
              variant="secondary"
              isDisabled={!!busy}
              onPress={() => hideFeedback(false)}
            >
              Viewport unavailable
            </Button>
          ) : (
            <ViewportFeedback
              kind="gpu"
              error={gpuError}
              busy={!!busy}
              dismiss={() => hideFeedback(true)}
              retry={() => {
                setGpuError("");
                retry((n) => n + 1);
              }}
            />
          )
        ) : (
          !feedbackHidden &&
          !panel &&
          !error &&
          (busy === "start" && data?.profile ? (
            <ViewportFeedback
              kind="loading"
              name={title}
              dismiss={() => hideFeedback(true)}
            />
          ) : (
            !busy &&
            savedNotice && (
              <ViewportFeedback
                kind="saved"
                {...savedNotice}
                name={title}
                dismiss={() => confirmSave(undefined)}
              />
            )
          ))
        )}
        {welcome && !gpuError && busy === "start" && (
          <div className="onboard" role="status">
            <span className="tileIcon">
              <Spinner />
            </span>
            <h1>Opening your workspace</h1>
            <p>Loading the local character library and viewport.</p>
            <Progress aria-label="Opening your workspace" isIndeterminate />
          </div>
        )}
        {welcome && !gpuError && (!busy || capturing) && (
          <div className="onboard">
            <span className="tileIcon">
              <Shirt />
            </span>
            <h1>Start a wardrobe</h1>
            <p>
              {starter
                ? "Create " +
                  starter +
                  " from your installed MetaHuman data, or choose another character."
                : "Choose a MetaHuman, open an Unreal project or drop a garment into the viewport."}
            </p>
            <div className="row startActions">
              {starter && (
                <Button
                  onPress={() =>
                    createAction({
                      type: "capture",
                      request: { preset: starter, name: starter },
                    })
                  }
                >
                  <UserRoundPlus />
                  Start with {starter}
                </Button>
              )}
              <Button
                variant={starter ? "secondary" : "primary"}
                onPress={() => show("new")}
              >
                <Users />
                {starter ? "All characters" : "New character"}
              </Button>
              <Button variant="secondary" onPress={() => show("unreal")}>
                <Box /> Unreal Engine
              </Button>
            </div>
            <button className="dropArea" onClick={() => void choose("garment")}>
              <FileUp /> Drop OBJ, FBX, glTF or GLB here
            </button>
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void choose("open")}
            >
              <FolderOpen /> Open wardrobe or Unreal project <kbd>Ctrl O</kbd>
            </Button>
          </div>
        )}
        {!panel && busy !== "start" && busy !== "scan" && !capturing && (
          <div className="overlay">{status}</div>
        )}
        <div className="viewLabel">
          <Mouse />
          <span>
            {mask || fitting || (item && !item.fit && !editing && !isolated)
              ? "Alt + drag to orbit · Scroll to zoom · Right drag to pan"
              : editing && brushPreview
                ? "Outfit preview · Drag to orbit · V to resume brushing"
                : isolated
                  ? "Isolated · Esc to return"
                  : painting
                    ? "Drag to paint     ·     Alt to orbit     ·     [  ]  Radius     ·     V  Preview"
                    : "Drag to orbit     ·     Scroll to zoom     ·     Right drag to pan"}
          </span>
          <button disabled={!item} onClick={() => view?.frame(selected)}>
            <kbd>F</kbd> Frame selection
          </button>
          {painting && (
            <>
              <span className="compactHints">Alt · Orbit</span>
              <span className="compactHints">
                <Radius />[ ] Radius
              </span>
            </>
          )}
        </div>
      </section>
      {!welcome &&
        !creating &&
        (mask && view && item ? (
          <MaskEditor
            view={view}
            item={item}
            proposal={mask}
            clip={data?.clip}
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
            hair={
              data?.profile?.hair && hair
                ? { tuck: tuckHair, change: setTuckHair }
                : undefined
            }
            unfreeze={() => {
              arrange(undefined);
              openBrush(item.id, "thaw");
            }}
            key={item.id}
            item={item}
            view={view}
            pieces={items}
            busy={!!busy}
            added={fitting.added}
            chooseCharacter={data?.profile ? undefined : () => {
              arrange(undefined);
              show("body");
            }}
            arms={data?.profile?.arms}
            bones={data?.profile?.boneNames ?? []}
            positions={data?.profile?.jointPositions}
            clipName={item.weighted ? data?.clip?.name : undefined}
            run={run}
            saved={item.fit ? undefined : manualSetups.current.get(item.id)}
            finish={async (a, saved) => {
              if (!a || (await run(a))) {
                if (saved) manualSetups.current.set(item.id, saved);
                arrange(undefined);
              }
            }}
          />
        ) : (
          <>
            {displaySettings && (
              <aside className="right dock">
                <PanelHeading
                  icon={<Sun />}
                  title="View settings"
                  subtitle="Viewport  /  Display"
                >
                  <Tool label="Close settings" onPress={() => adjust(false)}>
                    <X />
                  </Tool>
                </PanelHeading>
                <div className="panelScroll displayPanel">
                  <div className="row gap equal">
                    <Button
                      variant="secondary"
                      onPress={() => view?.frame(undefined, 0)}
                    >
                      Frame body
                    </Button>
                    <Button
                      variant="secondary"
                      isDisabled={!item}
                      onPress={() => view?.frame(selected)}
                    >
                      Frame layer
                    </Button>
                  </div>
                  <div className="keyPair">
                    <kbd>Home</kbd>
                    <span>Character</span>
                    <kbd>F</kbd>Selection
                  </div>
                  <hr />
                  <h3>Display</h3>
                  <Switch isSelected={grid} onChange={toggleGrid}>
                    Ground grid
                  </Switch>
                  <Switch isSelected={wire} onChange={toggleWire}>
                    Wireframe
                  </Switch>
                  {visibility}
                  {view?.hasGrain() && (
                    <>
                      <Switch isSelected={grain} onChange={setGrain}>
                        Recover fabric detail in folds
                      </Switch>
                      <small>
                        Motion preview uses a sample of the same material in
                        dark folds. Source textures and exports stay unchanged.
                      </small>
                    </>
                  )}
                  {lighting}
                  <div className="keyPair">
                    <kbd>Drag</kbd>
                    <span>Orbit</span>
                    <kbd>Scroll</kbd>Zoom
                  </div>
                  <div className="keyPair">
                    <kbd>Right drag</kbd>
                    <span>Pan</span>
                  </div>
                </div>
                <div className="panelFooter">
                  <Button onPress={() => adjust(false)}>
                    Back to inspector
                  </Button>
                </div>
              </aside>
            )}
            {hidden && !displaySettings && (
              <aside className="right dock">
                <PanelHeading
                  icon={<SlidersHorizontal />}
                  title="Inspector"
                  subtitle={title + "  /  Body hidden"}
                />
                <div className="panelScroll displayPanel">
                  <div className="row hiddenSummary">
                    <Badge tone="neutral">Hidden</Badge>
                    <small>0 visible layers</small>
                  </div>
                  <div className="infoBox caution">
                    <CircleAlert />
                    <span>
                      The body and all garments are hidden. Show the body to see
                      the character again.
                    </span>
                  </div>
                  {visibility}
                </div>
                <div className="panelFooter">
                  <Button onPress={() => reveal(true)}>
                    <Eye />
                    Show body
                  </Button>
                </div>
              </aside>
            )}
            {appearance && data?.profile ? (
              <aside className="right dock" hidden={displaySettings}>
                <PanelHeading
                  icon={<UserRound />}
                  title="Appearance"
                  subtitle={title + "  /  " + bodyLabel}
                >
                  <Tool
                    label="Back to inspector"
                    onPress={() => {
                      view?.frame();
                      inspectBody(false);
                    }}
                  >
                    <Ellipsis />
                  </Tool>
                </PanelHeading>
                <div className="panelScroll displayPanel">
                  <Button
                    variant="secondary"
                    className="person"
                    onPress={() => show("body")}
                  >
                    <span className="portrait">
                      {portrait ? (
                        <img alt="" src={"data:image/png;base64," + portrait} />
                      ) : (
                        <UserRound />
                      )}
                    </span>
                    <span className="grow">
                      <strong>{title}</strong>
                      <small>Library appearance</small>
                    </span>
                    <Check />
                  </Button>
                  <h3>Preview</h3>
                  {visibility}
                  {data.profile.hair &&
                    (hair ? (
                      <>
                        <Property label="Groom">Attached</Property>
                        <div className="row dialogItem">
                          <span className="portrait">
                            {portrait ? (
                              <img
                                alt=""
                                src={"data:image/png;base64," + portrait}
                              />
                            ) : (
                              <UserRound />
                            )}
                          </span>
                          <span className="grow">
                            <strong>Hair and facial hair</strong>
                            <small>Groom preview</small>
                          </span>
                          <Tool
                            label="Hide groom"
                            onPress={() => showHair(false)}
                          >
                            <Eye />
                          </Tool>
                        </div>
                        <hr />
                      </>
                    ) : (
                      <div className="infoBox">
                        <Info />
                        <span>
                          The groom stays attached. Turn hair back on to preview
                          it.
                        </span>
                      </div>
                    ))}
                  {lighting}
                  {(!data.profile.hair || hair) && (
                    <p>Visibility changes affect only the viewport.</p>
                  )}
                </div>
                <div className="panelFooter">
                  <Button
                    onPress={() => {
                      view?.frame();
                      inspectBody(false);
                    }}
                  >
                    Frame character
                  </Button>
                </div>
              </aside>
            ) : browsing ? (
              <GarmentLibrary
                key={String(libraryMode)}
                initialSave={libraryMode === "save"}
                item={item}
                view={view}
                profile={data?.profile ?? undefined}
                busy={!!busy}
                run={run}
                close={() => browse(false)}
                add={() => void choose("garment")}
              />
            ) : (
              <aside
                className={editing ? "right dock editing" : "right dock"}
                hidden={displaySettings || hidden || playbackActive}
              >
                {item && editing ? (
                  <BrushPanel
                    initialTool={initialTool}
                    stage={canvas.current?.parentElement}
                    key={item.id}
                    item={item}
                    view={view}
                    enabled={!busy && !panel}
                    preview={brushPreview}
                    previewBrush={previewBrush}
                    spacing={separate && spacing}
                    chooseMotion={() => show("clips")}
                    clip={data?.clip}
                    visibleLayers={
                      isolated ? 1 : items.filter((p) => p.visible).length
                    }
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
                    justFitted={item === fittedItem}
                    fitCheck={item === fittedItem ? data?.result : undefined}
                    dismissFit={() => showFitResult(undefined)}
                    coverageChanged={changedMasks.has(item.id)}
                    key={item.id}
                    adjust={() =>
                      arrange({
                        id: item.id,
                        added: false,
                        adjust: item.fit ? item.revision : undefined,
                      })
                    }
                    isolated={!!isolated}
                    toggleIsolation={() => isolate(isolated ? "" : item.id)}
                    remove={() => {
                      targetRemoval(item.id);
                      show("remove");
                    }}
                    saveCopy={() => browse("save")}
                    canFit={!!data?.profile}
                    toggleSpacing={() => {
                      view?.layering(!separate);
                      layering(!separate);
                    }}
                    pieces={items}
                    previewSpacing={separate}
                    view={view}
                    motion={data?.clip}
                    fabricTarget={setFabricTarget}
                    brush={() => openBrush(item.id)}
                    enabled={!busy && !panel}
                    item={item}
                    run={run}
                    transferFailure={
                      transferFailure?.id === item.id
                        ? transferFailure.detail
                        : undefined
                    }
                    clearFailure={() => setTransferFailure(undefined)}
                    report={scan?.id === item.id ? scan.value : undefined}
                    stale={
                      scan?.id === item.id && scan.revision !== item.revision
                    }
                    scanProgress={busy === "scan" ? task.count : undefined}
                    stackStatus={{
                      profile: data?.profile?.hash,
                      report: outfitCheck,
                      running: busy === "checkOutfit",
                      spacing,
                    }}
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
                ) : reference ? (
                  <ReferenceOverview
                    name={title}
                    change={() => show("body")}
                    add={() => void choose("garment")}
                  />
                ) : (
                  <>
                    <PanelHeading
                      icon={<SlidersHorizontal />}
                      title="Inspector"
                      subtitle="Character overview"
                    >
                      <Tool label="Change body" onPress={() => show("body")}>
                        <Ellipsis />
                      </Tool>
                    </PanelHeading>
                    <div className="panelScroll overview">
                      <Button
                        className="person"
                        variant="secondary"
                        onPress={() => show("body")}
                      >
                        <span className="portrait">
                          {portrait ? (
                            <img
                              alt=""
                              src={"data:image/png;base64," + portrait}
                            />
                          ) : (
                            <UserRound />
                          )}
                        </span>
                        <span className="grow">
                          <strong>{title}</strong>
                          <small>
                            {reference ? "Reference" : "MetaHuman"} ·{" "}
                            {bodyLabel}
                          </small>
                        </span>
                        <ChevronDown />
                      </Button>
                      {data?.profile && (
                        <>
                          <h3>Body mesh</h3>
                          <dl>
                            <div>
                              <dt>Faces</dt>
                              <dd>{data.profile.faces.toLocaleString("en")}</dd>
                            </div>
                            <div>
                              <dt>Bones</dt>
                              <dd>{data.profile.bones}</dd>
                            </div>
                            {data.profile.hair && (
                              <div>
                                <dt>Hair and facial hair</dt>
                                <dd>
                                  <button
                                    className={hair ? "ok" : ""}
                                    onClick={() => showHair(!hair)}
                                  >
                                    {hair ? "Visible" : "Hidden"}
                                  </button>
                                </dd>
                              </div>
                            )}
                          </dl>
                        </>
                      )}
                      <h3>Current motion</h3>
                      <PanelAction
                        icon={<Activity />}
                        title={data?.clip?.name ?? "Choose motion"}
                        subtitle={
                          data?.clip
                            ? data.clip.frames +
                              " frames · " +
                              data.clip.fps.toFixed(0) +
                              " fps"
                            : "Open motion library"
                        }
                        onPress={() => show("clips")}
                      />
                      <hr />
                      <h3>Garment controls</h3>
                      <p>
                        Select a layer to adjust its placement, fit and skin
                        weights. Add a garment to get started.
                      </p>
                    </div>
                    <div className="panelFooter">
                      <Button isDisabled={!!busy} onPress={() => browse(true)}>
                        My garments
                      </Button>
                    </div>
                  </>
                )}
              </aside>
            )}
            {playbackActive && (
              <aside className="right dock playbackPanel">
                <PlaybackPanel
                  view={view}
                  clip={data?.clip}
                  layer={item}
                  title={title}
                  enabled={!locked && !panel}
                  connected={!!data?.profile?.project}
                  close={() => showPlayback(false)}
                  choose={(source) => {
                    setMotionSource(source);
                    show("clips");
                  }}
                  open={() => void choose("motion")}
                  run={run}
                />
              </aside>
            )}
          </>
        ))}
      {creating && (
        <Character
          status={status}
          busy={!!busy}
          options={options!}
          onPreset={setPreset}
          chooseEngine={chooseEngine}
          name={panel === "creator" ? name : ""}
          refit={panel === "fitPreset"}
          run={createAction}
          back={() => show(panel === "creator" ? "new" : "body")}
        />
      )}
      {!welcome && (
        <Timeline
          view={view}
          clip={creating ? null : data?.clip}
          hasGarments={items.length > 0}
          chooseMotion={() =>
            playbackAvailable && !playback ? showPlayback(true) : show("clips")
          }
          hasFabric={items.some((piece) => piece.visible && piece.movement)}
          setupFabric={
            !displaySettings && item && fabricTarget === item.id
              ? () => openBrush(item.id, "loosen")
              : undefined
          }
          choose={() => show("clips")}
          disabled={locked}
        />
      )}
      {checkingCoverage && data?.clip && item && (
        <CheckingCoverage
          layer={item.name}
          clip={data.clip}
          count={task.count}
          stop={() => void cancel()}
        />
      )}
      {issue && (
        <FailureDialog
          issue={issue}
          title={title}
          close={() => {
            fail(undefined);
            show(null);
          }}
          retry={() => void retryIssue(issue)}
          browse={() => {
            fail(undefined);
            void choose("open");
          }}
        />
      )}
      {capturing && (
        <CaptureProgress
          name={capturing}
          stage={task.stage}
          hide={() => setCapture("")}
        />
      )}
      {panel === "outfits" && data && !creating && !issue && !capturing && (
        <Outfits
          status={status}
          close={() => show(null)}
          view={view}
          session={data}
          busy={!!busy}
          run={run}
        />
      )}
      {panel === "clips" && data && !creating && !issue && !capturing && (
        <MotionLibrary
          source={motionSource}
          close={() => show(null)}
          data={data}
          busy={!!busy}
          run={run}
          task={task}
          status={status}
          mismatch={motionMismatch}
          back={() => setMotionMismatch(false)}
          open={() => void choose("motion")}
        />
      )}
      {fitJob && <FitProgress {...fitJob} stage={task.stage} />}
      {adding && (
        <ImportProgress
          action={adding}
          task={task}
          body={data?.profile?.name}
        />
      )}
      {panel === "workingCopy" && copyOffer && (
        <ImportDetail
          key={copyOffer.path}
          offer={copyOffer}
          run={run}
          close={() => show(null)}
          choose={() => void choose("garment")}
        />
      )}
      {imported && panel === "imported" && !issue && (
        <AddedGarments
          pieces={imported}
          view={view}
          close={() => show(null)}
          review={() => {
            select((imported.find((p) => !p.weighted) ?? imported[0]).id);
            show(null);
          }}
        />
      )}
      {panel === "unreal" && build && (
        <BuildReview
          build={build}
          status={status}
          busy={!!busy}
          run={createAction}
          back={() => {
            if (build.kind === "mismatch") setBuild(build.pending);
            else setBuild(undefined);
            warn("");
          }}
        />
      )}
      {panel === "unreal" && !build && !creating && !issue && !capturing && (
        <Projects
          close={() => show(null)}
          key={source?.file}
          error={error}
          dismiss={() => warn("")}
          run={createAction}
          busy={!!busy}
          reading={busy === "index"}
          status={status}
          source={source}
          studio={data?.profile?.project}
          inventory={inventory}
          item={item}
        />
      )}
      {panel === "publish" && data && !creating && !issue && !capturing && (
        <Publish
          close={() => show(null)}
          session={data}
          job={busy}
          task={task}
          status={status}
          error={error}
          dismiss={() => warn("")}
          add={() => void choose("garment")}
          copy={() => requestSave(true)}
          view={view}
          run={run}
          options={options}
          result={collection}
          create={() => show("new")}
        />
      )}
      {standardPanel && !creating && !issue && !capturing && (
        <Dialog
          close={() => show(null)}
          icon={
            choosingPreset ? (
              <UserRoundPlus />
            ) : legacy ? (
              <UserRound />
            ) : panel === "refit" ? (
              <ArrowLeftRight />
            ) : panel === "copy" ? (
              <Copy />
            ) : panel === "save" || panel === "discard" ? (
              <Save />
            ) : panel === "switchLayer" ? (
              <Paintbrush />
            ) : panel === "new" || panel === "body" ? (
              <Users />
            ) : panel === "remove" ? (
              <Trash2 />
            ) : (
              <Shirt />
            )
          }
          title={
            {
              switchLayer: "Finish the active brush session",
              creator: "Create from Unreal presets",
              fitPreset: "Create a MetaHuman for this wardrobe",
              refit: "Keep the current fit?",
              save: "Save wardrobe",
              copy: "Save an editable copy",
              new: "New character",
              body: "Change body",
              discard: "Unsaved changes",
              remove: "Remove " + (victim?.name || "garment") + "?",
            }[panel]
          }
        >
          {status}
          {panel === "switchLayer" && item && requested && (
            <>
              <p>
                Apply the current strokes before changing layers, or go back to
                keep brushing.
              </p>
              {[item, requested].map((piece, i) => (
                <div className="row dialogItem switchItem" key={piece.id}>
                  <LayerThumb piece={piece} view={view} ready={!busy} />
                  <div className="grow">
                    <strong>{piece.name}</strong>
                    <small>{i ? "Requested layer" : "Current layer"}</small>
                  </div>
                </div>
              ))}
              <div className="dialogActions">
                <Button
                  variant="secondary"
                  isDisabled={!!busy}
                  onPress={() => show(null)}
                >
                  Back to brush
                </Button>
                <Button
                  isDisabled={!!busy}
                  onPress={async () => {
                    if (await closeBrush()) {
                      select(requested.id);
                      show(null);
                    }
                  }}
                >
                  Done and switch
                </Button>
              </div>
            </>
          )}
          {choosingPreset && (
            <>
              <p>
                Locate Unreal Engine with MetaHuman Creator Core Data installed.
              </p>
              <PanelAction
                icon={<FolderOpen />}
                title="Choose engine"
                subtitle="Browse for the installation folder"
                isDisabled={!!busy}
                onPress={chooseEngine}
              />
              <div className="infoBox engineHint">
                <Info />
                The first preview starts a private Unreal Editor. It can take
                several minutes.
              </div>
              <div className="dialogActions">
                <Button
                  variant="secondary"
                  isDisabled={!!busy}
                  onPress={() => show(panel === "creator" ? "new" : "body")}
                >
                  My characters
                </Button>
                <Button isDisabled={!!busy} onPress={chooseEngine}>
                  Choose engine
                </Button>
              </div>
            </>
          )}
          {(panel === "save" || panel === "copy") && data && (
            <>
              <SaveSummary
                data={data}
                copy={panel === "copy"}
                body={bodyLabel}
                portrait={portrait}
                folder={saveFolder}
                locate={async () => {
                  const dest = await chooseDestination();
                  if (dest) locate(dest);
                }}
              />
              <div className="dialogActions">
                <Button variant="secondary" onPress={() => show(null)}>
                  Cancel
                </Button>
                <Button
                  isDisabled={!!busy}
                  onPress={async () => {
                    if (
                      await save(
                        panel === "copy",
                        panel === "save" ? saveFolder : undefined,
                      )
                    )
                      show(null);
                  }}
                >
                  {panel === "copy"
                    ? "Choose new folder"
                    : saveFolder
                      ? "Save wardrobe"
                      : "Choose folder"}
                </Button>
              </div>
            </>
          )}
          {(panel === "discard" || panel === "refit") && (
            <>
              <p>
                {panel === "refit"
                  ? "Your pieces and outfits will move to the new body. Save this fit first to keep both versions."
                  : "Save changes to your wardrobe before continuing?"}
              </p>
              {panel === "refit" ? (
                <>
                  <Property label="Current body">
                    {data?.profile?.name ?? title}
                  </Property>
                  <Property label="New body">{refitTarget}</Property>
                  <Property label="Moving">
                    {items.length} layers · {data?.outfits.length || 0}{" "}
                    {data?.outfits.length === 1 ? "outfit" : "outfits"}
                  </Property>
                </>
              ) : (
                <div className="row dialogItem">
                  <span className="tileIcon">
                    <Shirt />
                  </span>
                  <div className="grow">
                    <strong>{title}</strong>
                    <small>
                      {items.length} layers · {data?.outfits.length || 0} saved
                      {data?.outfits.length === 1 ? "outfit" : "outfits"}
                    </small>
                  </div>
                </div>
              )}
              <Button
                size="sm"
                isDisabled={!!busy}
                variant={panel === "refit" ? "secondary" : "danger"}
                onPress={() => {
                  show(null);
                  pending.current();
                }}
              >
                <Trash2 />
                {panel === "refit" ? "Refit without saving" : "Discard changes"}
              </Button>
              <div className="dialogActions">
                <Button
                  isDisabled={!!busy}
                  variant="secondary"
                  onPress={() => show(null)}
                >
                  {panel === "refit" ? "Cancel" : "Keep editing"}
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
                {!affected.length && (
                  <p>
                    Remove this layer from the current wardrobe? The other
                    layers will keep their placement and fit.
                  </p>
                )}
                {affected.length > dropped.length && (
                  <p>
                    Removing this layer also changes the following saved
                    outfits.{" "}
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
                <div className="row dialogItem">
                  <LayerThumb piece={victim} view={view} ready={!busy} />
                  <div className="grow">
                    <strong>{victim.name}</strong>
                    <small>
                      {title} /{" "}
                      {victim.weighted
                        ? "Weighted"
                        : victim.fit
                          ? "Fitted"
                          : "Imported"}
                    </small>
                  </div>
                </div>
                <div className="infoBox">
                  <Info />
                  The original mesh and library copy are kept.
                </div>
                <div className="dialogActions">
                  <Button variant="ghost" onPress={() => show(null)}>
                    Keep layer
                  </Button>
                  <Button
                    variant="danger"
                    isDisabled={!!busy}
                    onPress={() => void run({ type: "remove", id: victim.id })}
                  >
                    Remove layer
                  </Button>
                </div>
              </div>
            </>
          )}
          {legacy && (
            <>
              <p>An updated preview is available for this character.</p>
              <div className="row dialogItem">
                {portrait ? (
                  <img
                    className="thumb"
                    alt=""
                    src={"data:image/png;base64," + portrait}
                  />
                ) : (
                  <span className="tileIcon">
                    <UserRound />
                  </span>
                )}
                <div className="grow">
                  <strong>{title}</strong>
                  <small>Older appearance</small>
                </div>
              </div>
              <div className="infoBox">
                <Info />
                Update the skin and hair from My characters. Your outfit and
                motion stay in place.
              </div>
              <Button
                variant="secondary"
                size="sm"
                isDisabled={!!busy}
                onPress={() => void run({ type: "refreshAppearance" })}
              >
                Use library appearance
              </Button>
              <div className="dialogActions">
                <Button variant="secondary" onPress={() => show(null)}>
                  Close
                </Button>
                <Button onPress={() => skip(true)}>New character</Button>
              </div>
            </>
          )}
          {!legacy && (panel === "new" || panel === "body") && (
            <div className="stack characterPicker" data-mode={panel}>
              <p>
                {panel === "new"
                  ? "Choose a local character, create a MetaHuman, or import from Unreal."
                  : "Select a compatible body for the current garments and outfits."}
              </p>
              {cards.length > 0 && (
                <>
                  <h3>
                    My characters
                    {panel === "new" && (
                      <button
                        className="nameOption"
                        type="button"
                        aria-label="Custom wardrobe name"
                        title="Custom wardrobe name"
                        aria-expanded={customName}
                        onClick={() => toggleName(!customName)}
                      >
                        <Pencil />
                      </button>
                    )}
                  </h3>
                  <div className="characterGrid">
                    {cards.map((card) => (
                      <button
                        key={card.hash}
                        title={
                          card.height_cm.toFixed(1) + " cm · UE " + card.engine
                        }
                        disabled={
                          !!busy ||
                          (panel === "body" &&
                            card.hash === data?.profile?.hash)
                        }
                        aria-pressed={cardChoice?.hash === card.hash}
                        onClick={() => pickCard(card.hash)}
                      >
                        {card.thumbnail ? (
                          <img
                            src={"data:image/png;base64," + card.thumbnail}
                            alt=""
                            loading="lazy"
                          />
                        ) : (
                          <span>
                            <UserRound />
                          </span>
                        )}
                        <strong>{card.name.replace(/^MHC_/i, "")}</strong>
                      </button>
                    ))}
                  </div>
                </>
              )}
              {panel === "body" && cardChoice && (
                <div className="row dialogItem">
                  {cardChoice.thumbnail ? (
                    <img
                      className="thumb"
                      alt=""
                      src={"data:image/png;base64," + cardChoice.thumbnail}
                    />
                  ) : (
                    <span className="tileIcon">
                      <UserRound />
                    </span>
                  )}
                  <div className="grow">
                    <strong>{cardChoice.name}</strong>
                    <small>
                      {cardChoice.reference
                        ? "FBX · Reference mesh"
                        : "MetaHuman · Full Body"}
                    </small>
                  </div>
                </div>
              )}
              {panel === "new" && cardChoice && customName && (
                <Input
                  aria-label="Character name"
                  value={name}
                  onChange={setName}
                  placeholder={cardChoice.name}
                />
              )}
              <Button
                variant="secondary"
                size="sm"
                isDisabled={!!busy}
                onPress={() => {
                  show(
                    panel === "body" && items.length ? "fitPreset" : "creator",
                  );
                  if (!options)
                    void run({ type: "presets", installation: null });
                }}
              >
                <UserRoundPlus />
                {panel === "new"
                  ? "Create from Unreal presets"
                  : "Create a MetaHuman for this wardrobe"}
              </Button>
              {panel === "new" && (
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => show("unreal")}
                >
                  <Box /> Open Unreal project
                </Button>
              )}
              <div className="dialogActions">
                <Button variant="secondary" onPress={() => show(null)}>
                  Cancel
                </Button>
                {cardChoice && (
                  <Button
                    isDisabled={!!busy}
                    onPress={() =>
                      guard(
                        () =>
                          void run(
                            panel === "new"
                              ? {
                                  type: "new",
                                  hash: cardChoice.hash,
                                  name: name || cardChoice.name,
                                }
                              : { type: "switch", hash: cardChoice.hash },
                          ),
                        panel === "body" && items.length > 0
                          ? cardChoice.name
                          : "",
                      )
                    }
                  >
                    Use {cardChoice.name}
                  </Button>
                )}
              </div>
            </div>
          )}
        </Dialog>
      )}
    </main>
  );
}
createRoot(document.getElementById("root")!).render(
  <UIProvider theme="dark">
    <App />
  </UIProvider>,
);
