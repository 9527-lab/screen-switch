export interface InputDraft {
  code: string;
  // null selects a preset automatically; an empty string still means custom.
  label: string | null;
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
