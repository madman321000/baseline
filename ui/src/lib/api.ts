// The UI's only door to data: typed wrappers over the Tauri commands in `app/src/commands.rs`.
// Outside the Tauri webview (plain `vite dev`, screenshots) the same calls answer from `mock.ts`.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ActivityItem } from "./bindings/ActivityItem";
import type { AppInfo } from "./bindings/AppInfo";
import type { Connection } from "./bindings/Connection";
import type { FuelPoint } from "./bindings/FuelPoint";
import type { HaeInfo } from "./bindings/HaeInfo";
import type { Provider } from "./bindings/Provider";
import type { RawSummary } from "./bindings/RawSummary";
import type { RepCountCounts } from "./bindings/RepCountCounts";
import type { RepCountStatus } from "./bindings/RepCountStatus";
import type { RecoveryDay } from "./bindings/RecoveryDay";
import type { Running } from "./bindings/Running";
import type { Settings } from "./bindings/Settings";
import type { Strength } from "./bindings/Strength";
import type { Today } from "./bindings/Today";
import type { TrainingLoad } from "./bindings/TrainingLoad";
import type { WeightGoal } from "./bindings/WeightGoal";

/** True when running inside the Tauri webview (false in plain `vite dev` / tests). */
export const inTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inTauri()) {
    const { mock } = await import("./mock");
    return mock<T>(cmd, args);
  }
  return invoke<T>(cmd, args);
}

export const appInfo = () => call<AppInfo>("app_info");
export const getSettings = () => call<Settings>("get_settings");
export const saveSettings = (settings: Settings) => call<Settings>("save_settings", { settings });

export const todayView = (date?: string) => call<Today>("today_view", { date: date ?? null });
export const trainingLoad = (days: number) => call<TrainingLoad>("training_load", { days });
export const running = (weeks: number) => call<Running>("running", { weeks });
export const strength = (weeks: number) => call<Strength>("strength", { weeks });
export const recovery = (days: number) => call<RecoveryDay[]>("recovery", { days });
export const fuel = (days: number) => call<FuelPoint[]>("fuel", { days });
export const weightGoal = (date?: string) =>
  call<WeightGoal | null>("weight_goal", { date: date ?? null });

export const activities = (days: number) => call<ActivityItem[]>("activities", { days });
export const unlinkedRecords = (days: number) => call<RawSummary[]>("unlinked_records", { days });
/** Merge activities (and unlinked records) into one locked activity. One record alone: keep separate. */
export const mergeActivities = (ids: number[], records: number[]) =>
  call<number>("merge_activities", { ids, records });
export const unmergeActivity = (id: number) => call<number[]>("unmerge_activity", { id });
export const resetActivity = (id: number) => call<void>("reset_activity", { id });

export const connections = () => call<Connection[]>("connections");
export const setClientSecret = (provider: Provider, secret: string) =>
  call<Connection>("set_client_secret", { provider, secret });
export const connect = (provider: Provider) => call<Connection>("connect", { provider });
export const cancelConnect = (provider: Provider) => call<void>("cancel_connect", { provider });
export const disconnect = (provider: Provider) => call<Connection>("disconnect", { provider });
export const syncNow = () => call<void>("sync_now");

export const repcountStatus = () => call<RepCountStatus>("repcount_status");
export const importRepcountCsv = (name: string, text: string) =>
  call<RepCountCounts>("import_repcount_csv", { name, text });

export const haeInfo = () => call<HaeInfo>("hae_info");
export const rotateHae = () => call<HaeInfo>("rotate_hae");

export type Changed = "status" | "data";

/** Calls `fn` whenever the backend reports new data or a sync-status change. */
export async function onChanged(fn: (what: Changed) => void): Promise<UnlistenFn> {
  if (!inTauri()) return () => {};
  return listen<Changed>("baseline://changed", (e) => fn(e.payload));
}

/** Error text from a rejected command (commands reject with a plain string). */
export const errText = (e: unknown): string =>
  typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
