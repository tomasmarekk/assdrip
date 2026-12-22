import type { ReactNode } from "react";
import { ArrowUpRight, Check, CircleAlert, ImagePlus } from "lucide-react";
import * as A from "react-aria-components";
import {
  Badge,
  Button,
  Mesh,
  Progress,
  cx,
  type MeshName,
  type Props,
  type BoxProps,
} from "./core.js";
import { Select, Switch, type SelectItem } from "./fields.js";
export function BoardSettings({
  tabs,
  collection,
  view,
  size,
  spacing,
  toggle,
  access,
  className,
  ...props
}: BoxProps & {
  tabs: ReactNode;
  collection: ReactNode;
  view: ReactNode;
  size: ReactNode;
  spacing: ReactNode;
  toggle: ReactNode;
  access: ReactNode;
}) {
  return (
    <div {...props} className={cx("py-settings", className)}>
      {tabs}
      {collection}
      {view}
      {size}
      {spacing}
      {toggle}
      <div className="py-between">{access}</div>
    </div>
  );
}
export type ReferenceProps = Props<typeof A.Button> & {
  state?: "empty" | "filled" | "error";
  cover?: MeshName;
};
export function Reference({
  children,
  state = "empty",
  className,
  cover = "umber",
  ...props
}: ReferenceProps) {
  return (
    <A.Button
      {...props}
      data-state={state}
      className={cx("py-reference", className)}
    >
      {state === "filled" ? (
        <>
          <Mesh mesh={cover} />
          <Check />
        </>
      ) : state === "error" ? (
        <CircleAlert />
      ) : (
        <ImagePlus />
      )}
      <span>{children}</span>
    </A.Button>
  );
}
export function TemplateExample({
  name,
  mesh,
  onUse,
  useLabel = "Use",
}: {
  name: string;
  mesh: MeshName;
  onUse: () => void;
  useLabel?: string;
}) {
  return (
    <article className="py-example">
      <Mesh mesh={mesh}>
        <ArrowUpRight />
      </Mesh>
      <div className="py-between">
        <strong>{name}</strong>
        <Button
          size="sm"
          variant="secondary"
          aria-label={useLabel + " " + name}
          onPress={onUse}
        >
          {useLabel}
        </Button>
      </div>
    </article>
  );
}
export function TemplateConfiguration({
  references,
  controls,
  note,
  review,
  action,
  className,
  ...props
}: BoxProps & {
  references: ReactNode;
  controls: ReactNode;
  note: ReactNode;
  review: ReactNode;
  action: ReactNode;
}) {
  return (
    <div {...props} className={cx("py-panel py-template", className)}>
      {references}
      {controls}
      {note}
      {review}
      {action}
    </div>
  );
}
type SettingControl =
  | { kind: "toggle"; selected: boolean; onChange: (value: boolean) => void }
  | {
      kind: "select";
      items: readonly SelectItem[];
      value: string;
      onChange: (id: string) => void;
    }
  | { kind: "action" | "danger"; actionLabel: string; onPress: () => void };
export type SettingProps = SettingControl & {
  title: string;
  description: string;
  isDisabled?: boolean;
};
export function Setting(p: SettingProps) {
  return (
    <div className="py-setting">
      <div className="py-grow py-stack">
        <strong>{p.title}</strong>
        <span className="py-muted">{p.description}</span>
      </div>
      {p.kind === "toggle" ? (
        <Switch
          aria-label={p.title}
          isSelected={p.selected}
          onChange={p.onChange}
          isDisabled={p.isDisabled}
        />
      ) : p.kind === "select" ? (
        <Select
          aria-label={p.title}
          value={p.value}
          items={p.items}
          onChange={(id) => {
            if (id !== null) p.onChange(id);
          }}
          isDisabled={p.isDisabled}
        />
      ) : (
        <Button
          variant={p.kind === "danger" ? "danger" : "secondary"}
          isDisabled={p.isDisabled}
          onPress={p.onPress}
        >
          {p.actionLabel}
        </Button>
      )}
    </div>
  );
}
export function Member({
  initials,
  name,
  team,
  status,
  statusLabel,
  role,
  actions,
}: {
  initials: string;
  name: string;
  team: string;
  status: "active" | "invited" | "inactive";
  statusLabel?: string;
  role: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="py-member">
      <span className="py-initials">{initials}</span>
      <div className="py-stack py-grow">
        <strong>{name}</strong>
        <span className="py-muted">{team}</span>
      </div>
      <Badge
        tone={
          status === "active"
            ? "success"
            : status === "invited"
              ? "warning"
              : "neutral"
        }
      >
        {statusLabel ?? status[0]?.toUpperCase() + status.slice(1)}
      </Badge>
      {role}
      {actions}
    </div>
  );
}
export function Plan({
  plan,
  status,
  usage,
  value,
  frequency,
  action,
}: {
  plan: string;
  status?: ReactNode;
  usage: string;
  value: number;
  frequency: string;
  action?: ReactNode;
}) {
  return (
    <div className="py-panel py-plan">
      <div className="py-between">
        <span className="py-heading-section">{plan}</span>
        {status}
      </div>
      <span>{usage}</span>
      <Progress aria-label={plan} value={value} />
      <span className="py-muted">{frequency}</span>
      {action}
    </div>
  );
}
