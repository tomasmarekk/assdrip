import type { ReactNode } from "react";
import { Button } from "@assdrip/ui";
import {
  Box,
  FolderOpen,
  ClipboardCheck,
  Info,
  Check,
  Clock,
  FileWarning,
  TriangleAlert,
  CircleX,
} from "lucide-react";
import { Dialog } from "./controls";
import { Property, SummaryRow } from "./wardrobe-dialogs";
import { ExportActions } from "./export-dialogs";
import { pick, type Action } from "./api";

type Pending = {
  kind: "pending";
  manifest: string;
  slug: string;
  engine: string;
  build: string;
  path: string;
};
type BuildReport = {
  garment_slug: string;
  status: "failed" | "cancelled" | "staged" | "verified";
  checks: { asset_reload: string };
  assets: { kind: string; object_path: string }[];
  evidence: { path: string }[];
};
export type BuildView =
  | Pending
  | { kind: "mismatch"; pending: Pending; slug: string; build: string }
  | { kind: "review"; report: BuildReport; detail: string; paired?: boolean };

export function BuildReview({
  build,
  back,
  status,
  busy,
  run,
}: {
  build: BuildView;
  back: () => void;
  status: ReactNode;
  busy: boolean;
  run: (a: Action) => void;
}) {
  if (build.kind !== "review") {
    const pending = build.kind === "pending" ? build : build.pending;
    const read = async () => {
      const path = await pick("report");
      if (path) run({ type: "report", expected: pending.manifest, path });
    };
    if (build.kind === "mismatch")
      return (
        <Dialog
          title="Result does not match"
          icon={<FileWarning />}
          close={back}
        >
          {status}
          <p>
            The selected result.json belongs to another build. Select the result
            reported by the active authoring project.
          </p>
          <Property label="Expected item">WI_{pending.slug}</Property>
          <Property label="Selected item">
            <span className="readerWarning" title={build.build}>
              WI_{build.slug}
              {build.slug === pending.slug ? " · " + build.build : ""}
            </span>
          </Property>
          <div className="infoBox shareError">
            <TriangleAlert />
            The current wardrobe has not changed.
          </div>
          <ExportActions
            backLabel="Cancel"
            back={back}
            label="Choose result.json"
            submit={read}
            disabled={busy}
          />
        </Dialog>
      );
    return (
      <Dialog title="Ready to build in Unreal" icon={<Box />} close={back}>
        {status}
        <p>
          Open the authoring project with the matching editor and choose Tools ›
          AssDrip › Build pending test job.
        </p>
        <Property label="Asset">
          <span title={pending.path}>WI_{pending.slug}</span>
        </Property>
        <Property label="Status">
          <span className="readerWarning">Awaiting Unreal</span>
        </Property>
        <Property label="Target editor">
          UE {pending.engine} · {pending.build}
        </Property>
        <Button
          size="sm"
          isDisabled={busy}
          variant="secondary"
          onPress={() => run({ type: "reveal", target: "project" })}
        >
          <FolderOpen />
          Show project in Explorer
        </Button>
        <ExportActions
          backLabel="Close"
          back={back}
          label="Read a build result"
          submit={read}
          disabled={busy}
        />
      </Dialog>
    );
  }
  const { report, detail } = build;
  const asset = report.assets.find((a) => a.kind === "WI");
  const portability =
    report.status === "verified" &&
    report.evidence.some((a) => a.path === "portability.json");
  const failed = report.status === "failed" || report.status === "cancelled";
  const check = (label: string, state: string) => {
    const passed = state === "pass",
      fail = state === "fail";
    return (
      <SummaryRow
        icon={passed ? <Check /> : fail ? <CircleX /> : <Clock />}
        label={label}
        value={
          passed
            ? "Passed"
            : fail
              ? "Failed"
              : state === "not_applicable"
                ? "Not applicable"
                : "Not checked"
        }
      />
    );
  };
  return (
    <Dialog
      title="Review the Unreal build"
      icon={<ClipboardCheck />}
      close={back}
    >
      {status}
      <p>Build {report.status} / result.json</p>
      <details className="exportDetails buildDetail" open={failed}>
        <summary>
          <SummaryRow
            icon={<Box />}
            label="Wardrobe Item"
            value={asset?.object_path.split(".").at(-1) ?? "No item reported"}
          />
        </summary>
        <small>{detail}</small>
      </details>
      {check("Asset reload", report.checks.asset_reload)}
      {check("Independent reuse", portability ? "pass" : "not_run")}
      <div className={"infoBox" + (failed ? " shareError" : "")}>
        {failed ? (
          <>
            <TriangleAlert />
            Review the build log above before trying again.
          </>
        ) : (
          <>
            <Info />
            Inspect fit, materials, movement and resizing on a second character
            before relying on this item.
          </>
        )}
      </div>
      <ExportActions
        backLabel="Done"
        back={back}
        label={
          build.paired ? "Show project in Explorer" : "Show result in Explorer"
        }
        submit={() =>
          run({ type: "reveal", target: build.paired ? "project" : "report" })
        }
        disabled={busy}
      />
    </Dialog>
  );
}
