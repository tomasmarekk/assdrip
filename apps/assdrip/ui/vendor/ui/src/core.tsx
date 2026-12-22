import {
  createContext,
  useContext,
  useState,
  type ComponentPropsWithRef,
  type ReactNode,
} from "react";
import * as Aria from "react-aria-components";
import { LoaderCircle, LucideProvider } from "lucide-react";
import type { TextStyle } from "./tokens.js";

export type Theme = "dark" | "light";
export type Size = "sm" | "md" | "lg";
export type Tone =
  "neutral" | "info" | "success" | "warning" | "error" | "creative";
export type Variant = "primary" | "secondary" | "ghost" | "danger";
export type MeshName =
  "coast" | "flare" | "iris" | "tide" | "haze" | "bloom" | "grove" | "umber";
export type Named = { label: string };
export type BoxProps = ComponentPropsWithRef<"div">;
export type Props<T extends React.ElementType> = Omit<
  ComponentPropsWithRef<T>,
  "className" | "children"
> & { className?: string; children?: ReactNode };
export const cx = (...v: (string | undefined | false)[]) =>
  v.filter(Boolean).join(" ");
const ThemeContext = createContext<Theme>("dark");
export function useTheme() {
  return useContext(ThemeContext);
}
export function UIProvider({
  theme,
  children,
  className,
  ...props
}: BoxProps & { theme?: Theme }) {
  const inherited = useTheme(),
    value = theme ?? inherited;
  return (
    <ThemeContext.Provider value={value}>
      <LucideProvider size={16} strokeWidth={1.8}>
        <div {...props} className={cx("py-ui", className)} data-theme={value}>
          {children}
        </div>
      </LucideProvider>
    </ThemeContext.Provider>
  );
}
export function useControllable<T>(
  value: T | undefined,
  initial: T,
  onChange?: (next: T) => void,
) {
  const [state, set] = useState(initial);
  return [
    value === undefined ? state : value,
    (next: T) => {
      if (value === undefined) set(next);
      onChange?.(next);
    },
  ] as const;
}
export function Text({
  as: Tag = "span",
  variant = "body-regular",
  muted,
  className,
  ...props
}: React.HTMLAttributes<HTMLElement> & {
  as?: "span" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "strong" | "code";
  variant?: TextStyle;
  muted?: boolean;
}) {
  return (
    <Tag
      {...props}
      className={cx("py-text", "py-" + variant, muted && "py-muted", className)}
    />
  );
}
export function Panel({ className, ...props }: BoxProps) {
  return <div {...props} className={cx("py-panel", className)} />;
}
export function Mesh({
  mesh = "coast",
  className,
  ...props
}: ComponentPropsWithRef<"span"> & { mesh?: MeshName }) {
  return (
    <span {...props} className={cx("py-mesh", className)} data-mesh={mesh} />
  );
}
export function Mark({
  mesh = "coast",
  className,
  ...props
}: BoxProps & { mesh?: MeshName }) {
  return (
    <div
      aria-hidden="true"
      {...props}
      className={cx("py-mark", className)}
      data-mesh={mesh}
    />
  );
}
export function Spinner({
  label = "Loading",
  size = 16,
}: {
  label?: string;
  size?: number;
}) {
  return (
    <span role="status" aria-label={label} className="py-spinner">
      <LoaderCircle aria-hidden size={size} />
    </span>
  );
}
const buttonSize = { sm: "s", md: "m", lg: "l" } as const;
export type ButtonProps = Props<typeof Aria.Button> & {
  variant?: Variant;
  size?: Size;
  startContent?: ReactNode;
  endContent?: ReactNode;
  isLoading?: boolean;
  loadingLabel?: string;
};
export function Button({
  variant = "primary",
  size = "md",
  isLoading,
  isPending,
  loadingLabel,
  startContent,
  endContent,
  children,
  className,
  ...props
}: ButtonProps) {
  const busy = !!(isLoading || isPending);
  return (
    <Aria.Button
      type="button"
      {...props}
      isPending={busy}
      className={cx("py-button", className)}
      data-kind={variant}
      data-size={buttonSize[size]}
    >
      {busy ? <Spinner label={loadingLabel} /> : startContent}
      {children}
      {endContent}
    </Aria.Button>
  );
}
export type IconButtonProps = Omit<Props<typeof Aria.Button>, "aria-label"> & {
  "aria-label": string;
  variant?: "ghost" | "outline" | "solid" | "circle";
  isActive?: boolean;
};
export function IconButton({
  variant = "ghost",
  className,
  isActive,
  ...props
}: IconButtonProps) {
  return (
    <Aria.Button
      type="button"
      {...props}
      aria-pressed={isActive}
      className={cx("py-icon", className)}
      data-shape={variant === "circle" ? "circle" : undefined}
      data-kind={
        variant === "outline"
          ? "secondary"
          : variant === "ghost"
            ? "ghost"
            : "primary"
      }
    />
  );
}
export type LinkProps = Props<typeof Aria.Link> & {
  variant?: "text" | Variant;
  size?: Size;
};
export function Link({
  className,
  variant = "text",
  size = "md",
  ...props
}: LinkProps) {
  const isText = variant === "text";
  return (
    <Aria.Link
      {...props}
      className={cx(isText ? "py-link" : "py-button", className)}
      data-kind={isText ? undefined : variant}
      data-size={isText ? undefined : buttonSize[size]}
    />
  );
}
export function Badge({
  tone = "neutral",
  size = "sm",
  className,
  ...props
}: ComponentPropsWithRef<"span"> & { tone?: Tone; size?: "sm" | "md" }) {
  return (
    <span
      {...props}
      className={cx("py-badge", className)}
      data-tone={tone}
      data-size={size}
    />
  );
}
export function Progress({
  className,
  ...props
}: Props<typeof Aria.ProgressBar>) {
  return (
    <Aria.ProgressBar {...props} className={cx("py-progress", className)}>
      {({ percentage }) => (
        <span
          style={{ width: percentage == null ? "35%" : percentage + "%" }}
        />
      )}
    </Aria.ProgressBar>
  );
}
