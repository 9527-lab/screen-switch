export interface UpdateInfo {
  version: string;
  notes?: string;
  publishedAt?: string;
}

export interface UpdateProgress {
  downloaded: number;
  total?: number;
}

export type UpdateError = {
  stage: "check" | "download" | "install" | "restart";
  kind: "signature" | "network" | "platform" | "other";
  detail: string;
};

export type UpdateStatus = {
  latest: UpdateInfo | null;
  lastCheckedAt: number | null;
} & (
  | {
      phase:
        | "idle"
        | "checking"
        | "available"
        | "not-available"
        | "downloaded"
        | "installing"
        | "completed";
    }
  | { phase: "downloading"; progress: UpdateProgress }
  | { phase: "error"; error: UpdateError }
);
