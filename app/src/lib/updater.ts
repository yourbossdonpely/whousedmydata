/**
 * In-place updater: mock-safe wrapper around the Tauri v2
 * `@tauri-apps/plugin-updater` + `@tauri-apps/plugin-process` flow.
 *
 * Outside the Tauri shell every entry point is a no-op returning a clear
 * `mock`-phase status, so plain Vite/browser runs never throw. Inside the
 * shell the flow is `checkForUpdates` → `downloadAndInstall` → `relaunchApp`.
 *
 * Download progress arrives as Started (optional contentLength) / Progress
 * (chunkLength) / Finished events; `applyDownloadEvent` folds them into
 * state so the transition is unit-testable without the plugins.
 */
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { isTauriRuntime } from "./tauri";

/** Small status machine for the update lifecycle. */
export type UpdaterPhase =
  | "idle"
  | "mock"
  | "checking"
  | "up-to-date"
  | "available"
  | "downloading"
  | "ready"
  | "error";

export interface UpdateState {
  phase: UpdaterPhase;
  /** Currently running version (known after a live check). */
  currentVersion: string | null;
  /** Version announced by the update server. */
  availableVersion: string | null;
  /** Release notes from the manifest, when provided. */
  notes: string | null;
  /** Download fraction 0..1; null when the length is unknown. */
  progress: number | null;
  downloadedBytes: number;
  totalBytes: number | null;
  /** Human-readable status line for the Settings panel. */
  message: string;
}

export const INITIAL_UPDATE_STATE: UpdateState = {
  phase: "idle",
  currentVersion: null,
  availableVersion: null,
  notes: null,
  progress: null,
  downloadedBytes: 0,
  totalBytes: null,
  message: "Never checked for updates.",
};

export const MOCK_UPDATE_MESSAGE = "Updates need the Tauri shell — run npm run tauri dev.";

function mockState(): UpdateState {
  return { ...INITIAL_UPDATE_STATE, phase: "mock", message: MOCK_UPDATE_MESSAGE };
}

/** Pending server-announced update between check and install. */
let pending: Update | null = null;

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Pure fold of one download event into state: Started seeds the total,
 * Progress accumulates chunk bytes, Finished snaps to 1.
 */
export function applyDownloadEvent(state: UpdateState, event: DownloadEvent): UpdateState {
  switch (event.event) {
    case "Started": {
      const total = event.data.contentLength ?? state.totalBytes;
      return {
        ...state,
        phase: "downloading",
        downloadedBytes: 0,
        totalBytes: total ?? null,
        progress: 0,
        message:
          state.availableVersion !== null
            ? `Downloading v${state.availableVersion}… 0%`
            : "Downloading update… 0%",
      };
    }
    case "Progress": {
      const downloaded = state.downloadedBytes + event.data.chunkLength;
      const progress = state.totalBytes !== null && state.totalBytes > 0 ? downloaded / state.totalBytes : null;
      const pct = progress === null ? "" : ` ${Math.min(99, Math.floor(progress * 100))}%`;
      return {
        ...state,
        phase: "downloading",
        downloadedBytes: downloaded,
        progress,
        message:
          state.availableVersion !== null
            ? `Downloading v${state.availableVersion}…${pct}`
            : `Downloading update…${pct}`,
      };
    }
    case "Finished":
      return { ...state, phase: "downloading", progress: 1, message: "Download finished — installing…" };
  }
}

export type UpdateProgressCallback = (state: UpdateState) => void;

/**
 * Ask the configured endpoints for an update. Resolves `up-to-date` when
 * `check()` returns null, `available` (and holds the pending `Update`)
 * otherwise. Never throws: failures resolve to the `error` phase.
 */
export async function checkForUpdates(): Promise<UpdateState> {
  if (!isTauriRuntime()) return mockState();
  if (pending !== null) {
    // A previous unconsumed check: release its backend resource first.
    await pending.close().catch(() => undefined);
    pending = null;
  }
  try {
    const update = await check();
    if (update === null) {
      return {
        ...INITIAL_UPDATE_STATE,
        phase: "up-to-date",
        message: "Up to date.",
      };
    }
    pending = update;
    return {
      ...INITIAL_UPDATE_STATE,
      phase: "available",
      currentVersion: update.currentVersion,
      availableVersion: update.version,
      notes: update.body ?? null,
      message: `v${update.version} available (running v${update.currentVersion}).`,
    };
  } catch (error) {
    return {
      ...INITIAL_UPDATE_STATE,
      phase: "error",
      message: `Update check failed: ${describe(error)}`,
    };
  }
}

/**
 * Download + install the update held by the last `checkForUpdates`.
 * Without a pending update it resolves to `error` ("Check first").
 * Calls `onProgress` after every download event; resolves `ready` when
 * the installer has taken over (relaunch via `relaunchApp`).
 */
export async function downloadAndInstall(onProgress?: UpdateProgressCallback): Promise<UpdateState> {
  if (!isTauriRuntime()) return mockState();
  const update = pending;
  if (update === null) {
    return {
      ...INITIAL_UPDATE_STATE,
      phase: "error",
      message: "No update downloaded — check for updates first.",
    };
  }
  let state: UpdateState = {
    ...INITIAL_UPDATE_STATE,
    phase: "downloading",
    currentVersion: update.currentVersion,
    availableVersion: update.version,
    notes: update.body ?? null,
    message: `Downloading v${update.version}…`,
  };
  try {
    await update.downloadAndInstall((event) => {
      state = applyDownloadEvent(state, event);
      onProgress?.(state);
    });
    pending = null;
    const done: UpdateState = {
      ...state,
      phase: "ready",
      progress: 1,
      message: `v${update.version} installed — restart to apply it.`,
    };
    onProgress?.(done);
    return done;
  } catch (error) {
    return {
      ...state,
      phase: "error",
      message: `Download failed: ${describe(error)}`,
    };
  }
}

/** Relaunch into the newly installed version; no-op outside Tauri. */
export async function relaunchApp(): Promise<void> {
  if (!isTauriRuntime()) return;
  await relaunch();
}
