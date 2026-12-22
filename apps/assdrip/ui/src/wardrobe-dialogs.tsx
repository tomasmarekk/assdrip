import type { ReactNode } from "react";
import { Button, Badge, Spinner, Progress } from "@assdrip/ui";
import {
  CircleAlert,
  CircleCheck,
  RotateCw,
  X,
  FileWarning,
  Folder,
  FolderOpen,
  Info,
  FileBox,
  Box,
  UserRound,
  Shirt,
  Activity,
  TriangleAlert,
  Check,
  UserRoundPlus,
  Ellipsis,
} from "lucide-react";
import { cancel, type Session } from "./api";
import { Dialog, Tool } from "./controls";
import { PanelHeading } from "./panels";

export function Property({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="summaryProperty row between">
      <small>{label}</small>
      <span>{children}</span>
    </div>
  );
}

export function SummaryRow({
  icon,
  label,
  value,
}: {
  icon: ReactNode;
  label: string;
  value: string;
}) {
  return (
    <div className="summaryRow row">
      {icon}
      <span className="grow">{label}</span>
      <small>{value}</small>
    </div>
  );
}

export function SaveSummary({
  copy,
  data,
  body,
  portrait,
  folder,
  locate,
}: {
  copy: boolean;
  data: Session;
  body: string;
  portrait?: string | null;
  folder?: string;
  locate: () => void;
}) {
  if (copy)
    return (
      <>
        <p>Save to a new folder without changing the open wardrobe.</p>
        <SummaryRow
          icon={<Shirt />}
          label="Garment meshes"
          value={data.pieces.length + " layers"}
        />
        <SummaryRow
          icon={<UserRound />}
          label="Body and available preview textures"
          value={data.profile ? "Included" : "No body"}
        />
        <SummaryRow
          icon={<Activity />}
          label="Current motion"
          value={data.clip?.name ?? "None"}
        />
        <div className="infoBox">
          <Info />
          The native authoring project remains in your local library.
        </div>
      </>
    );
  return (
    <>
      <p>Choose a new folder for the wardrobe and its revision files.</p>
      <div className="row dialogItem">
        {portrait ? (
          <img
            alt=""
            className="thumb"
            src={"data:image/png;base64," + portrait}
          />
        ) : (
          <span className="tileIcon">
            <UserRound />
          </span>
        )}
        <div className="grow">
          <strong>{data.name || "New wardrobe"}</strong>
          <small>
            {body} ·{" "}
            {data.clip
              ? data.clip.name + " · " + data.clip.frames + " frames"
              : data.pieces.length + " layers"}
          </small>
        </div>
      </div>
      <Button variant="secondary" className="folderChoice" onPress={locate}>
        <FolderOpen />
        <span className="grow" title={folder}>
          {folder ?? "Choose a new folder"}
        </span>
        <Ellipsis />
      </Button>
      <Property label="Project file">wardrobe.adwardrobe</Property>
      <div className="infoBox">
        <Info />
        Keep the revision folders with this file when moving your wardrobe.
      </div>
    </>
  );
}

export type Failure =
  | { kind: "unsupported" }
  | { kind: "save"; copy: boolean; detail: string }
  | { kind: "open"; path: string; detail: string }
  | { kind: "refit"; detail: string };
export function FailureDialog({
  issue,
  title,
  close,
  retry,
  browse,
}: {
  issue: Failure;
  title: string;
  close: () => void;
  retry: () => void;
  browse: () => void;
}) {
  const save = issue.kind === "save",
    refit = issue.kind === "refit",
    open = issue.kind === "open";
  const heading = save
    ? "Could not save the wardrobe"
    : refit
      ? "Cannot refit this wardrobe"
      : open
        ? "Could not open wardrobe"
        : "Unsupported file";
  return (
    <Dialog
      title={heading}
      icon={save ? <Folder /> : refit ? <TriangleAlert /> : <FileWarning />}
      close={close}
    >
      {issue.kind === "unsupported" ? (
        <>
          <p>Use a garment mesh, a saved wardrobe or an Unreal project.</p>
          <SummaryRow
            label="Garment"
            value="OBJ, FBX, glTF or GLB"
            icon={<Shirt />}
          />
          <SummaryRow label="Wardrobe" value=".adwardrobe" icon={<FileBox />} />
          <SummaryRow label="Unreal project" value=".uproject" icon={<Box />} />
        </>
      ) : (
        <>
          <p>
            {refit
              ? "The selected body has different surface topology or a different skeleton order."
              : save
                ? "The wardrobe could not be written. Your changes are still open."
                : issue.detail}
          </p>
          {save && <Property label="Wardrobe">{title}</Property>}
          <div className="infoBox caution">
            <TriangleAlert />
            {refit
              ? "Keep your current wardrobe. Choose a matching Full Body or start with original meshes."
              : save
                ? issue.detail
                : "Check the file and its revision folder, then try again."}
          </div>
          {open && (
            <Button size="sm" variant="secondary" onPress={browse}>
              <FolderOpen />
              Open another wardrobe
            </Button>
          )}
        </>
      )}
      <div className="dialogActions">
        <Button variant="secondary" onPress={close}>
          {save
            ? "Back to editor"
            : refit
              ? "Cancel"
              : open
                ? "Close"
                : "Dismiss"}
        </Button>
        <Button onPress={retry}>
          {save
            ? "Choose another folder"
            : refit
              ? "Choose another body"
              : open
                ? "Retry"
                : "Browse files"}
        </Button>
      </div>
    </Dialog>
  );
}

