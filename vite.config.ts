import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import pkg from "./package.json" with { type: "json" };

export default defineConfig({
  plugins: [react(), tailwindcss()],
  define: { __APP_VERSION__: JSON.stringify(pkg.version) },
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/.worktrees/**"] } },
  test: { exclude: ["**/node_modules/**", "**/dist/**", "**/.worktrees/**"], environment: "jsdom", globals: false, setupFiles: ["./src/test-setup.ts"] },
});
