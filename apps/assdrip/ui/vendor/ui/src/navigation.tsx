import type { ReactNode } from "react";
import * as A from "react-aria-components";
import { ChevronRight, ChevronLeft, PanelLeft, Ellipsis } from "lucide-react";
import { cx, IconButton, Button, type BoxProps, type Props } from "./core.js";
export type TabItem = {
  id: string;
  label: ReactNode;
  icon?: ReactNode;
  isDisabled?: boolean;
  content?: ReactNode;
};
export type TabsProps = {
  label: string;
  items: readonly TabItem[];
  variant?: "line" | "segment";
  value?: string;
  defaultValue?: string;
  onChange?: (id: string) => void;
  className?: string;
};
export function Tabs({
  label,
  items,
  variant = "line",
  value,
  defaultValue,
  onChange,
  className,
}: TabsProps) {
  // A view switch without associated panels is a single-choice group.
  if (!items.some((i) => i.content !== undefined))
    return (
      <A.RadioGroup
        aria-label={label}
        orientation="horizontal"
        value={value}
        defaultValue={defaultValue ?? items.find((i) => !i.isDisabled)?.id}
        onChange={onChange}
        className={cx(
          variant === "segment" ? "py-segmented" : "py-tab-list",
          className,
        )}
      >
        {items.map((i) => (
          <A.Radio
            key={i.id}
            value={i.id}
            isDisabled={i.isDisabled}
            className="py-tab"
          >
            {i.icon}
            {i.label}
          </A.Radio>
        ))}
      </A.RadioGroup>
    );
  return (
    <A.Tabs
      className={cx("py-tabs", className)}
      selectedKey={value}
      defaultSelectedKey={defaultValue}
      onSelectionChange={(v) => onChange?.(String(v))}
    >
      <A.TabList
        aria-label={label}
        className={variant === "segment" ? "py-segmented" : "py-tab-list"}
      >
        {items.map((i) => (
          <A.Tab
            key={i.id}
            id={i.id}
            className="py-tab"
            isDisabled={i.isDisabled}
          >
            {i.icon}
            {i.label}
          </A.Tab>
        ))}
      </A.TabList>
      {items.map((i) => (
        <A.TabPanel id={i.id} key={i.id} className="py-tab-panel">
          {i.content}
        </A.TabPanel>
      ))}
    </A.Tabs>
  );
}
export function NavItem({
  children,
  icon,
  endContent,
  isActive,
  className,
  ...props
}: Props<typeof A.Button> & {
  icon?: ReactNode;
  endContent?: ReactNode;
  isActive?: boolean;
}) {
  return (
    <A.Button
      {...props}
      aria-current={isActive ? "page" : undefined}
      className={cx("py-nav", className)}
    >
      {icon}
      <span className="py-grow py-clip">{children}</span>
      {endContent}
    </A.Button>
  );
}
export function Sidebar({
  workspace,
  footer,
  children,
  label = "Workspace",
  isOpen,
  className,
  ...props
}: BoxProps & {
  workspace?: ReactNode;
  footer?: ReactNode;
  label?: string;
  isOpen?: boolean;
}) {
  return (
    <div {...props} data-open={isOpen} className={cx("py-rail", className)}>
      {workspace && <div className="py-workspace">{workspace}</div>}
      <nav aria-label={label}>{children}</nav>
      {footer && <div className="py-rail-footer">{footer}</div>}
    </div>
  );
}
export function Breadcrumb({
  items,
  label = "Breadcrumb",
}: {
  items: readonly { label: string; href?: string; onPress?: () => void }[];
  label?: string;
}) {
  return (
    <nav className="py-crumb" aria-label={label}>
      {items.map((item, i) => (
        <span key={i}>
          {i > 0 && <ChevronRight size={14} />}
          {i === items.length - 1 ? (
            <span aria-current="page">{item.label}</span>
          ) : item.href ? (
            <a href={item.href}>{item.label}</a>
          ) : (
            <button
              type="button"
              onClick={item.onPress}
              disabled={!item.onPress}
            >
              {item.label}
            </button>
          )}
        </span>
      ))}
    </nav>
  );
}
export function TopBar({
  location,
  actions,
  children,
  className,
  ...props
}: BoxProps & { location?: ReactNode; actions?: ReactNode }) {
  return (
    <div {...props} className={cx("py-topbar", className)}>
      <div className="py-line">{location}</div>
      {children}
      <div className="py-line">{actions}</div>
    </div>
  );
}
export function MobileBar({
  title,
  onMenu,
  menuLabel = "Open navigation",
  actions,
}: {
  title: ReactNode;
  onMenu: () => void;
  menuLabel?: string;
  actions?: ReactNode;
}) {
  return (
    <TopBar
      location={
        <>
          <IconButton aria-label={menuLabel} onPress={onMenu}>
            <PanelLeft />
          </IconButton>
          <span className="py-clip">{title}</span>
        </>
      }
      actions={actions}
    />
  );
}
export function Pagination({
  page,
  total,
  onChange,
  label = "Pagination",
  previousLabel = "Previous page",
  nextLabel = "Next page",
}: {
  page: number;
  total: number;
  onChange: (page: number) => void;
  label?: string;
  previousLabel?: string;
  nextLabel?: string;
}) {
  if (total < 1) return null;
  const current = Math.min(total, Math.max(1, page));
  const start = Math.max(2, Math.min(current - 1, total - 3));
  const pages = [
    1,
    ...[start, start + 1, start + 2].filter((v) => v < total),
    ...(total > 1 ? [total] : []),
  ];
  return (
    <nav aria-label={label} className="py-pages">
      <IconButton
        aria-label={previousLabel}
        isDisabled={current <= 1}
        onPress={() => onChange(current - 1)}
      >
        <ChevronLeft />
      </IconButton>
      {pages.map((n, i) => (
        <span key={n}>
          {n - (pages[i - 1] ?? 0) > 1 && <Ellipsis size={14} />}
          <Button
            aria-current={current === n ? "page" : undefined}
            variant={n === current ? "secondary" : "ghost"}
            size="sm"
            onPress={() => onChange(n)}
          >
            {n}
          </Button>
        </span>
      ))}
      <IconButton
        aria-label={nextLabel}
        isDisabled={current >= total}
        onPress={() => onChange(current + 1)}
      >
        <ChevronRight />
      </IconButton>
    </nav>
  );
}
