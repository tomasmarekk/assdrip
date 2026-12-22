import { useState } from "react";
import { Button, Input } from "@assdrip/ui";
import { Activity, Check, FolderOpen, Download, Search } from "lucide-react";
import type { Action, Session } from "./api";

export function MotionLibrary({
  close,
  data,
  busy,
  run,
  open,
}: {
  close: () => void;
  data: Session;
  busy: boolean;
  run: (a: Action) => void;
  open: () => void;
}) {
  const [query, filter] = useState("");
  const [selected, select] = useState<string[]>([]);
  const [project, browse] = useState(false);
  const result = data.result as {
    available?: string[];
    imported?: string[];
    failed?: string[];
  } | null;
  const visible = (s: string) =>
    s
      .toLowerCase()
      .replaceAll("_", " ")
      .includes(query.toLowerCase().trim().replaceAll("_", " "));
  const local = data.clips.filter((c) => visible(c.name));
  const [picked, pick] = useState("");
  const choice =
    local.find((c) => c.path === picked) ??
    local.find((c) => c.name === data.clip?.name) ??
    local[0];
  const paths = result?.available?.filter(visible);
  function load(stock: boolean, paths: string[] = []) {
    browse(!stock && paths.length === 0);
    select([]);
    filter("");
    run({ type: "loadMotions", stock, paths });
  }
  return (
    <div className="stack">
      {data.clip && (
        <small>
          Current clip · {data.clip.name.replaceAll("_", " ")} ·{" "}
          {data.clip.frames} frames
        </small>
      )}
      {data.profile?.project && (
        <>
          <div className="row gap equal">
            <Button
              variant="secondary"
              size="sm"
              isDisabled={busy}
              onPress={() => load(true)}
            >
              <Download />
              MetaHuman motions
            </Button>
            <Button
              variant="secondary"
              size="sm"
              isDisabled={busy}
              onPress={() => load(false)}
            >
              <Search />
              Project motions
            </Button>
          </div>
          <small>
            Get the installed UE body tests, walks and runs, or select
            animations from the linked project copy. Unreal checks the rig
            before import.
          </small>
        </>
      )}
      {result?.imported && !project && (
        <small role="status">
          {result.imported.length
            ? result.imported.length + " clips added"
            : "No new clips added"}
        </small>
      )}
      {!!result?.failed?.length && (
        <details>
          <summary>{result.failed.length} clips skipped</summary>
          {result.failed.map((s, i) => (
            <small key={i}>{s}</small>
          ))}
        </details>
      )}
      <Input
        startContent={<Search />}
        aria-label="Filter motions"
        value={query}
        onChange={filter}
        placeholder={
          project ? "Search project animations" : "Search motion library"
        }
      />

      {project && paths ? (
        <>
          <div className="row between">
            <Button
              size="sm"
              variant="secondary"
              onPress={() => {
                browse(false);
                filter("");
              }}
            >
              Back to library
            </Button>
            <Button
              size="sm"
              isDisabled={!selected.length || busy}
              onPress={() => load(false, selected)}
            >
              Import selected ({selected.length})
            </Button>
          </div>
          <div className="motionRows">
            {paths.slice(0, 200).map((p) => (
              <Button
                key={p}
                variant={selected.includes(p) ? "secondary" : "ghost"}
                aria-pressed={selected.includes(p)}
                onPress={() =>
                  select(
                    selected.includes(p)
                      ? selected.filter((v) => v !== p)
                      : [...selected, p],
                  )
                }
              >
                <span className="grow" title={p}>
                  <strong>{p.split("/").at(-1)}</strong>
                  <small>{p}</small>
                </span>
                {selected.includes(p) && <Check />}
              </Button>
            ))}
            {!paths.length && (
              <p>No matching animation sequences in this project copy.</p>
            )}
            {paths.length > 200 && (
              <small>
                Showing the first 200 matches. Refine the search to narrow the
                results.
              </small>
            )}
          </div>
        </>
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
                <small>{c.frames} frames</small>
              </span>
              {choice?.path === c.path && <Check />}
            </Button>
          ))}
          {!local.length && !busy && (
            <small>No matching clips for this body.</small>
          )}
        </div>
      )}
      <Button variant="secondary" isDisabled={busy} onPress={open}>
        <FolderOpen />
        Open motion.json
      </Button>
      <div className="dialogActions">
        <Button variant="secondary" onPress={close}>
          Close
        </Button>
        {!(project && paths) && (
          <Button
            isDisabled={busy || !choice}
            onPress={() => choice && run({ type: "motion", path: choice.path })}
          >
            Use clip
          </Button>
        )}
      </div>
    </div>
  );
}
