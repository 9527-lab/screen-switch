import type { InputProtocol, InputStatus, Side } from "../types";

export function activeInputSide(
  input: InputStatus | null,
  protocol: InputProtocol,
  localInput: number | null,
  peerInput: number | null,
): Side | null {
  if (!input || localInput === peerInput) return null;
  const value = input.protocol === protocol ? input.value : input.equivalentValue;
  if (value == null) return null;
  return value === localInput ? "local" : value === peerInput ? "peer" : null;
}
