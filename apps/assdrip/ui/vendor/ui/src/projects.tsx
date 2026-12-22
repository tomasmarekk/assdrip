import type { ReactNode } from "react";
import {
  ArrowUp,
  Calendar,
  ChevronRight,
  ClipboardList,
  Folder,
  MessagesSquare,
  Plus,
  X,
} from "lucide-react";
import * as A from "react-aria-components";
import {
  Badge,
  IconButton,
  Mark,
  Mesh,
  cx,
  useControllable,
  type MeshName,
  type Props,
  type BoxProps,
} from "./core.js";
import { Checkbox } from "./fields.js";
import { Tabs, type TabItem } from "./navigation.js";
type CoverProps = Omit<Props<typeof A.Button>, "title" | "children"> & {
  title: string;
  description: string;
  mesh?: MeshName;
};
export function Tile({
  title,
  description,
  mesh = "flare",
  className,
  ...props
}: CoverProps) {
  return (
    <A.Button {...props} className={cx("py-tile", className)}>
      <Mesh mesh={mesh} />
      <span className="py-stack">
        <strong className="py-clip">{title}</strong>
        <span className="py-clip py-muted py-compact-regular">
          {description}
        </span>
      </span>
    </A.Button>
  );
}
export function Shortcut({
  children,
  icon,
  className,
  ...props
}: Props<typeof A.Button> & { icon: ReactNode }) {
  return (
    <A.Button {...props} className={cx("py-shortcut", className)}>
      <span>{icon}</span>
      <span className="py-clip">{children}</span>
    </A.Button>
  );
}
export type ComposerProps = {
  label: string;
  placeholder?: string;
  value?: string;
  defaultValue?: string;
  onChange?: (value: string) => void;
  onSubmit: (value: string) => void;
  onAttach?: () => void;
  startContent?: ReactNode;
  endContent?: ReactNode;
  isDisabled?: boolean;
  isPending?: boolean;
  submitLabel?: string;
  attachLabel?: string;
  className?: string;
};
export function Composer({
  label,
  placeholder,
  value,
  defaultValue,
  onChange,
  onSubmit,
  startContent = <Mark />,
  endContent,
  isDisabled,
  isPending,
  submitLabel = "Submit",
  attachLabel = "Attach",
  onAttach,
  className,
}: ComposerProps) {
  const [text, set] = useControllable(value, defaultValue ?? "", onChange);
  return (
    <form
      className={cx("py-composer", className)}
      aria-label={label}
      onSubmit={(e) => {
        e.preventDefault();
        if (text.trim() && !isDisabled && !isPending) onSubmit(text.trim());
      }}
    >
      {startContent}
      {onAttach && (
        <IconButton
          aria-label={attachLabel}
          isDisabled={isDisabled || isPending}
          onPress={onAttach}
        >
          <Plus />
        </IconButton>
      )}
      <A.Input
        aria-label={label}
        value={text}
        placeholder={placeholder}
        disabled={isDisabled}
        onChange={(e) => set(e.target.value)}
      />
      {endContent}
      <IconButton
        type="submit"
        variant="circle"
        aria-label={submitLabel}
        isPending={isPending}
        isDisabled={isDisabled || !text.trim()}
      >
        <ArrowUp />
      </IconButton>
    </form>
  );
}
export function MobileComposer({ className, ...props }: ComposerProps) {
  return (
    <Composer {...props} className={cx("py-mobile-composer", className)} />
  );
}
export function Brief({
  label,
  placeholder,
  value,
  defaultValue,
  onChange,
  onSubmit,
  sections,
  section,
  onSectionChange,
  onClose,
  closeLabel = "Close",
  submitLabel = "Submit",
  startContent,
  endContent,
  className,
  isDisabled,
  isPending,
}: Omit<ComposerProps, "onAttach" | "attachLabel"> & {
  sections: readonly TabItem[];
  section?: string;
  onSectionChange?: (id: string) => void;
  onClose?: () => void;
  closeLabel?: string;
}) {
  const [text, set] = useControllable(value, defaultValue ?? "", onChange);
  return (
    <form
      className={cx("py-brief", className)}
      aria-label={label}
      onSubmit={(e) => {
        e.preventDefault();
        if (text.trim() && !isDisabled && !isPending) onSubmit(text.trim());
      }}
    >
      <div className="py-between">
        <Tabs
          label={label}
          items={sections}
          variant="segment"
          value={section}
          onChange={onSectionChange}
        />
        {onClose && (
          <IconButton aria-label={closeLabel} onPress={onClose}>
            <X />
          </IconButton>
        )}
      </div>
      <A.TextArea
        rows={2}
        placeholder={placeholder}
        value={text}
        disabled={isDisabled}
        aria-label={label}
        onChange={(e) => set(e.target.value)}
      />
      <div className="py-between">
        <div className="py-line">{startContent}</div>
        <div className="py-line">
          {endContent}
          <IconButton
            type="submit"
            variant="solid"
            aria-label={submitLabel}
            isPending={isPending}
            isDisabled={isDisabled || !text.trim()}
          >
            <ArrowUp />
          </IconButton>
        </div>
      </div>
    </form>
  );
}
export type CollectionProps = {
  title: string;
  detail: string;
  cover?: MeshName;
  icon?: ReactNode;
  actions?: ReactNode;
  onPress?: () => void;
  className?: string;
};
export function Collection({
  title,
  detail,
  cover = "coast",
  icon = <Folder />,
  actions,
  onPress,
  className,
}: CollectionProps) {
  const body = (
    <>
      <Mesh mesh={cover}>
        <span className="py-cover-symbol">{icon}</span>
      </Mesh>
      <span className="py-stack">
        <strong className="py-heading-title py-clip">{title}</strong>
        <span className="py-muted py-compact-regular py-clip">{detail}</span>
      </span>
    </>
  );
  return (
    <article className={cx("py-collection", className)}>
      {onPress ? (
        <A.Button className="py-collection-body" onPress={onPress}>
          {body}
        </A.Button>
      ) : (
        <div className="py-collection-body">{body}</div>
      )}
      {actions && <div className="py-collection-actions">{actions}</div>}
    </article>
  );
}
export type TaskProps = {
  state: "open" | "review" | "done";
  subject: string;
  owner: string;
  date: string;
  onChange: (done: boolean) => void;
  actions?: ReactNode;
  icon?: ReactNode;
  statusLabel?: string;
  isDisabled?: boolean;
};
export function Task({
  subject,
  owner,
  date,
  onChange,
  state,
  actions,
  statusLabel,
  icon = <Calendar />,
  isDisabled,
}: TaskProps) {
  return (
    <div className="py-task" data-state={state}>
      <Checkbox
        aria-label={subject}
        isSelected={state === "done"}
        onChange={onChange}
        isDisabled={isDisabled}
      />
      <span className="py-grow py-label">{subject}</span>
      <span className="py-task-state">
        <Badge
          tone={
            state === "done"
              ? "success"
              : state === "review"
                ? "warning"
                : "neutral"
          }
        >
          {statusLabel ??
            { open: "Open", review: "In review", done: "Done" }[state]}
        </Badge>
      </span>
      <span className="py-muted py-owner">{owner}</span>
      <span className="py-muted py-line">
        {icon}
        {date}
      </span>
      {actions}
    </div>
  );
}
type NoteProps = { author: string; time: string; children: ReactNode };
export function ChatBubble({ author, time, children }: NoteProps) {
  return (
    <div className="py-chat">
      <div className="py-between">
        <strong>{author}</strong>
        <span className="py-caption-regular py-muted">{time}</span>
      </div>
      {children}
    </div>
  );
}
export function Decision({
  author,
  time,
  initials,
  children,
  action,
  status,
}: NoteProps & { initials: string; action?: ReactNode; status?: ReactNode }) {
  return (
    <article className="py-decision">
      <div className="py-line">
        <span className="py-initials">{initials}</span>
        <strong className="py-grow">{author}</strong>
        <span className="py-muted">{time}</span>
      </div>
      <div>{children}</div>
      {(action || status) && (
        <div className="py-between">
          {status}
          {action}
        </div>
      )}
    </article>
  );
}
export function ReviewBar({
  title,
  details,
  icon = <ClipboardList />,
  children,
  className,
  ...props
}: Omit<BoxProps, "title"> & {
  title: ReactNode;
  details: ReactNode;
  icon?: ReactNode;
}) {
  return (
    <div {...props} className={cx("py-review-bar", className)}>
      <span className="py-well">{icon}</span>
      <div className="py-stack py-grow">
        <strong>{title}</strong>
        <span className="py-muted py-compact-regular">{details}</span>
      </div>
      {children}
    </div>
  );
}
export function Reviewer({
  name,
  description,
  mesh = "tide",
  status,
  children,
}: {
  name: string;
  description: string;
  mesh?: MeshName;
  status?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="py-line py-reviewer">
      <Mark mesh={mesh} />
      <div className="py-stack py-grow">
        <strong>{name}</strong>
        <span className="py-muted">{description}</span>
      </div>
      {status}
      {children}
    </div>
  );
}
export function ReviewRequest({
  name,
  request,
  outcome,
  due,
  when,
  icon = <MessagesSquare />,
  onPress,
  statusLabel,
}: {
  name: string;
  request: string;
  outcome: "approved" | "overdue" | "pending";
  due: string;
  when: string;
  icon?: ReactNode;
  onPress: () => void;
  statusLabel?: string;
}) {
  return (
    <A.Button onPress={onPress} className="py-review-request">
      <span className="py-well">{icon}</span>
      <span className="py-stack py-grow">
        <strong>{name}</strong>
        <span className="py-muted">{request}</span>
      </span>
      <Badge
        tone={
          outcome === "approved"
            ? "success"
            : outcome === "overdue"
              ? "error"
              : "warning"
        }
      >
        {statusLabel ?? outcome[0]?.toUpperCase() + outcome.slice(1)}
      </Badge>
      <span>{due}</span>
      <span className="py-muted">{when}</span>
      <ChevronRight size={16} />
    </A.Button>
  );
}
