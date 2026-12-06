import type { Config, InputProtocol } from "../types";

export function inputProtocol(config: Config): InputProtocol {
  return config.ddcProtocol === "auto" ? config.ddcAutoProtocol : config.ddcProtocol;
}

export function sameInputMapping(left: Config, right: Config): boolean {
  return (
    left.displayId === right.displayId &&
    inputProtocol(left) === inputProtocol(right) &&
    left.localInput === right.localInput
  );
}
