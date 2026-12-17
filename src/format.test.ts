import { describe, expect, it } from "vitest";
import { formatApproxMb, formatBytes, formatClock, formatEta, formatRate, nextRate, percent } from "./format";

describe("format", () => {
  it("formats sizes in decimal units like the mocks", () => {
    expect(formatBytes(117_600_000)).toBe("117.6 MB");
    expect(formatBytes(2_100_000)).toBe("2.1 MB");
    expect(formatBytes(1_000)).toBe("1 KB");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1_500_000_000)).toBe("1.5 GB");
  });
  it("rounds the download size to whole megabytes", () => {
    expect(formatApproxMb(617_900_000)).toBe("≈ 618 MB");
    expect(formatApproxMb(10)).toBe("≈ 1 MB");
  });
  it("clamps percentages", () => {
    expect(percent(54, 100)).toBe(54);
    expect(percent(5, 0)).toBe(0);
    expect(percent(200, 100)).toBe(100);
  });
  it("formats rate and ETA", () => {
    expect(formatRate(38_600_000)).toBe("38.6 MB/s");
    expect(formatEta(60_000_000, 1_000_000)).toBe("about 1 min left");
    expect(formatEta(10_000_000, 1_000_000)).toBe("about 10 s left");
    expect(formatEta(1, null)).toBe("");
  });
  it("smooths the transfer rate and ignores too-close samples", () => {
    const first = nextRate(null, 0, 0);
    expect(first.bytesPerSec).toBeNull();
    expect(nextRate(first, 100, 100)).toBe(first);
    const second = nextRate(first, 1_000_000, 1000);
    expect(second.bytesPerSec).toBe(1_000_000);
    const third = nextRate(second, 3_000_000, 2000);
    expect(third.bytesPerSec).toBeCloseTo(1_300_000);
    expect(nextRate(third, 10, 3000).bytesPerSec).toBeNull();
  });
});

describe("formatClock", () => {
  it("formats minutes, hours and unknowns", () => {
    expect(formatClock(204.9)).toBe("3:24");
    expect(formatClock(7)).toBe("0:07");
    expect(formatClock(3725)).toBe("1:02:05");
    expect(formatClock(null)).toBe("—");
    expect(formatClock(undefined)).toBe("—");
  });
});
