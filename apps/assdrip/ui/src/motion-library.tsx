import { useEffect, useState, type ReactNode } from "react";
import { Button, Input, Progress } from "@assdrip/ui";
import {
  Activity,
  Check,
  FolderOpen,
  Download,
  Search,
  Ban,
  CircleAlert,
  TriangleAlert,
  Clock,
  ListChecks,
} from "lucide-react";
import { cancel, type Action, type Session } from "./api";
import { Dialog } from "./controls";
import { SummaryRow } from "./wardrobe-dialogs";

type Source = "project" | "stock";
type Sequence = {
  path: string;
  name: string;
  status:
    | "compatible"
    | "existing"
    | "missing"
    | "invalid"
    | "mismatch"
    | "unchecked";
};
const display = (s: string) => s.replaceAll("_", " ");
const selectable = (s: Sequence) =>
  s.status === "compatible" || s.status === "unchecked";

export function MotionLibrary({
  source,
  close,
  data,
  busy,
  run,
  open,
  task,
  status,
  mismatch,
  back,
}: {
  source?: Source;
  close: () => void;
  data: Session;
  busy: boolean;
  run: (a: Action) => Promise<boolean | undefined>;
  open: () => void;
  task: { stage: string; count: number };
  status: ReactNode;
  mismatch: boolean;
  back: () => void;
}) {
  const [query, filter] = useState("");
  const [selected, select] = useState<string[]>([]);
  const [list, setList] = useState<Source>();
  const [request, setRequest] = useState<"scan" | "import">();
  const [imported, showResult] = useState(false);
  const [picked, pick] = useState("");
  const result = data.result as {
    sequences?: Sequence[];
    imported?: string[];
    failed?: string[];
  } | null;
  const visible = (s: string) =>
    display(s).toLowerCase().includes(display(query).toLowerCase().trim());
  const local = data.clips.filter((c) => visible(c.name));
  const choice =
    local.find((c) => c.path === picked) ??
    local.find((c) => c.name === data.clip?.name) ??
    local[0];
  function reset() {
    filter("");
    select([]);
    setList(undefined);
    showResult(false);
    back();
  }
  async function load(from: Source, paths: string[] = []) {
    const browse = paths.length === 0;
    setRequest(browse ? "scan" : "import");
    const success = await run({
      type: "loadMotions",
      stock: from === "stock",
      paths,
      browse,
    });
    setRequest(undefined);
    if (success) {
      reset();
      if (browse) setList(from);
      else showResult(true);
    }
  }
  useEffect(() => {
    if (source) void load(source);
  }, [source]);
  if (mismatch)
    return (
      <Dialog
        title="This clip belongs to another profile"
        icon={<TriangleAlert />}
        close={close}
      >
        {status}
        <p>
          Select a motion captured on the same reference rig. The current clip
          will remain active.
        </p>
        <SummaryRow
          icon={<Activity />}
          label="Current motion"
          value={data.clip ? display(data.clip.name) : "Reference pose"}
        />
        <SummaryRow
          icon={<Ban />}
          label="Incoming sequence"
          value="Not compatible"
        />
        <div className="dialogActions mismatchActions">
          <Button variant="secondary" onPress={reset}>
            Back to library
          </Button>
          <Button isDisabled={busy} onPress={open}>
            Open another clip
          </Button>
        </div>
      </Dialog>
    );
  const sequences = result?.sequences ?? [];
  if (request && busy) {
    const scan = request === "scan";
    const stop = () => void cancel();
    const index = Math.max(0, task.count - 1);
    const name = (i: number) =>
      display(sequences.find((s) => s.path === selected[i])?.name ?? "");
    const current = scan ? "Checking available motions" : name(index);
    return (
      <Dialog
        title={scan ? "Finding motions" : "Importing motions"}
        icon={<Activity />}
        close={stop}
      >
        <p>The first {scan ? "scan" : "import"} may take several minutes.</p>
        <div className="maskProgress motionProgress" role="status">
          <div className="row between">
            <strong>{current}</strong>
            {!scan && (
              <small>
                {index + 1} of {selected.length}
              </small>
            )}
          </div>
          <p>
            {scan
              ? task.stage || "Starting Unreal…"
              : task.count
                ? "Checking and capturing animation frames."
                : "Starting Unreal…"}
          </p>
          <Progress
            aria-label="Motion progress"
            isIndeterminate={scan || index === 0}
            value={index}
            maxValue={Math.max(1, selected.length)}
          />
        </div>
        {!scan && index + 1 < selected.length && (
          <SummaryRow icon={<Clock />} label={name(index + 1)} value="Queued" />
        )}
        <div className="dialogActions">
          <Button variant="secondary" onPress={stop}>
            {scan ? "Cancel scan" : "Cancel import"}
          </Button>
        </div>
      </Dialog>
    );
  }
  const project = list === "project";
  const search = (
    <Input
      startContent={<Search />}
      aria-label="Filter motions"
      value={query}
      onChange={filter}
      placeholder={
        project ? "Search project animations" : "Search motion library"
      }
    />
  );
  if (list) {
    const matches = sequences.filter((s) => visible(s.name) || visible(s.path));
    const candidates = matches.filter(selectable).map((s) => s.path);
    const chosen = new Set(selected);
    const available = new Set(candidates);
    const all = candidates.every((path) => chosen.has(path));
    const projectName = data.profile?.project
      ?.split(/[\\/]/)
      .at(-1)
      ?.replace(/\.uproject$/i, "");
    const labels = {
      compatible: project ? "Animation Sequence" : "MetaHuman  ·  Compatible",
      existing: "Already in library",
      missing: "Not installed",
      invalid: "Invalid animation",
      mismatch: "Different skeleton",
      unchecked: "Checked on import",
    };
    return (
      <Dialog
        title={project ? "Project motions" : "MetaHuman motions"}
        icon={project ? <FolderOpen /> : <Activity />}
        close={close}
      >
        {status}
        <p className="motionSource">
          {project
            ? projectName + "  /  Game content"
            : "Unreal checks each animation against the current skeleton before import."}
        </p>
        {search}
        <div className="motionRows motionChoices">
          {matches.slice(0, 200).map((s) => {
            const checked = chosen.has(s.path);
            return (
              <Button
                key={s.path}
                variant="ghost"
                aria-pressed={checked}
                isDisabled={!selectable(s) || busy}
                onPress={() =>
                  select(
                    checked
                      ? selected.filter((v) => v !== s.path)
                      : [...selected, s.path],
                  )
                }
              >
                <span className="tileIcon">
                  <Activity />
                </span>
                <span className="grow" title={s.path}>
                  <strong>{display(s.name)}</strong>
                  <small>{labels[s.status]}</small>
                </span>
                {selectable(s) ? (
                  <span className="motionCheck">{checked && <Check />}</span>
                ) : s.status === "existing" ? (
                  <Check />
                ) : (
                  <Ban />
                )}
              </Button>
            );
          })}
          {!matches.length && (
            <small>
              {sequences.length
                ? "No matching motions. Try another name."
                : "No animation sequences found."}
            </small>
          )}
          {matches.length > 200 && (
            <small>
              Showing 200 of {matches.length} matches. Refine the search to
              narrow the results.
            </small>
          )}
        </div>
        {project && (
          <Button
            size="sm"
            variant="secondary"
            isDisabled={!candidates.length || busy}
            onPress={() =>
              select(
                all
                  ? selected.filter((p) => !available.has(p))
                  : [...new Set([...selected, ...candidates])],
              )
            }
          >
            <ListChecks />
            {all && candidates.length
              ? "Deselect matches"
              : matches.some((s) => s.status === "unchecked")
                ? "Select all available"
                : "Select all compatible"}
            {matches.length > 200 ? " (" + candidates.length + ")" : ""}
          </Button>
        )}
        <div className="dialogActions">
          {query && <small>{selected.length} selected</small>}
          <Button variant="secondary" onPress={reset}>
            Back to library
          </Button>
          <Button
            isDisabled={!selected.length || busy}
            onPress={() => void load(list, selected)}
          >
            Import selected
          </Button>
        </div>
      </Dialog>
    );
  }
  const miss = !!query.trim() && !local.length;
  return (
    <Dialog
      title="Motion library"
      icon={miss ? <Search /> : <Activity />}
      close={close}
    >
      {status}
      <div className="stack motionLibrary">
        {data.clip && (
          <span>
            Current clip · {display(data.clip.name)} · {data.clip.frames} frames
          </span>
        )}
        {data.profile?.project && !miss && (
          <div className="row gap equal">
            <Button
              variant="secondary"
              size="sm"
              isDisabled={busy}
              onPress={() => void load("stock")}
            >
              <Download />
              MetaHuman motions
            </Button>
            <Button
              variant="secondary"
              size="sm"
              isDisabled={busy}
              onPress={() => void load("project")}
            >
              <Search />
              Project motions
            </Button>
          </div>
        )}
        {imported && result?.imported && (
          <small role="status">
            {result.imported.length
              ? result.imported.length + " clips added"
              : "No new clips added"}
          </small>
        )}
        {imported && !!result?.failed?.length && (
          <details>
            <summary>{result.failed.length} clips skipped</summary>
            {result.failed.map((s, i) => (
              <small key={i}>{s}</small>
            ))}
          </details>
        )}
        {search}
        {miss ? (
          <div className="infoBox">
            <CircleAlert />
            No matching motions. Try another name or import a sequence.
          </div>
        ) : (
          <div className="motionRows">
            {local.map((c) => (
              <Button
                variant="ghost"
                aria-pressed={choice?.path === c.path}
                key={c.path}
                isDisabled={busy}
                onPress={() => pick(c.path)}
              >
                <span className="tileIcon">
                  <Activity />
                </span>
                <span className="grow">
                  <strong>{c.name.replaceAll("_", " ")}</strong>
                  <small>
                    {c.frames} frames
                    {c.name === data.clip?.name && data.clip
                      ? " · " + data.clip.fps.toFixed(0) + " fps"
                      : ""}
                  </small>
                </span>
                {choice?.path === c.path && <Check />}
              </Button>
            ))}
            {!local.length && !busy && (
              <small>No matching clips for this body.</small>
            )}
          </div>
        )}
        <Button size="sm" variant="secondary" isDisabled={busy} onPress={open}>
          <FolderOpen />
          Open motion.json
        </Button>
        <div className="dialogActions">
          <Button variant="secondary" onPress={close}>
            Close
          </Button>
          {miss ? (
            <Button onPress={() => filter("")}>Clear search</Button>
          ) : (
            <Button
              isDisabled={busy || !choice}
              onPress={() =>
                choice && run({ type: "motion", path: choice.path })
              }
            >
              Use clip
            </Button>
          )}
        </div>
      </div>
    </Dialog>
  );
}
