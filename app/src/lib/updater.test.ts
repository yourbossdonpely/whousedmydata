import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DownloadEvent } from "@tauri-apps/plugin-updater";

vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: vi.fn() }));

import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  INITIAL_UPDATE_STATE,
  MOCK_UPDATE_MESSAGE,
  applyDownloadEvent,
  checkForUpdates,
  downloadAndInstall,
  relaunchApp,
  type UpdateState,
} from "./updater";

const mockCheck = vi.mocked(check);
const mockRelaunch = vi.mocked(relaunch);

function asTauriShell(on: boolean) {
  const w = window as unknown as Record<string, unknown>;
  if (on) w.__TAURI_INTERNALS__ = {};
  else delete w.__TAURI_INTERNALS__;
  delete w.__TAURI__;
}

/** Minimal structural fake of the plugin's Update class. */
function fakeUpdate(overrides: Record<string, unknown> = {}) {
  return {
    currentVersion: "0.2.0",
    version: "0.3.0",
    body: "Faster scans.",
    close: vi.fn().mockResolvedValue(undefined),
    downloadAndInstall: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

function downloading(overrides: Partial<UpdateState> = {}): UpdateState {
  return {
    ...INITIAL_UPDATE_STATE,
    phase: "downloading",
    currentVersion: "0.2.0",
    availableVersion: "0.3.0",
    message: "Downloading v0.3.0…",
    ...overrides,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  asTauriShell(false);
});

describe("checkForUpdates", () => {
  it("is a no-op with a clear message outside the Tauri shell", async () => {
    const state = await checkForUpdates();
    expect(state.phase).toBe("mock");
    expect(state.message).toBe(MOCK_UPDATE_MESSAGE);
    expect(mockCheck).not.toHaveBeenCalled();
  });

  it("resolves up-to-date when check() returns null", async () => {
    asTauriShell(true);
    mockCheck.mockResolvedValue(null);
    const state = await checkForUpdates();
    expect(state.phase).toBe("up-to-date");
    expect(state.message).toContain("Up to date");
  });

  it("resolves available with version + notes and holds the update", async () => {
    asTauriShell(true);
    const update = fakeUpdate();
    mockCheck.mockResolvedValue(update as never);
    const state = await checkForUpdates();
    expect(state.phase).toBe("available");
    expect(state.availableVersion).toBe("0.3.0");
    expect(state.currentVersion).toBe("0.2.0");
    expect(state.notes).toBe("Faster scans.");
    // Held: a later download uses this same instance.
    const done = await downloadAndInstall();
    expect(update.downloadAndInstall).toHaveBeenCalledTimes(1);
    expect(done.phase).toBe("ready");
  });

  it("resolves error (never throws) when check() rejects", async () => {
    asTauriShell(true);
    mockCheck.mockRejectedValue(new Error("offline"));
    const state = await checkForUpdates();
    expect(state.phase).toBe("error");
    expect(state.message).toContain("offline");
  });

  it("closes a previous unconsumed update before a fresh check", async () => {
    asTauriShell(true);
    const first = fakeUpdate();
    mockCheck.mockResolvedValueOnce(first as never);
    await checkForUpdates();
    mockCheck.mockResolvedValueOnce(null);
    await checkForUpdates();
    expect(first.close).toHaveBeenCalledTimes(1);
  });
});

describe("downloadAndInstall", () => {
  it("is a no-op with a clear message outside the Tauri shell", async () => {
    const state = await downloadAndInstall();
    expect(state.phase).toBe("mock");
    expect(state.message).toBe(MOCK_UPDATE_MESSAGE);
  });

  it("resolves error when no check produced a pending update", async () => {
    asTauriShell(true);
    mockCheck.mockResolvedValue(null);
    await checkForUpdates(); // clears any pending update
    const state = await downloadAndInstall();
    expect(state.phase).toBe("error");
    expect(state.message).toContain("check for updates first");
  });

  it("streams Started/Progress/Finished through the progress callback", async () => {
    asTauriShell(true);
    const events: DownloadEvent[] = [
      { event: "Started", data: { contentLength: 1000 } },
      { event: "Progress", data: { chunkLength: 400 } },
      { event: "Progress", data: { chunkLength: 600 } },
      { event: "Finished" },
    ];
    const update = fakeUpdate({
      downloadAndInstall: vi.fn(async (cb: (e: DownloadEvent) => void) => {
        for (const e of events) cb(e);
      }),
    });
    mockCheck.mockResolvedValue(update as never);
    await checkForUpdates();

    const seen: UpdateState[] = [];
    const done = await downloadAndInstall((s) => void seen.push(s));
    expect(done.phase).toBe("ready");
    expect(done.progress).toBe(1);
    expect(done.message).toContain("0.3.0");
    expect(seen.map((s) => s.progress)).toEqual([0, 0.4, 1, 1, 1]);
    expect(seen[seen.length - 1]?.phase).toBe("ready");
  });

  it("resolves error when the download rejects", async () => {
    asTauriShell(true);
    const update = fakeUpdate({
      downloadAndInstall: vi.fn().mockRejectedValue(new Error("sig mismatch")),
    });
    mockCheck.mockResolvedValue(update as never);
    await checkForUpdates();
    const state = await downloadAndInstall();
    expect(state.phase).toBe("error");
    expect(state.message).toContain("sig mismatch");
  });
});

describe("applyDownloadEvent", () => {
  it("Started seeds the total and resets the counter", () => {
    const next = applyDownloadEvent(
      downloading({ downloadedBytes: 500, totalBytes: 100 }),
      { event: "Started", data: { contentLength: 2000 } },
    );
    expect(next.phase).toBe("downloading");
    expect(next.downloadedBytes).toBe(0);
    expect(next.totalBytes).toBe(2000);
    expect(next.progress).toBe(0);
  });

  it("Started keeps the previous total when contentLength is absent", () => {
    const next = applyDownloadEvent(downloading({ totalBytes: 777 }), { event: "Started", data: {} });
    expect(next.totalBytes).toBe(777);
  });

  it("Progress accumulates bytes and derives the fraction", () => {
    const s0 = downloading({ downloadedBytes: 100, totalBytes: 1000 });
    const s1 = applyDownloadEvent(s0, { event: "Progress", data: { chunkLength: 400 } });
    expect(s1.downloadedBytes).toBe(500);
    expect(s1.progress).toBeCloseTo(0.5);
    expect(s1.message).toContain("50%");
  });

  it("Progress without a known total keeps progress null", () => {
    const next = applyDownloadEvent(downloading({ totalBytes: null }), {
      event: "Progress",
      data: { chunkLength: 10 },
    });
    expect(next.progress).toBeNull();
  });

  it("Finished snaps progress to 1", () => {
    const next = applyDownloadEvent(downloading({ progress: 0.7 }), { event: "Finished" });
    expect(next.progress).toBe(1);
    expect(next.message).toContain("installing");
  });
});

describe("relaunchApp", () => {
  it("is a no-op outside the Tauri shell", async () => {
    await relaunchApp();
    expect(mockRelaunch).not.toHaveBeenCalled();
  });

  it("relaunches inside the Tauri shell", async () => {
    asTauriShell(true);
    mockRelaunch.mockResolvedValue(undefined);
    await relaunchApp();
    expect(mockRelaunch).toHaveBeenCalledTimes(1);
  });
});
