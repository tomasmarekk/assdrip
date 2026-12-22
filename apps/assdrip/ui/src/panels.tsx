import { Button, type ButtonProps } from "@assdrip/ui";
import { ChevronRight } from "lucide-react";
import type { ReactNode } from "react";

type Heading = { icon: ReactNode; title: string; subtitle?: string };
export function PanelHeading({
  icon,
  title,
  subtitle,
  children,
}: Heading & { children?: ReactNode }) {
  return (
    <div className="panelHeading row">
      <span className="tileIcon">{icon}</span>
      <div className="grow">
        <h2 title={title}>{title}</h2>
        {subtitle && <small>{subtitle}</small>}
      </div>
      {children}
    </div>
  );
}
export function PanelAction({
  icon,
  title,
  subtitle,
  ...props
}: Heading & ButtonProps) {
  return (
    <Button variant="ghost" className="panelAction" {...props}>
      <span className="tileIcon">{icon}</span>
      <span className="grow">
        <strong>{title}</strong>
        {subtitle && <small>{subtitle}</small>}
      </span>
      <ChevronRight />
    </Button>
  );
}
