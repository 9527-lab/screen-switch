import type { Display } from "../types";

export interface InputDraft {
  code: string;
  // null selects a preset automatically; an empty string still means custom.
  label: string | null;
}

export interface ResolvedDisplay {
  display: Display;
  autoSelected: boolean;
  resetLocal: boolean;
  fillLocal: boolean;
}

export function resolveScannedDisplay(
  list: Display[],
  currentDisplayId: string,
  hasLocalInput: boolean,
): ResolvedDisplay | null {
  if (currentDisplayId) {
    const matched = list.find((d) => d.id === currentDisplayId);
    if (matched) {
      return { display: matched, autoSelected: false, resetLocal: false, fillLocal: false };
    }
  }
  if (list.length === 1) {
    const [only] = list;
    if (!currentDisplayId) {
      return {
        display: only,
        autoSelected: true,
        resetLocal: false,
        fillLocal: !hasLocalInput,
      };
    }
    return { display: only, autoSelected: true, resetLocal: true, fillLocal: true };
  }
  return null;
}

export function inputDraft(value: number | null, label: string | null = null): InputDraft {
  return { code: value === null ? "" : String(value), label };
}

export function inputValue(code: string): number | null {
  const text = code.trim();
  if (!/^(?:[0-9]+|0x[0-9a-f]+)$/i.test(text)) return null;
  const value = Number(text);
  return value <= 0xffff ? value : null;
}
