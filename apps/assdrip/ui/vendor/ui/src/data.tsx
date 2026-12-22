import type { ReactNode } from "react";
import { useState, useRef } from "react";
import {
  ArrowDown,
  ArrowUp,
  Check,
  Copy,
  FileCheck,
  FolderOpen,
  LayoutGrid,
  List,
  RefreshCw,
  Upload as Send,
} from "lucide-react";
import {
  Badge,
  Button,
  IconButton,
  Mesh,
  Progress,
  Spinner,
  type MeshName,
} from "./core.js";
import { Checkbox, Search, type SearchProps } from "./fields.js";
export function FileRow({
  name,
  edited,
  access,
  actions,
  icon = <FileCheck />,
  mesh = "flare",
  isSelected,
  isProcessing,
  onSelect,
  onOpen,
}: {
  name: string;
  edited: string;
  access: string;
  actions?: ReactNode;
  icon?: ReactNode;
  mesh?: MeshName;
  isSelected?: boolean;
  isProcessing?: boolean;
  onSelect?: (selected: boolean) => void;
  onOpen?: () => void;
}) {
  return (
    <div className="py-file-row" data-selected={isSelected || undefined}>
      {onSelect && (
        <Checkbox
          aria-label={name}
          isSelected={isSelected}
          onChange={onSelect}
          isDisabled={isProcessing}
        />
      )}
      <Mesh mesh={mesh}>{icon}</Mesh>
      {onOpen ? (
        <Button
          variant="ghost"
          className="py-grow py-file-title"
          onPress={onOpen}
          isDisabled={isProcessing}
        >
          <span className="py-clip">{name}</span>
        </Button>
      ) : (
        <strong className="py-grow py-clip">{name}</strong>
      )}
      {isProcessing && <Spinner label="Processing" />}
      <span className="py-edited">{edited}</span>
      <span className="py-access">{access}</span>
      <div className="py-row-actions">{actions}</div>
    </div>
  );
}
export function TableHeader({
  title,
  edited,
  access,
  selectLabel = "Select all",
  isSelected,
  isIndeterminate,
  onSelect,
  sort,
  onSort,
}: {
  title: string;
  edited: string;
  access: string;
  selectLabel?: string;
  isSelected?: boolean;
  isIndeterminate?: boolean;
  onSelect?: (selected: boolean) => void;
  sort?: "asc" | "desc";
  onSort?: () => void;
}) {
  return (
    <div className="py-file-row py-table-header">
      {onSelect && (
        <Checkbox
          aria-label={selectLabel}
          isIndeterminate={isIndeterminate}
          isSelected={isSelected}
          onChange={onSelect}
        />
      )}
      <div className="py-grow">
        {onSort ? (
          <Button
            variant="ghost"
            size="sm"
            onPress={onSort}
            aria-label={
              title + " " + (sort === "desc" ? "descending" : "ascending")
            }
          >
            {title}
            {sort === "desc" ? <ArrowDown /> : <ArrowUp />}
          </Button>
        ) : (
          title
        )}
      </div>
      <span className="py-edited">{edited}</span>
      <span className="py-access">{access}</span>
      <div className="py-row-actions" />
    </div>
  );
}
export function RequestRow({
  time,
  method,
  route,
  result,
  status,
  latency,
  action,
}: {
  time: string;
  method: string;
  route: string;
  result: string;
  status: "success" | "warning" | "error";
  latency: string;
  action?: ReactNode;
}) {
  return (
    <div className="py-request">
      <time>{time}</time>
      <Badge>{method}</Badge>
      <code className="py-code-inline py-grow">{route}</code>
      <Badge tone={status}>{result}</Badge>
      <span className="py-muted">{latency}</span>
      {action}
    </div>
  );
}
export function FilterBar({
  filters,
  view,
  onViewChange,
  gridLabel = "Grid",
  listLabel = "List",
  ...props
}: SearchProps & {
  filters?: ReactNode;
  view?: "list" | "grid";
  onViewChange?: (view: "list" | "grid") => void;
  gridLabel?: string;
  listLabel?: string;
}) {
  return (
    <div className="py-line py-filter">
      <Search compact={false} {...props} />
      {filters}
      {onViewChange && (
        <>
          <IconButton
            isActive={view === "list"}
            aria-label={listLabel}
            onPress={() => onViewChange("list")}
          >
            <List />
          </IconButton>
          <IconButton
            isActive={view === "grid"}
            aria-label={gridLabel}
            onPress={() => onViewChange("grid")}
          >
            <LayoutGrid />
          </IconButton>
        </>
      )}
    </div>
  );
}
export function Metric({
  title,
  amount,
  trend,
  series,
  start,
  end,
  action,
}: {
  title: string;
  amount: ReactNode;
  trend?: ReactNode;
  series: readonly number[];
  start: string;
  end: string;
  action?: ReactNode;
}) {
  const max = Math.max(1, ...series);
  return (
    <article className="py-panel py-metric">
      <div className="py-between py-muted">
        {title}
        {action}
      </div>
      <div className="py-line">
        <span className="py-heading-hero">{amount}</span>
        {trend}
      </div>
      <div
        role="img"
        aria-label={[title, start, end, ...series].join(", ")}
        className="py-bars"
      >
        {series.map((v, i) => (
          <span
            key={i}
            style={{ height: Math.max(0, (v / max) * 100) + "%" }}
          />
        ))}
      </div>
      <div className="py-between py-caption-regular py-muted">
        {start}
        <span>{end}</span>
      </div>
    </article>
  );
}
export function CodeBlock({
  language,
  code,
  onCopy,
  copyLabel = "Copy code",
  copiedLabel = "Copied",
  errorLabel = "Copy failed",
}: {
  language: string;
  code: string;
  onCopy?: (value: string) => Promise<void> | void;
  copyLabel?: string;
  copiedLabel?: string;
  errorLabel?: string;
}) {
  const [result, set] = useState<{ code: string; ok: boolean }>();
  const copied = result?.code === code && result.ok;
  async function copy() {
    try {
      if (onCopy) await onCopy(code);
      else await navigator.clipboard.writeText(code);
      set({ code, ok: true });
    } catch {
      set({ code, ok: false });
    }
  }
  return (
    <div className="py-code">
      <div className="py-between">
        <strong>{language}</strong>
        <span className="py-line">
          <span role="status">
            {result?.code === code && (copied ? copiedLabel : errorLabel)}
          </span>
          <IconButton aria-label={copyLabel} onPress={copy}>
            {copied ? <Check /> : <Copy />}
          </IconButton>
        </span>
      </div>
      <pre className="py-code-block">
        <code>{code}</code>
      </pre>
    </div>
  );
}
export function EmptyState({
  title,
  description,
  icon = <FolderOpen />,
  action,
}: {
  title: string;
  description: string;
  icon?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="py-empty">
      <span className="py-well">{icon}</span>
      <strong className="py-heading-title">{title}</strong>
      <span className="py-muted">{description}</span>
      {action}
    </div>
  );
}
export function Loading({ label = "Loading" }: { label?: string }) {
  return (
    <div role="status" aria-label={label} className="py-loading">
      <span />
      <div className="py-grow">
        <span />
        <span />
      </div>
      <span />
    </div>
  );
}
export type UploadProps = {
  title: string;
  formats: string;
  accept?: string;
  multiple?: boolean;
  onFiles: (files: File[]) => void;
  onBrowse?: () => void;
  isDisabled?: boolean;
  progress?: number;
  error?: string;
  chooseLabel?: string;
  retryLabel?: string;
  dragLabel?: string;
  isDragging?: boolean;
};
export function Upload({
  title,
  formats,
  accept,
  multiple = false,
  onFiles,
  onBrowse,
  isDisabled,
  progress,
  error,
  chooseLabel = "Choose file",
  retryLabel = "Try again",
  dragLabel = "Drop files",
  isDragging,
}: UploadProps) {
  const [hover, setHover] = useState(false);
  const pending = progress != null && !error,
    disabled = isDisabled || pending;
  const deliver = (items: FileList | null) => {
    if (items?.length && !disabled)
      onFiles(Array.from(items).slice(0, multiple ? items.length : 1));
  };
  const drag = !disabled && (isDragging || hover);
  return (
    <div
      className="py-upload"
      data-drag={drag || undefined}
      data-error={!!error || undefined}
      onDragOver={(e) => {
        e.preventDefault();
        if (!disabled) setHover(true);
      }}
      onDragLeave={(e) => {
        if (
          !(e.relatedTarget instanceof Node) ||
          !e.currentTarget.contains(e.relatedTarget)
        )
          setHover(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setHover(false);
        deliver(e.dataTransfer.files);
      }}
    >
      <Send size={22} />
      <strong>{drag ? dragLabel : title}</strong>
      {error ? (
        <span role="alert">{error}</span>
      ) : (
        <span className="py-muted">{formats}</span>
      )}
      {pending ? (
        <Progress aria-label={title} value={progress} />
      ) : (
        <Browse
          label={error ? retryLabel : chooseLabel}
          onBrowse={onBrowse}
          disabled={disabled}
          accept={accept}
          multiple={multiple}
          onFiles={deliver}
          retry={!!error}
        />
      )}
    </div>
  );
}
function Browse({
  label,
  onBrowse,
  disabled,
  accept,
  multiple,
  onFiles,
  retry,
}: {
  label: string;
  onBrowse?: () => void;
  disabled?: boolean;
  accept?: string;
  multiple: boolean;
  onFiles: (files: FileList | null) => void;
  retry: boolean;
}) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        ref={input}
        hidden
        type="file"
        accept={accept}
        multiple={multiple}
        onChange={(e) => {
          onFiles(e.target.files);
          e.target.value = "";
        }}
      />
      <Button
        variant="secondary"
        size="sm"
        isDisabled={disabled}
        onPress={onBrowse ?? (() => input.current?.click())}
        startContent={retry ? <RefreshCw /> : null}
      >
        {label}
      </Button>
    </>
  );
}
