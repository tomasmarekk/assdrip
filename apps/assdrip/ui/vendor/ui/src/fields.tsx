import { useId, type ReactNode } from "react";
import * as A from "react-aria-components";
import {
  Check,
  ChevronDown,
  CircleAlert,
  CircleCheck,
  Minus,
  Search as Find,
  X,
} from "lucide-react";
import {
  cx,
  useControllable,
  useTheme,
  IconButton,
  type Props,
} from "./core.js";
export type HelperProps = {
  tone?: "hint" | "success" | "error";
  children: ReactNode;
  id?: string;
};
export function Helper({ tone = "hint", children, id }: HelperProps) {
  return (
    <span id={id} className="py-helper" data-tone={tone}>
      {tone === "error" ? (
        <CircleAlert size={14} />
      ) : tone === "success" ? (
        <CircleCheck size={14} />
      ) : null}
      {children}
    </span>
  );
}
type AccessibleName =
  | { label: ReactNode; "aria-label"?: string }
  | { label?: never; "aria-label": string };
type Common = AccessibleName & {
  description?: ReactNode;
  errorMessage?: ReactNode;
  placeholder?: string;
};
function Message({
  description,
  errorMessage,
}: Pick<Common, "description" | "errorMessage">) {
  return (
    <>
      {description && (
        <A.Text slot="description" className="py-helper">
          {description}
        </A.Text>
      )}
      {errorMessage && (
        <A.FieldError className="py-helper" data-tone="error">
          {errorMessage}
        </A.FieldError>
      )}
    </>
  );
}
export type InputProps = Omit<
  Props<typeof A.TextField>,
  "children" | "aria-label"
> &
  Common & {
    startContent?: ReactNode;
    endContent?: ReactNode;
    inputRef?: React.Ref<HTMLInputElement>;
  };
export function Input({
  label,
  description,
  errorMessage,
  placeholder,
  startContent,
  endContent,
  inputRef,
  className,
  isInvalid,
  ...props
}: InputProps) {
  return (
    <A.TextField
      {...props}
      isInvalid={isInvalid ?? !!errorMessage}
      className={cx("py-control", className)}
    >
      {label && <A.Label>{label}</A.Label>}
      <div className="py-field">
        {startContent}
        <A.Input ref={inputRef} placeholder={placeholder} />
        {endContent}
      </div>
      <Message {...{ description, errorMessage }} />
    </A.TextField>
  );
}
export type TextAreaProps = Omit<
  InputProps,
  "startContent" | "inputRef" | "type"
