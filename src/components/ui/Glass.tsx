import type { ButtonHTMLAttributes, ReactNode } from "react";

type ButtonVariant = "primary" | "ghost" | "danger";
type ButtonSize = "md" | "sm";

interface GlassButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  block?: boolean;
  children: ReactNode;
}

export function GlassButton({
  variant = "ghost",
  size = "md",
  block = false,
  className = "",
  children,
  ...rest
}: GlassButtonProps) {
  const classes = [
    "glass-button",
    `glass-button--${variant}`,
    `glass-button--${size}`,
    block ? "glass-button--block" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <button className={classes} {...rest}>
      {children}
    </button>
  );
}

interface GlassIconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  label: string;
  active?: boolean;
  children: ReactNode;
}

export function GlassIconButton({
  label,
  active = false,
  className = "",
  children,
  ...rest
}: GlassIconButtonProps) {
  return (
    <button
      type="button"
      className={`glass-icon-button ${active ? "is-active" : ""} ${className}`.trim()}
      aria-label={label}
      title={label}
      {...rest}
    >
      {children}
    </button>
  );
}

interface GlassCardProps {
  title?: string;
  action?: ReactNode;
  className?: string;
  children: ReactNode;
}

export function GlassCard({ title, action, className = "", children }: GlassCardProps) {
  return (
    <section className={`glass-card ${className}`.trim()}>
      {title || action ? (
        <div className="glass-card__head">
          {title ? <h2>{title}</h2> : <span />}
          {action}
        </div>
      ) : null}
      {children}
    </section>
  );
}

interface GlassFieldProps {
  label: string;
  hint?: string;
  children: ReactNode;
}

export function GlassField({ label, hint, children }: GlassFieldProps) {
  return (
    <label className="glass-field">
      <span className="glass-field__label">{label}</span>
      {children}
      {hint ? <span className="glass-field__hint">{hint}</span> : null}
    </label>
  );
}

interface GlassSwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
}

export function GlassSwitch({ checked, onChange, label, disabled = false }: GlassSwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      className={`glass-switch ${checked ? "is-on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      <span className="glass-switch__track">
        <span className="glass-switch__thumb" />
      </span>
      <span className="glass-switch__label">{label}</span>
    </button>
  );
}

interface SegmentedOption {
  value: string;
  label: ReactNode;
  title: string;
}

interface SegmentedControlProps {
  options: SegmentedOption[];
  value: string;
  onChange: (value: string) => void;
  ariaLabel: string;
}

export function SegmentedControl({
  options,
  value,
  onChange,
  ariaLabel,
}: SegmentedControlProps) {
  return (
    <div className="segmented" role="radiogroup" aria-label={ariaLabel}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={value === option.value}
          title={option.title}
          className={`segmented__item ${value === option.value ? "is-active" : ""}`}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

interface EmptyStateProps {
  icon: ReactNode;
  title: string;
  description: string;
  action?: ReactNode;
}

export function EmptyState({ icon, title, description, action }: EmptyStateProps) {
  return (
    <div className="empty-state">
      <div className="empty-state__icon">{icon}</div>
      <h2>{title}</h2>
      <p>{description}</p>
      {action ? <div className="empty-state__action">{action}</div> : null}
    </div>
  );
}
