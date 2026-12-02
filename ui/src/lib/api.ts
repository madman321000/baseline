import { invoke } from "@tauri-apps/api/core";

/** True when running inside the Tauri webview (false in plain `vite dev` / tests). */
export const inTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function appVersion(): Promise<string> {
  if (!inTauri()) return "dev";
  return invoke<string>("app_version");
}
