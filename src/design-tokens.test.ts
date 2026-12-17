import { describe, expect, it } from "vitest";

// Tailwind's default palette and text scale are removed on purpose (docs/design/DESIGN.md): such classes silently do nothing.
const PALETTE =
  /\b(?:text|bg|border|ring|fill|stroke|divide|outline|from|to|via|accent|caret|decoration|shadow)-(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|white|black)(?:-\d{2,3})?\b/;
const TEXT_SCALE = /\btext-(?:xs|sm|base|lg|xl|[2-9]xl)\b/;

// Every shipped source file (tests, generated bindings and the font-face theme excluded), as raw text.
const modules = import.meta.glob(["./**/*.{ts,tsx}", "../index.html", "!./**/*.test.*", "!./bindings.ts", "!./test-*.ts"], {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

describe("design tokens", () => {
  const files = Object.keys(modules);
  it("scans the source files", () => expect(files.length).toBeGreaterThan(8));
  for (const re of [PALETTE, TEXT_SCALE]) {
    it(`no ${re.source.slice(0, 30)}… classes`, () => {
      const offenders = files.flatMap((f) =>
        (modules[f] ?? "")
          .split("\n")
          .map((line: string, i: number) => (re.test(line) ? `${f}:${i + 1}: ${line.trim()}` : ""))
          .filter(Boolean),
      );
      expect(offenders).toEqual([]);
    });
  }
});
