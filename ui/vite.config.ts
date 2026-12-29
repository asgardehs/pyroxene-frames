import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  // the address in crates/frames-app/tauri.conf.json
  server: { port: 5173, strictPort: true },
  build: {
    // WebView2 follows Chromium, and WebKitGTK 4.1 and macOS 13 have at least this Safari
    target: ["chrome120", "safari16.4"],
    chunkSizeWarningLimit: 1500,
  },
});
