import { describe, expect, it } from "vitest";
import { formatBytes, formatMac, formatRate } from "./format";

describe("formatRate", () => {
  it("formats sub-kilobit rates as b/s", () => {
    expect(formatRate(0)).toBe("0 b/s");
    expect(formatRate(999)).toBe("999 b/s");
  });

  it("formats kilobit rates with one decimal", () => {
    expect(formatRate(1_000)).toBe("1.0 Kb/s");
    expect(formatRate(999_999)).toBe("1000.0 Kb/s");
  });

  it("formats megabit rates, dropping the decimal past 100", () => {
    expect(formatRate(1_000_000)).toBe("1.0 Mb/s");
    expect(formatRate(18_400_000)).toBe("18.4 Mb/s");
    expect(formatRate(250_000_000)).toBe("250 Mb/s");
  });

  it("clamps garbage to zero instead of printing NaN", () => {
    expect(formatRate(NaN)).toBe("0 Kb/s");
    expect(formatRate(-5)).toBe("0 Kb/s");
    expect(formatRate(Infinity)).toBe("0 Kb/s");
  });
});

describe("formatBytes", () => {
  it("walks binary units at 1024 boundaries", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1024)).toBe("1.0 KB");
    expect(formatBytes(1024 * 1024)).toBe("1.0 MB");
    expect(formatBytes(1024 ** 3)).toBe("1.0 GB");
  });

  it("drops the decimal past 100 units", () => {
    expect(formatBytes(150 * 1024)).toBe("150 KB");
    expect(formatBytes(48_000_000_000)).toBe("44.7 GB");
  });

  it("clamps garbage to zero", () => {
    expect(formatBytes(NaN)).toBe("0 B");
    expect(formatBytes(-1)).toBe("0 B");
  });
});

describe("formatMac", () => {
  it("uppercases MACs for display", () => {
    expect(formatMac("a4:5e:60:c1:09:f2")).toBe("A4:5E:60:C1:09:F2");
  });
});
