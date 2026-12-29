import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { version } from "./package.json" with { type: "json" };

export default defineConfig({
  root: "ui",
  plugins: [react()],
  define: { VERSION: JSON.stringify(version) },
  // Without the desktop app, the interface can run in a browser against `cargo run --example bridge`.
  server: { port: 5199, strictPort: true, proxy: { "/bridge": "http://127.0.0.1:5198" } },
  // The oldest system web views the app runs in.
  build: { outDir: "../dist", emptyOutDir: true, target: ["safari16", "chrome111"], rolldownOptions: { input: ["ui/index.html", "ui/island.html"] }, chunkSizeWarningLimit: 1200 },
});
