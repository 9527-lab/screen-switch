import type { ReactNode } from "react";

interface IconProps {
  size?: number;
  strokeWidth?: number;
  className?: string;
}

function Svg({
  size = 18,
  strokeWidth = 1.75,
  className,
  children,
}: IconProps & { children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

export function MonitorIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8" />
      <path d="M12 16v4" />
    </Svg>
  );
}

export function SettingsIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </Svg>
  );
}

export function InfoIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v5m0-8h.01" />
    </Svg>
  );
}

export function SunIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
    </Svg>
  );
}

export function MoonIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" />
    </Svg>
  );
}

export function SystemThemeIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <rect x="2" y="4" width="20" height="13" rx="2" />
      <path d="M8 21h8M12 17v4" />
    </Svg>
  );
}

export function ChevronLeftIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="m15 18-6-6 6-6" />
    </Svg>
  );
}

export function ZapIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M13 2 3 14h9l-1 8 10-12h-9l1-8Z" />
    </Svg>
  );
}

export function RefreshIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M3 12a9 9 0 0 1 15-6.7L21 8" />
      <path d="M21 3v5h-5" />
      <path d="M21 12a9 9 0 0 1-15 6.7L3 16" />
      <path d="M3 21v-5h5" />
    </Svg>
  );
}

export function KeyboardIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <rect x="2" y="6" width="20" height="12" rx="2" />
      <path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M6 14h.01M18 14h.01M9 14h6" />
    </Svg>
  );
}

export function PanelLeftIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M9 4v16" />
    </Svg>
  );
}

export function CheckIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M20 6 9 17l-5-5" />
    </Svg>
  );
}

export function XIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M18 6 6 18M6 6l12 12" />
    </Svg>
  );
}

export function DesktopIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <rect x="2" y="3" width="20" height="14" rx="2" />
      <path d="M8 21h8" />
      <path d="M12 17v4" />
    </Svg>
  );
}

export function LaptopIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M20 16V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v9" />
      <path d="M4 16 2.7 18.55A1 1 0 0 0 3.62 20h16.76a1 1 0 0 0 .92-1.45L20 16" />
    </Svg>
  );
}

export function ShieldIcon({ size, strokeWidth, className }: IconProps) {
  return (
    <Svg size={size} strokeWidth={strokeWidth} className={className}>
      <path d="M12 22s7-3.5 7-10V5l-7-3-7 3v7c0 6.5 7 10 7 10Z" />
      <path d="m9 12 2 2 4-4" />
    </Svg>
  );
}

export function PortIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="8" width="18" height="8" rx="3" />
      <path d="M8 12h8" />
    </Svg>
  );
}

export function PowerIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M12 3v9m-5.7-6.7a8 8 0 1 0 11.4 0" />
    </Svg>
  );
}
