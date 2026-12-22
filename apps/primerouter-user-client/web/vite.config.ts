import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

function buildBrowserConfig() {
  const root = fileURLToPath(new URL("../../../", import.meta.url));
  const out = fileURLToPath(new URL("./src/gen/", import.meta.url));
  const artifact = "target/wasm32-unknown-unknown/release/primerouter_web_config.wasm";
  if (!process.env.PRIMEROUTER_WEB_CONFIG_WASM) {
    execFileSync("cargo", [
      "build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "--target-dir", "target",
      "--manifest-path", "apps/primerouter-user-desktop/web-config/Cargo.toml",
    ], { cwd: root, stdio: "inherit" });
  }
  mkdirSync(out, { recursive: true });
  copyFileSync(process.env.PRIMEROUTER_WEB_CONFIG_WASM || root + artifact, out + "agent-config.wasm");
}

export default defineConfig({
  plugins: [react(), tailwindcss(), { name: "browser-config", buildStart: buildBrowserConfig }],
  server: {
    host: "127.0.0.1",
    port: 1422,
    proxy: {
      "/_primerouter": "http://127.0.0.1:18000",
      "/health": "http://127.0.0.1:18000",
      "/v1": "http://127.0.0.1:18000"
    }
  }
});
