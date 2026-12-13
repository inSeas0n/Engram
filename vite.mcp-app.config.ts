import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { viteSingleFile } from "vite-plugin-singlefile";

export default defineConfig({
  root: path.resolve(__dirname, "src/mcp-app"),
  plugins: [react(), viteSingleFile()],
  build: {
    outDir: path.resolve(__dirname, "crates/engram-mcp/assets"),
    emptyOutDir: true,
    assetsInlineLimit: 100_000_000,
    cssCodeSplit: false,
    minify: "esbuild",
    rollupOptions: {
      input: path.resolve(__dirname, "src/mcp-app/whispers.html"),
    },
  },
});
