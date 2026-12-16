import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/.worktrees/**"] } },
  test: { exclude: ["**/node_modules/**", "**/dist/**", "**/.worktrees/**"], environment: "jsdom", globals: false, setupFiles: ["./src/test-setup.ts"] },
});
