import {
  type ReactNode,
  type ReactElement,
  useState,
  useMemo,
  useEffect,
} from "react";
import * as A from "react-aria-components";
import {
  Check,
  CircleAlert,
  CircleCheck,
  Info,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  cx,
  useTheme,
  IconButton,
  Mesh,
  type MeshName,
  type Tone,
} from "./core.js";
import { Search } from "./fields.js";
export type MenuAction = {
  id: string;
  label: string;
  icon?: ReactNode;
  shortcut?: string;
  isDisabled?: boolean;
  danger?: boolean;
  checked?: boolean;
  onPress?: () => void;
};
export function MenuItem({ item }: { item: MenuAction }) {
  return (
    <A.MenuItem
      id={item.id}
      textValue={item.label}
      className="py-menu-item"
      data-danger={item.danger || undefined}
      isDisabled={item.isDisabled}
      onAction={item.onPress}
    >
      {item.icon}
      <span className="py-grow">{item.label}</span>
      {item.checked && <Check size={16} aria-label="Checked" />}
      {item.shortcut && <kbd>{item.shortcut}</kbd>}
    </A.MenuItem>
  );
}
export function Menu({
  label,
  trigger,
  items,
  onAction,
  placement = "bottom end",
}: {
  label: string;
  trigger: ReactElement;
  items: readonly MenuAction[];
  onAction?: (id: string) => void;
  placement?: A.PopoverProps["placement"];
}) {
  const theme = useTheme();
  return (
    <A.MenuTrigger>
      {trigger}
      <A.Popover
        data-theme={theme}
        className="py-ui py-popover py-menu-pop"
        placement={placement}
      >
        <A.Menu
          className="py-list"
          aria-label={label}
          onAction={(key) => onAction?.(String(key))}
        >
          {items.map((item) => (
            <MenuItem key={item.id} item={item} />
          ))}
        </A.Menu>
      </A.Popover>
    </A.MenuTrigger>
  );
}
export function Tooltip({
  children,
  content,
  delay = 400,
  placement = "top",
}: {
  children: ReactElement;
  content: ReactNode;
  delay?: number;
  placement?: A.TooltipProps["placement"];
}) {
  const theme = useTheme();
  return (
    <A.TooltipTrigger delay={delay}>
      {children}
      <A.Tooltip
        data-theme={theme}
        className="py-ui py-tip"
        placement={placement}
      >
        {content}
      </A.Tooltip>
    </A.TooltipTrigger>
  );
}
export type FeedbackProps = {
  children: ReactNode;
  tone?: Exclude<Tone, "creative" | "neutral">;
  onDismiss?: () => void;
  dismissLabel?: string;
  action?: ReactNode;
};
const symbols = {
  info: Info,
  success: CircleCheck,
  warning: TriangleAlert,
  error: CircleAlert,
};
function Feedback({
  children,
  title,
  tone = "info",
  onDismiss,
  dismissLabel = "Dismiss",
  action,
  toast,
}: { title?: ReactNode; toast?: boolean } & FeedbackProps) {
  const Icon = symbols[tone];
  return (
    <div
      role={tone === "error" ? "alert" : "status"}
      data-tone={tone}
      className={toast ? "py-toast" : "py-banner"}
    >
      <Icon size={20} />
      <div className="py-grow">
        {title && <strong>{title}</strong>}
        <div>{children}</div>
      </div>
      {action}
      {onDismiss && (
        <IconButton aria-label={dismissLabel} onPress={onDismiss}>
          <X />
        </IconButton>
      )}
    </div>
  );
}
export function Toast(props: FeedbackProps) {
  return <Feedback {...props} toast />;
}
export function Banner(props: FeedbackProps & { title: ReactNode }) {
  return <Feedback {...props} />;
}
export type DialogProps = {
  title: ReactNode;
  children: ReactNode;
  description?: ReactNode;
  footer?: ReactNode;
  trigger?: ReactElement;
  isOpen?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  isDismissable?: boolean;
  closeLabel?: string;
  className?: string;
  cover?: MeshName;
};
export function Dialog({
  title,
  children,
  description,
  footer,
  trigger,
  isOpen,
  defaultOpen,
  onOpenChange,
  isDismissable = true,
  closeLabel = "Close",
  className,
  cover,
}: DialogProps) {
  const theme = useTheme(),
    state = { isOpen, defaultOpen, onOpenChange };
  const modal = (
    <A.ModalOverlay
      {...(!trigger ? state : {})}
      isDismissable={isDismissable}
      className="py-backdrop"
    >
      <A.Modal
        data-theme={theme}
        className={cx(
          "py-ui py-dialog",
          !!cover && "py-feature-dialog",
          className,
        )}
      >
        <A.Dialog className="py-dialog-body">
          {({ close }) => (
            <>
              {cover && <Mesh mesh={cover} />}
              <div className="py-between">
                <A.Heading
                  slot="title"
                  className={cover ? "py-heading-dialog" : "py-heading-panel"}
                >
                  {title}
                </A.Heading>
                <IconButton aria-label={closeLabel} onPress={close}>
                  <X />
                </IconButton>
              </div>
              {description && <div className="py-muted">{description}</div>}
              {children}
              {footer && <div className="py-dialog-footer">{footer}</div>}
            </>
          )}
        </A.Dialog>
      </A.Modal>
    </A.ModalOverlay>
  );
  return trigger ? (
    <A.DialogTrigger {...state}>
      {trigger}
      {modal}
    </A.DialogTrigger>
  ) : (
    modal
  );
}
export function FeatureDialog({ cover = "tide", ...props }: DialogProps) {
  return <Dialog cover={cover} {...props} />;
}
export type CommandMenuProps = {
  label: string;
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  items: readonly MenuAction[];
  onAction?: (id: string) => void;
  emptyText?: string;
  placeholder?: string;
};
export function CommandMenu({
  label,
  isOpen,
  onOpenChange,
  items,
  onAction,
  emptyText = "No matching actions",
  placeholder,
}: CommandMenuProps) {
  const [query, setQuery] = useState(""),
    [active, setActive] = useState(0);
  const filtered = useMemo(
    () =>
      items.filter((i) =>
        i.label.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
      ),
    [items, query],
  );
  const enabled = filtered.filter((i) => !i.isDisabled);
  const chosen = enabled[active] ?? enabled[0];
  useEffect(() => {
    if (!isOpen) {
      setQuery("");
      setActive(0);
    }
  }, [isOpen]);
  function invoke(i: MenuAction) {
    if (i.isDisabled) return;
    onOpenChange(false);
    i.onPress?.();
    onAction?.(i.id);
  }
  return (
    <Dialog
      title={label}
      isOpen={isOpen}
      onOpenChange={onOpenChange}
      className="py-command"
    >
      <div
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (
            e.key === "Enter" &&
            chosen &&
            e.target instanceof HTMLInputElement
          ) {
            e.preventDefault();
            invoke(chosen);
          }
          if (
            enabled.length &&
            e.target instanceof HTMLInputElement &&
            (e.key === "ArrowDown" || e.key === "ArrowUp")
          ) {
            e.preventDefault();
            setActive(
              (active + (e.key === "ArrowDown" ? 1 : -1) + enabled.length) %
                enabled.length,
            );
          }
        }}
      >
        <Search
          autoFocus
          compact={false}
          label={label}
          placeholder={placeholder}
          value={query}
          onChange={(v) => {
            setQuery(v);
            setActive(0);
          }}
        />
        <div className="py-options" aria-label={label} role="group">
          {filtered.map((i) => (
            <button
              type="button"
              key={i.id}
              className="py-menu-item"
              disabled={i.isDisabled}
              data-current={i === chosen || undefined}
              onClick={() => invoke(i)}
              ref={(n) => {
                if (n && i === chosen) n.scrollIntoView({ block: "nearest" });
              }}
            >
              {i.icon}
              <span className="py-grow">{i.label}</span>
              <kbd>{i.shortcut}</kbd>
            </button>
          ))}
          {!filtered.length && <div className="py-muted">{emptyText}</div>}
        </div>
        <span className="py-sr" role="status">
          {chosen?.label ?? emptyText}
        </span>
      </div>
    </Dialog>
  );
}
