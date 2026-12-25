import { useEffect, useState } from "react";
import {
  Activity,
  Download,
  Ellipsis,
  FolderOpen,
  Gauge,
  Info,
  Pause,
  Play,
  TriangleAlert,
} from "lucide-react";
import { Badge, Button, Input, Select, Switch } from "@assdrip/ui";
import type { Action, Clip, Piece } from "./api";
import type { Viewport } from "./viewport";
import { Amount } from "./layering";
import { FabricSettings } from "./fabric-settings";
import { PanelAction, PanelHeading } from "./panels";
import { FrameRate, Tool } from "./controls";
import { Property } from "./wardrobe-dialogs";
import { clipFrame } from "./session";

export function PlaybackPanel({
  view,
  clip,
  title,
  layer,
  enabled,
  connected,
  close,
  choose,
  open,
  run,
}: {
  view: Viewport;
  clip?: Clip | null;
  title: string;
  layer?: Piece;
  enabled: boolean;
  connected: boolean;
  close: () => void;
  choose: (source?: "stock" | "project") => void;
  open: () => void;
  run: (action: Action) => void;
}) {
  const [time, tick] = useState({ ...view.time });
  const [draft, edit] = useState<string | null>(null);
  useEffect(() => view.watchTime(tick), [view]);
  useEffect(() => {
    edit(null);
  }, [time.playing, time.frame, clip?.identity]);
  const back = (
    <Tool label="Back to inspector" onPress={close}>
      <Ellipsis />
    </Tool>
  );
  if (!clip)
    return (
      <>
        <PanelHeading
          icon={<Activity />}
          title="Motion"
          subtitle={title + "  /  Reference"}
        >
          {back}
        </PanelHeading>
        <div className="panelScroll playbackControls">
          <div className="infoBox">
            <Info />
            Add an animation to enable playback and motion scanning.
          </div>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={!enabled || !connected}
            onPress={() => choose("stock")}
          >
            <Download />
            MetaHuman motions
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={!enabled || !connected}
            onPress={() => choose("project")}
          >
            <FolderOpen />
            Project motions
          </Button>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={!enabled}
            onPress={open}
          >
            <FolderOpen />
            Open motion.json
          </Button>
        </div>
        <div className="panelFooter">
          <Button isDisabled={!enabled} onPress={() => choose()}>
            Motion library
          </Button>
        </div>
      </>
    );
  const frame = Math.round(time.frame),
    last = clip.frames - 1;
  const target = draft === null ? frame : clipFrame(draft, last);
  const invalid = target === null;
  const fabric = !!layer?.movement;
  const loop = (
    <Switch
      isSelected={view.loop}
      isDisabled={!enabled}
      onChange={(v) => view.playback(view.speed, v)}
    >
      Loop
    </Switch>
  );
  const position = (
    <Property label="Frame">
      {frame} / {last}
    </Property>
  );
  const jump = () => {
    if (target !== null) {
      view.seek(target);
      edit(null);
    }
  };
  return (
    <>
      <PanelHeading
        title="Playback"
        icon={
          invalid ? (
            <TriangleAlert />
          ) : fabric ? (
            <Activity />
          ) : time.playing ? (
            <Play />
          ) : (
            <Pause />
          )
        }
        subtitle={clip.name + "  /  " + title}
      >
        {back}
      </PanelHeading>
      <div className="panelScroll playbackControls">
        {!invalid && (
          <div className="row playbackStatus">
            <Badge tone={time.playing ? "success" : "neutral"}>
              {time.playing ? "Playing" : "Paused"}
            </Badge>
            <FrameRate time={time} clip={clip} labels />
          </div>
        )}
        {time.playing && layer && fabric ? (
          <>
            {loop}
            <Switch
              isSelected={time.fabric}
              isDisabled={!enabled}
              onChange={() => view.toggleFabric()}
            >
              Simulate painted fabric
            </Switch>
            <Amount
              label="Gravity"
              max={200}
              disabled={!enabled}
              value={layer.gravity ?? 100}
              hint={
                "Downward force on " + layer.name + ". 100% is Earth gravity."
              }
              commit={(value) =>
                run({
                  type: "gravity",
                  id: layer.id,
                  revision: layer.revision,
                  value,
                })
              }
            />
            {position}
            <div className="infoBox">
              <Info />
              Gravity affects the Studio preview. Verify cloth simulation in
              Unreal.
            </div>
          </>
        ) : time.playing ? (
          <>
            <PanelAction
              title={clip.name}
              subtitle={clip.frames + " frames"}
              icon={<Activity />}
              isDisabled={!enabled}
              onPress={() => choose()}
            />
            {position}
            <Property label="Speed">{view.speed}×</Property>
            {loop}
            <div className="row playbackKeys">
              <kbd>Space</kbd>
              <small>Play or pause</small>
            </div>
            <div className="row playbackKeys">
              <kbd>Home</kbd>
              <small className="grow">Frame body</small>
              <kbd>F</kbd>
              <small>Selection</small>
            </div>
          </>
        ) : (
          <>
            <div className="row between playbackLabel">
              <span>Frame number</span>
              <small>0 – {last}</small>
            </div>
            <Input
              aria-label="Frame number"
              inputMode="numeric"
              isInvalid={invalid}
              value={draft ?? String(frame)}
              onChange={edit}
              isDisabled={!enabled}
              endContent={invalid ? <TriangleAlert /> : undefined}
              onKeyDown={(e) => {
                if (e.key === "Escape" || e.key === "Enter") {
                  e.preventDefault();
                  e.stopPropagation();
                  if (e.key === "Escape") edit(null);
                  else jump();
                }
              }}
            />
            {invalid ? (
              <>
                <div role="alert" className="infoBox badFrame">
                  <TriangleAlert />
                  Enter a whole number between 0 and {last}.
                </div>
                <Property label="Current frame">{frame}</Property>
              </>
            ) : (
              <>
                <div className="row playbackStep">
                  <Button
                    variant="secondary"
                    size="sm"
                    isDisabled={!enabled || frame === 0}
                    onPress={() => view.seek(frame - 1)}
                  >
                    Previous frame
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    isDisabled={!enabled || frame === last}
                    onPress={() => view.seek(frame + 1)}
                  >
                    Next frame
                  </Button>
                </div>
                {loop}
                <Select
                  aria-label="Playback speed"
                  value={String(view.speed)}
                  onChange={(v) => {
                    if (v !== null) view.playback(Number(v), view.loop);
                  }}
                  items={[0.25, 0.5, 1, 2].map((rate) => ({
                    id: String(rate),
                    label: rate + "×   ·   Playback speed",
                    icon: <Gauge />,
                  }))}
                />
                <p>
                  Enter a frame and press Enter to jump. Escape keeps the
                  current frame.
                </p>
              </>
            )}
          </>
        )}
        {fabric && layer && !invalid && (
          <FabricSettings piece={layer} enabled={enabled} run={run} />
        )}
        {layer?.fit && layer.weighted && !fabric && !invalid && (
          <>
            <Switch
              isSelected={view.bodySupport}
              isDisabled={!enabled}
              onChange={(active) => view.setBodySupport(active)}
            >
              Preview contact correction
            </Switch>
            <small>
              Helps unpainted clothing clear the body and inner layers. Turn off
              to inspect bone motion. Scans and export use the saved mesh.
            </small>
          </>
        )}
      </div>
      <div className="panelFooter">
        <Button
          isDisabled={!enabled || invalid}
          onPress={() => (draft !== null ? jump() : view.toggle())}
        >
          {draft !== null ? "Jump to frame" : time.playing ? "Pause" : "Play"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onPress={() => (draft !== null ? edit(null) : view.seek(null))}
        >
          {draft !== null ? "Cancel" : "Reference pose"}
        </Button>
      </div>
    </>
  );
}
