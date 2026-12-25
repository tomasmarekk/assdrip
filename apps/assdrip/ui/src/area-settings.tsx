import { Button, Checkbox, Tooltip } from "@assdrip/ui";
import { Bone, ChevronDown, Ruler } from "lucide-react";
import { keysFor, type Foot } from "./zones";

const hems = [
  "Hip length",
  "Above knee",
  "Below knee",
  "Above ankle",
  "Ankle",
  "Floor",
];

export function DressLength({
  selection,
  select,
  manual,
}: {
  selection: Set<number>;
  select: (selection: Set<number>) => void;
  manual: () => void;
}) {
  const last = Math.max(7, ...Array.from(selection, Math.abs));
  return (
    <>
      <h3 className="directionTitle">Hem placement</h3>
      <label className="poseMethod">
        <Ruler size={16} />
        <select
          aria-label="Hem placement"
          value={last}
          onChange={(e) => {
            const next = new Set(
              [...selection].filter((id) => Math.abs(id) < 8),
            );
            for (let i = 8; i <= Number(e.target.value); i++)
              for (const id of keysFor(i)) next.add(id);
            select(next);
          }}
        >
          {hems.map((name, i) => (
            <option key={name} value={i + 7}>
              {name}
            </option>
          ))}
        </select>
        <ChevronDown size={14} />
      </label>
      <Option label="Auto-place at shoulders" checked change={manual} />
      <small className="areaHelp">
        The bodice follows the torso. The skirt stays free near the hem.
      </small>
    </>
  );
}

export function RigidMount({
  kind,
  joint,
  joints,
  change,
  correct,
  toggle,
  keep,
}: {
  kind: string;
  joint: string;
  joints: string[];
  change: (joint: string) => void;
  correct: boolean;
  toggle: (correct: boolean) => void;
  keep: boolean;
}) {
  return (
    <>
      <label className="poseMethod">
        <Bone size={16} />
        <select
          aria-label="Rigid attachment joint"
          value={joint}
          onChange={(e) => change(e.target.value)}
        >
          {joints.map((b) => (
            <option key={b} value={b}>
              Rigid · {b === "head" ? "Head" : b}
            </option>
          ))}
        </select>
        <ChevronDown size={14} />
      </label>
      <Checkbox
        isSelected={correct && !keep}
        isDisabled={keep}
        onChange={toggle}
        aria-label="Correct body clipping"
      >
        <span>Correct body clipping</span>
      </Checkbox>
      <small className="areaHelp">
        {keep
          ? "Turn off Keep source size to correct body clipping."
          : kind === "Hat"
            ? joint === "head"
              ? "The hat follows the head joint. Check position and scale first."
              : "The hat follows " + joint + ". Check position and scale first."
            : kind === "Glasses"
              ? "Check the bridge and temples before attaching the glasses."
              : "Check the straps and position the pack against the back."}
      </small>
    </>
  );
}

export function LimbPlacement({
  shoe,
  pairPossible,
  side,
  change,
  manual,
  duplicate,
  mirror,
}: {
  shoe: boolean;
  pairPossible?: boolean;
  side: Foot;
  change: (s: Foot) => void;
  manual: boolean;
  duplicate: boolean;
  mirror: (on: boolean) => void;
}) {
  const label = shoe ? "Foot placement" : "Hand placement";
  const single = !manual && pairPossible === false;
  const selected = single && shoe && duplicate ? "pair" : side;
  return (
    <>
      <h3 className="directionTitle">{label}</h3>
      <div className="fitEase limbPlacement" role="group" aria-label={label}>
        {(["left", "right", "pair"] as const).map((s) =>
          single && !shoe && s === "pair" ? null : (
            <Button
              key={s}
              size="sm"
              aria-pressed={selected === s}
              variant="ghost"
              onPress={() => {
                if (single && shoe) {
                  mirror(s === "pair");
                  if (s === "pair") return;
                }
                change(s);
              }}
            >
              {s === "pair"
                ? single
                  ? "Mirror pair"
                  : "Both"
                : s === "left"
                  ? "Left"
                  : "Right"}
            </Button>
          ),
        )}
      </div>
      {shoe && !manual && !single && side !== "pair" && (
        <Option
          checked={duplicate}
          label="Mirror to other foot"
          change={mirror}
        />
      )}
      {!manual && (
        <small className="areaHelp">
          {single && shoe
            ? duplicate
              ? `Mirror the ${side} shoe to the other foot. Each shoe gets its own layer.`
              : "One shoe detected. Choose its foot first, then Mirror pair to fit both feet."
            : !shoe
              ? "Check the thumb and cuff. If the thumb points backward, try the other hand."
              : side === "pair"
                ? "Use Both for a file that contains the pair. The ankle follows the lower leg."
                : duplicate
                  ? "Creates a separate editable layer for each foot."
                  : "Add another shoe separately for a different style on each foot."}
        </small>
      )}
    </>
  );
}

export function Option({
  checked,
  label,
  change,
}: {
  checked: boolean;
  label: string;
  change: (v: boolean) => void;
}) {
  return (
    <Checkbox isSelected={checked} onChange={change} aria-label={label}>
      <span>{label}</span>
    </Checkbox>
  );
}

export function Clearance({
  ease,
  allow,
}: {
  ease: number;
  allow: (v: number) => void;
}) {
  return (
    <div className="fitEase" aria-label="Fabric clearance" role="group">
      {(
        [
          [3, "Fitted"],
          [8, "Regular"],
          [16, "Relaxed"],
        ] as const
      ).map(([v, label]) => (
        <Tooltip
          key={v}
          delay={250}
          content={
            <>
              Aim for {v} mm of space from the body. Seams, folds and the hem
              can sit farther away.
            </>
          }
        >
          <Button
            size="sm"
            aria-pressed={ease === v}
            onPress={() => allow(v)}
            variant="ghost"
          >
            {label}
          </Button>
        </Tooltip>
      ))}
    </div>
  );
}

export function Direction({
  turns,
  setTurns,
}: {
  turns: number;
  setTurns: (turns: number) => void;
}) {
  return (
    <div
      className="fitEase fitTurns"
      role="group"
      aria-label="Garment direction"
    >
      {[0, 4, 5, 6, 7].map((value) => (
        <Tooltip
          key={value}
          delay={250}
          content={
            value === 0
              ? "Estimate the front from the source shape."
              : "Rotate from the original mesh direction without automatic alignment."
          }
        >
          <Button
            size="sm"
            aria-pressed={turns === value}
            onPress={() => setTurns(value)}
            variant="ghost"
          >
            {value === 0 ? "Auto" : (value - 4) * 90 + "°"}
          </Button>
        </Tooltip>
      ))}
    </div>
  );
}
