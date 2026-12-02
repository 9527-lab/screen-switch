import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../services/api";

type PlatformName = "darwin" | "win32" | "unsupported" | "";

interface ShortcutRecorderProps {
  value: string;
  platform: PlatformName;
  onChange: (value: string) => void;
  placeholder?: string;
}

type ModFlag = "ctrlKey" | "altKey" | "shiftKey" | "metaKey";

const MODS: { flag: ModFlag; token: string; mac: string; win: string }[] = [
  { flag: "ctrlKey", token: "Ctrl", mac: "⌃", win: "Ctrl" },
  { flag: "altKey", token: "Alt", mac: "⌥", win: "Alt" },
  { flag: "shiftKey", token: "Shift", mac: "⇧", win: "Shift" },
  { flag: "metaKey", token: "Cmd", mac: "⌘", win: "Win" },
];

const KEY_LABELS: Record<string, string> = {
  Space: "Space",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Enter: "↩",
  Tab: "⇥",
  Backspace: "⌫",
  Delete: "⌦",
  Escape: "⎋",
  Home: "↖",
  End: "↘",
  PageUp: "⇞",
  PageDown: "⇟",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backquote: "`",
};

function isModifierKey(key: string) {
  return key === "Control" || key === "Alt" || key === "Shift" || key === "Meta";
}

function tokenLabel(token: string): string {
  if (KEY_LABELS[token]) return KEY_LABELS[token];
  const upper = token.toUpperCase();
  if (KEY_LABELS[upper]) return KEY_LABELS[upper];
  if (/^KEY[A-Z]$/.test(upper)) return upper.slice(3);
  if (/^DIGIT\d$/.test(upper)) return upper.slice(5);
  if (/^F\d{1,2}$/.test(upper)) return upper;
  return token;
}

function keyInfo(event: KeyboardEvent): { token: string; label: string } | null {
  const { code, key } = event;

  if (/^Key[A-Z]$/.test(code)) {
    const letter = code.slice(3);
    return { token: letter, label: letter };
  }
  if (/^Digit\d$/.test(code)) {
    const digit = code.slice(5);
    return { token: digit, label: digit };
  }
  if (/^F\d{1,2}$/.test(key)) {
    const f = key.toUpperCase();
    return { token: f, label: f };
  }
  if (code in KEY_LABELS) {
    return { token: code, label: KEY_LABELS[code] };
  }
  if (/^[a-zA-Z0-9]$/.test(key)) {
    return { token: key.toUpperCase(), label: key.toUpperCase() };
  }
  return null;
}

function parseValue(
  value: string,
  isMac: boolean,
): { mods: string[]; key: string | null } {
  if (!value.trim()) return { mods: [], key: null };
  const mods: string[] = [];
  let key: string | null = null;

  for (const raw of value.split("+")) {
    const part = raw.trim();
    if (!part) continue;
    const norm = part.toLowerCase();
    if (norm === "ctrl" || norm === "control") {
      mods.push(isMac ? "⌃" : "Ctrl");
    } else if (norm === "alt" || norm === "option") {
      mods.push(isMac ? "⌥" : "Alt");
    } else if (norm === "shift") {
      mods.push(isMac ? "⇧" : "Shift");
    } else if (norm === "cmd" || norm === "command" || norm === "super") {
      mods.push(isMac ? "⌘" : "Win");
    } else {
      key = tokenLabel(part);
    }
  }

  return { mods, key };
}

export function ShortcutRecorder({
  value,
  platform,
  onChange,
  placeholder = "点击录制快捷键",
}: ShortcutRecorderProps) {
  const isMac = platform === "darwin";
  const [recording, setRecording] = useState(false);
  const recordingRef = useRef(false);
  const ref = useRef<HTMLButtonElement>(null);
  const { mods, key } = parseValue(value, isMac);

  const stopRecording = useCallback((resume = true) => {
    if (!recordingRef.current) return;
    recordingRef.current = false;
    setRecording(false);
    if (resume) {
      void api.setShortcutPaused(false).catch(() => undefined);
    }
  }, []);

  const startRecording = useCallback(() => {
    recordingRef.current = true;
    setRecording(true);
    void api.setShortcutPaused(true).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!recording) return;

    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();

      if (event.key === "Escape") {
        stopRecording();
        return;
      }

      if (event.key === "Backspace" || event.key === "Delete") {
        if (!event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
          onChange("");
          stopRecording();
          return;
        }
      }

      if (isModifierKey(event.key)) return;

      const info = keyInfo(event);
      if (!info) return;

      const mods = MODS.filter((m) => event[m.flag]).map((m) => m.token);
      onChange([...mods, info.token].join("+"));
      stopRecording();
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recording, onChange, stopRecording]);

  // Clicking anywhere outside the recorder cancels the recording and restores
  // the global shortcut. This replaces the old onBlur-only cancellation, which
  // could leave the display stuck in the recording state.
  useEffect(() => {
    if (!recording) return;

    const onMouseDown = (event: MouseEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) {
        stopRecording();
      }
    };

    window.addEventListener("mousedown", onMouseDown, true);
    return () => window.removeEventListener("mousedown", onMouseDown, true);
  }, [recording, stopRecording]);

  // Safety net: never leave the global shortcut paused if this component is
  // unmounted while a recording is still in progress.
  useEffect(() => {
    return () => {
      if (recordingRef.current) {
        recordingRef.current = false;
        void api.setShortcutPaused(false).catch(() => undefined);
      }
    };
  }, []);

  return (
    <button
      type="button"
      ref={ref}
      className={`shortcut-recorder${recording ? " is-recording" : ""}`}
      onClick={startRecording}
      onBlur={() => stopRecording()}
      aria-label="切换快捷键"
      title={recording ? "按下组合键，Esc 取消" : "点击后按下组合键"}
    >
      <span className="shortcut-recorder__value">
        {recording ? (
          <>
            <span className="shortcut-recorder__hint">按下组合键…</span>
            <span className="shortcut-recorder__caret" />
          </>
        ) : value ? (
          <>
            {mods.map((mod, index) => (
              <span key={`${mod}-${index}`} className="shortcut-recorder__mod">
                {mod}
              </span>
            ))}
            {key && <span className="shortcut-recorder__key">{key}</span>}
          </>
        ) : (
          <span className="shortcut-recorder__placeholder">{placeholder}</span>
        )}
      </span>
    </button>
  );
}
