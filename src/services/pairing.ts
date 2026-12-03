import type { Config, InputProtocol, PeerBinding } from "../types";

export function inputProtocol(config: Config): InputProtocol {
  return config.ddcProtocol === "auto" ? config.ddcAutoProtocol : config.ddcProtocol;
}

export function sameInputMapping(left: Config, right: Config): boolean {
  return left.displayId === right.displayId && inputProtocol(left) === inputProtocol(right)
    && left.localInput === right.localInput && left.peerInput === right.peerInput;
}

export function boundToInputMapping(binding: PeerBinding | null | undefined, config: Config): boolean {
  return !!binding && binding.displayId === config.displayId && binding.ports.protocol === inputProtocol(config)
    && binding.ports.local === config.localInput && binding.ports.peer === config.peerInput;
}