> & {
  showCount?: boolean;
  rows?: number;
  inputRef?: React.Ref<HTMLTextAreaElement>;
};
export function TextArea({
  label,
  description,
  errorMessage,
  placeholder,
  showCount,
  rows = 4,
  inputRef,
  className,
  isInvalid,
  endContent,
  value,
  defaultValue,
  onChange,
  ...props
}: TextAreaProps) {
  const [text, set] = useControllable(value, defaultValue ?? "", onChange);
  return (
    <A.TextField
      {...props}
      isInvalid={isInvalid ?? !!errorMessage}
      value={text}
      onChange={set}
      className={cx("py-control", className)}
    >
      {label && <A.Label>{label}</A.Label>}
      <div className="py-textarea">
        <A.TextArea ref={inputRef} placeholder={placeholder} rows={rows} />
        {(showCount || endContent) && (
          <div className="py-line">
            {endContent}
            {showCount && (
              <span className="py-counter">
                {text.length}
                {props.maxLength != null ? " / " + props.maxLength : ""}
              </span>
            )}
          </div>
        )}
      </div>
      <Message {...{ description, errorMessage }} />
    </A.TextField>
  );
}
export type SearchProps = Omit<Props<typeof A.SearchField>, "children"> & {
  label: string;
  placeholder?: string;
  shortcut?: string;
  clearLabel?: string;
  compact?: boolean;
  inputRef?: React.Ref<HTMLInputElement>;
};
export function Search({
  label,
  placeholder,
  shortcut,
  compact = true,
  inputRef,
  clearLabel = "Clear search",
  className,
  ...props
}: SearchProps) {
  return (
    <A.SearchField
      {...props}
      aria-label={label}
      className={cx(
        "py-search py-field",
        compact && "py-compact-search",
        className,
      )}
    >
      <Find />
      <A.Input ref={inputRef} placeholder={placeholder ?? label} />
      <IconButton aria-label={clearLabel}>
        <X />
      </IconButton>
      {shortcut && <kbd>{shortcut}</kbd>}
    </A.SearchField>
  );
}
export type SelectItem = {
  id: string;
  label: string;
  icon?: ReactNode;
  isDisabled?: boolean;
};
export type SelectProps = Common & {
  items: readonly SelectItem[];
  value?: string | null;
  defaultValue?: string;
  onChange?: (value: string | null) => void;
  name?: string;
  isDisabled?: boolean;
  isRequired?: boolean;
  isInvalid?: boolean;
  className?: string;
  autoFocus?: boolean;
};
export function Select({
  label,
  items,
  description,
  errorMessage,
  placeholder = "Choose…",
  className,
  isInvalid,
  ...props
}: SelectProps) {
  const theme = useTheme();
  return (
    <A.Select
      {...props}
      onChange={(v) => props.onChange?.(v == null ? null : String(v))}
      placeholder={placeholder}
      isInvalid={isInvalid ?? !!errorMessage}
      className={cx("py-control", className)}
    >
      {label && <A.Label>{label}</A.Label>}
      <A.Button className="py-field py-select-trigger">
        <A.SelectValue />
        <ChevronDown />
      </A.Button>
      <Message {...{ description, errorMessage }} />
      <A.Popover
        data-theme={theme}
        className="py-ui py-popover py-select-pop"
        offset={6}
      >
        <A.ListBox className="py-list">
          {items.map((i) => (
            <A.ListBoxItem
              key={i.id}
              id={i.id}
              textValue={i.label}
              isDisabled={i.isDisabled}
              className="py-menu-item"
            >
              {({ isSelected }) => (
                <>
                  {i.icon}
                  <span className="py-grow">{i.label}</span>
                  {isSelected && <Check size={16} />}
                </>
              )}
            </A.ListBoxItem>
          ))}
        </A.ListBox>
      </A.Popover>
    </A.Select>
  );
}
export function Checkbox({
  children,
  className,
  ...props
}: Props<typeof A.Checkbox>) {
  return (
    <A.Checkbox {...props} className={cx("py-choice", className)}>
      {({ isSelected, isIndeterminate }) => (
        <>
          <span className="py-check">
            {isIndeterminate ? <Minus /> : isSelected ? <Check /> : null}
          </span>
          {children}
        </>
      )}
    </A.Checkbox>
  );
}
export function RadioGroup({
  label,
  children,
  className,
  ...props
}: Props<typeof A.RadioGroup> & { label?: string }) {
  return (
    <A.RadioGroup {...props} className={cx("py-radio-group", className)}>
      {label && <A.Label>{label}</A.Label>}
      {children}
    </A.RadioGroup>
  );
}
export function Radio({
  children,
  className,
  ...props
}: Props<typeof A.Radio>) {
  return (
    <A.Radio {...props} className={cx("py-choice", className)}>
      <span className="py-dot" />
      {children}
    </A.Radio>
  );
}
export function Switch({
  children,
  className,
  ...props
}: Props<typeof A.Switch>) {
  return (
    <A.Switch {...props} className={cx("py-choice", className)}>
      <span className="py-switch" />
      {children}
    </A.Switch>
  );
}
export type SliderProps = Omit<
  A.SliderProps<number>,
  "className" | "children" | "orientation"
> & {
  className?: string;
  label?: string;
  showValue?: boolean;
  minLabel?: string;
  maxLabel?: string;
};
export function Slider({
  className,
  label,
  showValue,
  minLabel,
  maxLabel,
  ...props
}: SliderProps) {
  return (
    <A.Slider {...props} className={cx("py-range", className)}>
      {(label || showValue) && (
        <div className="py-between">
          {label && <A.Label>{label}</A.Label>}
          {showValue && <A.SliderOutput />}
        </div>
      )}
      <A.SliderTrack className="py-range-track">
        {({ state }) => (
          <>
            <span className="py-range-base">
              <span style={{ width: state.getThumbPercent(0) * 100 + "%" }} />
            </span>
            <A.SliderThumb className="py-thumb" />
          </>
        )}
      </A.SliderTrack>
      {(minLabel || maxLabel) && (
        <div className="py-between py-muted py-caption-regular">
          <span>{minLabel}</span>
          <span>{maxLabel}</span>
        </div>
      )}
    </A.Slider>
  );
}
export type ChipProps = Props<typeof A.ToggleButton> & {
  variant?: "tag" | "filter";
  onRemove?: () => void;
  removeLabel?: string;
};
export function Chip({
  onRemove,
  removeLabel,
  children,
  variant = "filter",
  className,
  ...props
}: ChipProps) {
  return (
    <span className={cx("py-chip-wrap", className)} data-kind={variant}>
      <A.ToggleButton {...props} className="py-chip">
        {children}
      </A.ToggleButton>
      {onRemove && (
        <IconButton
          aria-label={
            removeLabel ??
            "Remove " + (typeof children === "string" ? children : "tag")
          }
          isDisabled={props.isDisabled}
          onPress={onRemove}
        >
          <X />
        </IconButton>
      )}
    </span>
  );
}
export function Option({ className, ...props }: Props<typeof A.ToggleButton>) {
  return <A.ToggleButton {...props} className={cx("py-option", className)} />;
}
export function KeyField({
  label,
  suffix,
  action,
  mask = "•••• •••• •••• ••••",
}: {
  label: string;
  suffix?: string;
  action?: ReactNode;
  mask?: string;
}) {
  const id = useId();
  return (
    <div className="py-field">
      <A.Input
        id={id}
        aria-label={label}
        readOnly
        value={suffix ? mask + " " + suffix.slice(-4) : mask}
      />
      {action}
    </div>
  );
}