export function CaptureProgress({
  name,
  stage,
  hide,
}: {
  name: string;
  stage: string;
  hide: () => void;
}) {
  // Only report milestones actually observed in TaskProgress. The engine
  // captures skin and motion in one operation and may omit the Walk clip.
  const steps = [
    "Preparing a private project",
    "Capturing Full Body and appearance",
    "Checking bodies and motion",
    "Adding to the library",
  ];
  const index = stage.startsWith("Preparing character")
    ? 1
    : stage.startsWith("Checking bodies")
      ? 2
      : stage.startsWith("Adding character") ||
          stage.startsWith("Fitting your wardrobe")
        ? 3
        : 0;
  return (
    <Dialog title={"Creating " + name} icon={<UserRoundPlus />} close={hide}>
      <p>Starting Unreal and compiling shaders can take several minutes.</p>
      {steps.map((label, i) => (
        <SummaryRow
          key={label}
          label={i === index && stage ? stage : label}
          value={i < index ? "Done" : i === index ? "Working" : "Pending"}
          icon={
            i < index ? (
              <Check />
            ) : i === index ? (
              <Spinner />
            ) : (
              <span className="waitingStep" />
            )
          }
        />
      ))}
      <div className="dialogActions">
        <Button variant="secondary" onPress={() => void cancel()}>
          Cancel capture
        </Button>
      </div>
    </Dialog>
  );
}

export function ReferenceOverview({
  name,
  change,
  add,
}: {
  name: string;
  change: () => void;
  add: () => void;
}) {
  return (
    <>
      <PanelHeading
        icon={<Box />}
        title="Reference mesh"
        subtitle={name + "  /  FBX"}
      >
        <Tool label="Change body" onPress={change}>
          <Ellipsis />
        </Tool>
      </PanelHeading>
      <div className="panelScroll referenceOverview">
        <div className="row">
          <Badge tone="neutral">Mesh only</Badge>
          <small>Reference skeleton</small>
        </div>
        <Property label="Geometry">LOD0</Property>
        <Property label="Motion">Matching rig only</Property>
        <div className="infoBox caution">
          <TriangleAlert />
          Native Wardrobe Items need a Full Body capture. This reference
          supports skeletal mesh export.
        </div>
        <Button size="sm" variant="secondary" onPress={change}>
          <UserRound />
          Change body
        </Button>
      </div>
      <div className="panelFooter">
        <Button onPress={add}>Add garment</Button>
      </div>
    </>
  );
}

type FeedbackProps = { dismiss: () => void } & (
  | { kind: "gpu"; error: string; retry: () => void; busy: boolean }
  | { kind: "loading"; name: string }
  | { kind: "saved"; name: string; copy: boolean; detail: string }
);
export function ViewportFeedback(props: FeedbackProps) {
  const loading = props.kind === "loading",
    unavailable = props.kind === "gpu";
  const text = unavailable
    ? "Check graphics support and restart the viewport."
    : loading
      ? "Loading skin, hair and motion for " + props.name + "."
      : props.name + "  ·  wardrobe.adwardrobe";
  return (
    <div
      className={"viewportFeedback " + props.kind}
      role={unavailable ? "alert" : "status"}
    >
      <span className="tileIcon">
        {unavailable ? (
          <CircleAlert />
        ) : loading ? (
          <Spinner />
        ) : (
          <CircleCheck />
        )}
      </span>
      <div className="feedbackContent">
        <strong>
          {unavailable
            ? "Could not start GPU rendering"
            : loading
              ? "Preparing preview"
              : props.copy
                ? "Editable copy saved"
                : "Wardrobe saved"}
        </strong>
        <p title={unavailable ? props.error : loading ? text : props.detail}>
          {text}
        </p>
        {unavailable && (
          <Button
            size="sm"
            isDisabled={props.busy}
            variant="secondary"
            onPress={props.retry}
          >
            <RotateCw />
            Retry
          </Button>
        )}
        {loading && <Progress aria-label="Preparing preview" isIndeterminate />}
      </div>
      <Tool label="Dismiss" onPress={props.dismiss}>
        <X />
      </Tool>
    </div>
  );
}
