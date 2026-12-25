// Demo data for `vite dev` outside Tauri and for UI screenshots. Synthetic and deterministic; never
// used inside the app. (The real numbers all come from Rust commands.)
import type { Activity } from "./bindings/Activity";
import type { ActivityItem } from "./bindings/ActivityItem";
import type { AppInfo } from "./bindings/AppInfo";
import type { Connection } from "./bindings/Connection";
import type { FuelPoint } from "./bindings/FuelPoint";
import type { HaeInfo } from "./bindings/HaeInfo";
import type { LoadPoint } from "./bindings/LoadPoint";
import type { RawSummary } from "./bindings/RawSummary";
import type { RecoveryDay } from "./bindings/RecoveryDay";
import type { Running } from "./bindings/Running";
import type { Settings } from "./bindings/Settings";
import type { Strength } from "./bindings/Strength";
import type { Today } from "./bindings/Today";
import type { TrainingLoad } from "./bindings/TrainingLoad";
import type { WeeklyRunning } from "./bindings/WeeklyRunning";
import type { WeeklyZones } from "./bindings/WeeklyZones";

const TODAY = "2026-12-03";
const DAYS = 180;

let seed = 7;
const rnd = () => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed / 2147483648;
};

const iso = (offset: number): string => {
  const d = new Date(`${TODAY}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + offset);
  return d.toISOString().slice(0, 10);
};

type Day = { date: string; load: number; run: Activity | null; other: Activity | null };

let nextId = 1;
function activity(
  date: string,
  sport: Activity["sport_family"],
  hour: number,
  mins: number,
): Activity {
  const start = new Date(`${date}T${String(hour).padStart(2, "0")}:00:00Z`);
  const end = new Date(start.getTime() + mins * 60_000);
  const run = sport === "Run";
  const pace = 300 + rnd() * 60;
  const dist = run ? ((mins * 60) / pace) * 1000 : sport === "Ride" ? mins * 450 : null;
  const hr = 135 + rnd() * 30;
  const z = [0.1, 0.45, 0.3, 0.12, 0.03].map((f) => f * mins * 60);
  return {
    id: nextId++,
    start_utc: start.toISOString(),
    end_utc: end.toISOString(),
    date_local: date,
    sport_family: sport,
    distance_m: dist,
    moving_s: mins * 60,
    avg_hr: hr,
    max_hr: hr + 18,
    kj: mins * 11,
    trimp: mins * (0.8 + rnd() * 0.9),
    strain: 6 + rnd() * 10,
    zone_time: {
      seconds: z as never,
      meters: (run ? z.map((s) => (s / pace) * 1000) : [0, 0, 0, 0, 0]) as never,
    },
    primary_source: run ? "strava" : "whoop",
    sources: run ? ["strava", "whoop", "apple_health"] : ["whoop"],
    user_locked: false,
  };
}

const days: Day[] = [];
for (let i = -DAYS + 1; i <= 0; i++) {
  const date = iso(i);
  const dow = new Date(`${date}T00:00:00Z`).getUTCDay();
  const run =
    dow !== 1 && rnd() < 0.7 ? activity(date, "Run", 7, dow === 0 ? 95 : 35 + rnd() * 30) : null;
  const other =
    dow === 2 || dow === 5 ? activity(date, rnd() < 0.5 ? "Strength" : "Ride", 18, 45) : null;
  days.push({ date, run, other, load: (run?.trimp ?? 0) + (other?.trimp ?? 0) });
}

const points: LoadPoint[] = [];
{
  let atl = 0;
  let ctl = 0;
  for (const d of days) {
    const tsb = ctl - atl;
    atl += (d.load - atl) * (1 - Math.exp(-1 / 7));
    ctl += (d.load - ctl) * (1 - Math.exp(-1 / 42));
    points.push({ date: d.date, load: d.load, atl, ctl, tsb, acwr: ctl >= 10 ? atl / ctl : null });
  }
}

const recoveryDays: RecoveryDay[] = days.map((d, i) => ({
  date: d.date,
  score: 40 + rnd() * 55,
  hrv_ms: 58 - (days[i - 1]?.load ?? 0) * 0.08 + rnd() * 10,
  rhr: 50 + rnd() * 5,
  sleep_s: (6.2 + rnd() * 2) * 3600,
  sleep_perf: 70 + rnd() * 28,
  prev_load: days[i - 1]?.load ?? 0,
}));

const fuelPoints: FuelPoint[] = days.map((d, i) => {
  const kin = 2300 + rnd() * 700;
  const kout = 2500 + d.load * 6;
  const w = 78 - i * 0.012 + (rnd() - 0.5) * 0.8;
  return {
    date: d.date,
    fuel: {
      energy_in_kcal: kin,
      energy_out_kcal: kout,
      balance_kcal: kin - kout,
      protein_g: 120 + rnd() * 50,
      protein_g_per_kg: (120 + rnd() * 50) / 77,
      protein_target_g: 77 * 1.8,
    },
    weight_kg: rnd() < 0.7 ? w : null,
    weight_trend_kg: 78 - i * 0.012,
  };
});

function weekStart(date: string): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() - ((d.getUTCDay() + 6) % 7));
  return d.toISOString().slice(0, 10);
}

function running(weeks: number): Running {
  const byWeek = new Map<string, Activity[]>();
  const allByWeek = new Map<string, Activity[]>();
  for (const d of days) {
    const w = weekStart(d.date);
    for (const a of [d.run, d.other]) {
      if (!a) continue;
      allByWeek.set(w, [...(allByWeek.get(w) ?? []), a]);
      if (a.sport_family === "Run") byWeek.set(w, [...(byWeek.get(w) ?? []), a]);
    }
  }
  const keys = [...allByWeek.keys()].slice(-weeks);
  const zones = (acts: Activity[], w: string): WeeklyZones => {
    const m = [0, 1, 2, 3, 4].map(
      (z) => acts.reduce((s, a) => s + (a.zone_time?.seconds[z] ?? 0), 0) / 60,
    );
    const tot = m.reduce((a, b) => a + b, 0) || 1;
    return { week_start: w, minutes: m as never, percent: m.map((x) => (x / tot) * 100) as never };
  };
  const wk: WeeklyRunning[] = keys.map((w) => {
    const runs = byWeek.get(w) ?? [];
    const dist = runs.reduce((s, a) => s + (a.distance_m ?? 0), 0);
    const mov = runs.reduce((s, a) => s + (a.moving_s ?? 0), 0);
    const longest = runs.reduce(
      (b, a) => ((a.distance_m ?? 0) > (b?.distance_m ?? 0) ? a : b),
      runs[0],
    );
    return {
      week_start: w,
      run_count: runs.length,
      distance_m: dist,
      moving_s: mov,
      avg_pace_s_per_km: dist ? mov / (dist / 1000) : null,
      longest_run_m: longest?.distance_m ?? 0,
      longest_run_pace_s_per_km: longest?.distance_m
        ? (longest.moving_s ?? 0) / (longest.distance_m / 1000)
        : null,
      pace_by_zone_s_per_km: [380, 350, 320, 295, 270].map((p) =>
        runs.length ? p + rnd() * 10 : null,
      ) as never,
      best_km_s: runs.length ? 250 + rnd() * 20 : null,
    };
  });
  return {
    weeks: wk,
    zones_runs: keys.map((w) => zones(byWeek.get(w) ?? [], w)),
    zones_all: keys.map((w) => zones(allByWeek.get(w) ?? [], w)),
    runs: days
      .filter((d) => d.run && weekStart(d.date) >= (keys[0] ?? ""))
      .map((d) => ({
        date: d.date,
        distance_m: d.run!.distance_m ?? 0,
        pace_s_per_km: (d.run!.moving_s ?? 0) / ((d.run!.distance_m ?? 1) / 1000),
        avg_hr: d.run!.avg_hr,
      })),
  };
}

const STRENGTH_WEEKS = 26;
const LIFT_START_LB: Record<string, number> = {
  "Bench Press": 185,
  "Hack squat": 225,
  Deadlift: 275,
  "Lat pulldown": 130,
  Squat: 245,
};
const MUSCLES = ["Chest", "Back", "Legs", "Shoulders", "Arms"];
const BODYWEIGHT_LB = 172;

function strength(weeks: number): Strength {
  const names = [...settings.main_lifts, ...settings.tracked_lifts];
  const lifts = names.map((exercise, k) => {
    const e1rm = Array.from({ length: STRENGTH_WEEKS }, (_, i) => ({
      date: iso(-7 * (STRENGTH_WEEKS - 1 - i)),
      value: Math.round((LIFT_START_LB[exercise] ?? 150) * (1 + 0.008 * i) + ((i * 3 + k) % 4) * 3),
    }));
    const last = e1rm[e1rm.length - 1]!.value;
    const change = (back: number) => (last / e1rm[e1rm.length - 1 - back]!.value - 1) * 100;
    return {
      exercise,
      is_main: settings.main_lifts.includes(exercise),
      e1rm,
      pr: Math.max(...e1rm.map((p) => p.value)),
      change_28d_pct: change(4),
      change_84d_pct: change(12),
    };
  });
  return {
    unit: settings.strength_unit,
    lifts,
    relative: lifts
      .filter((l) => l.is_main)
      .map((l) => ({
        exercise: l.exercise,
        points: l.e1rm.map((p) => ({ date: p.date, value: p.value / BODYWEIGHT_LB })),
      })),
    volume_weeks: Array.from({ length: weeks }, (_, w) => weekStart(iso(-7 * (weeks - 1 - w)))),
    weekly_volume: Array.from({ length: weeks }, (_, w) =>
      MUSCLES.map((muscle, m) => {
        const sets = 6 + ((w * 3 + m * 5) % 8);
        return {
          week_start: weekStart(iso(-7 * (weeks - 1 - w))),
          muscle,
          sets,
          load_reps: sets * 800,
        };
      }),
    ).flat(),
  };
}

function trainingLoad(n: number): TrainingLoad {
  const pts = points.slice(-n);
  const from = pts[0]?.date ?? TODAY;
  return {
    points: pts,
    strain: days
      .flatMap((d) => [d.run, d.other])
      .filter((a): a is Activity => !!a && a.date_local >= from)
      .map((a) => ({ date: a.date_local, value: a.strain ?? 0 })),
    weeks: days
      .filter((d) => d.date >= from)
      .map((d) => ({
        week_start: weekStart(d.date),
        weekday: (new Date(`${d.date}T00:00:00Z`).getUTCDay() + 6) % 7,
        load: d.load,
      })),
  };
}

function raws(a: Activity): RawSummary[] {
  return a.sources.map((s, i) => ({
    id: a.id * 10 + i,
    source: s,
    source_app: s === "apple_health" ? "Apple Watch" : null,
    sport_raw:
      a.sport_family === "Run" ? (s === "apple_health" ? "Running" : "Run") : a.sport_family,
    start_utc: a.start_utc,
    end_utc: a.end_utc,
    distance_m: a.distance_m,
    avg_hr: a.avg_hr,
  }));
}

function activityItems(n: number): ActivityItem[] {
  return days
    .slice(-n)
    .flatMap((d) => [d.other, d.run])
    .filter((a): a is Activity => !!a)
    .reverse()
    .map((a) => ({ activity: a, load_method: "banister", raws: raws(a) }));
}

const settings: Settings = {
  timezone: "Europe/London",
  units: "metric",
  strength_unit: "lb",
  hr_max: null,
  hr_rest: null,
  sex: "male",
  protein_g_per_kg: 1.8,
  weight_goal_kg: 75,
  backfill_days: 365,
  sync_minutes: 30,
  launch_at_login: true,
  hae_summarize: true,
  hae_port: 8765,
  oauth_port: 8766,
  strava_client_id: "12345",
  whoop_client_id: "",
  repcount_folder: "~/Library/Mobile Documents/com~apple~CloudDocs/RepCount",
  lift_merges: [],
  main_lifts: ["Bench Press", "Hack squat", "Deadlift"],
  tracked_lifts: ["Lat pulldown", "Squat"],
};

const status = (ok: boolean) => ({
  syncing: false,
  last_attempt: ok ? `${TODAY}T08:00:00Z` : null,
  last_success: ok ? `${TODAY}T08:00:00Z` : null,
  last_error: null,
  paused_until: null,
  needs_reconnect: false,
  last_count: ok ? 3 : 0,
});

const connections: Connection[] = [
  {
    provider: "strava",
    name: "Strava",
    client_id: "12345",
    has_client_secret: true,
    connected: true,
    redirect_uri: "http://127.0.0.1:8766/oauth/callback/strava",
    status: status(true),
  },
  {
    provider: "whoop",
    name: "WHOOP",
    client_id: "",
    has_client_secret: false,
    connected: false,
    redirect_uri: "http://127.0.0.1:8766/oauth/callback/whoop",
    status: status(false),
  },
];

const hae: HaeInfo = {
  url: "http://192.168.1.20:8765/hae/ingest",
  lan_ip: "192.168.1.20",
  port: 8765,
  token: "demo-token-not-real-0000000000000000",
  listening: true,
  last_ingest: {
    received_at: `${TODAY}T07:55:00Z`,
    bytes: 48213,
    metrics: 412,
    workouts: 1,
    status: "ok",
    detail: null,
  },
  source_apps: ["Apple Watch", "iPhone", "MacroFactor"],
};

function today(args: Record<string, unknown>): Today {
  const d = days[days.length - 1]!;
  const r = recoveryDays[recoveryDays.length - 1]!;
  const p = points[points.length - 1]!;
  return {
    date: typeof args.date === "string" ? args.date : TODAY,
    recovery_score: 68,
    hrv: {
      compare: { value: r.hrv_ms ?? 60, mean7: 57.2, mean30: 58.9, z7: 1.2, z30: 0.6 },
      arrow: "up",
      source: "whoop",
    },
    rhr: {
      compare: { value: 51, mean7: 51.8, mean30: 52.4, z7: -0.4, z30: -0.7 },
      arrow: "flat",
      source: "whoop",
    },
    sleep_s: r.sleep_s,
    sleep_perf: r.sleep_perf,
    load: p,
    acwr_band:
      p.acwr == null
        ? null
        : p.acwr < 0.8
          ? "under"
          : p.acwr <= 1.3
            ? "optimal"
            : p.acwr <= 1.5
              ? "caution"
              : "high_risk",
    fuel: fuelPoints[fuelPoints.length - 1]!.fuel,
    weight_trend_kg: 75.9,
    weight_change_7d_kg: -0.3,
    activities: [d.run, d.other].filter((a): a is Activity => !!a),
    hr: { hr_max: 188, hr_rest: 49, sex: "male" },
  };
}

const info: AppInfo = {
  version: "dev",
  data_dir: "~/Library/Application Support/app.baseline",
  log_dir: "~/Library/Logs/Baseline",
  today: TODAY,
};

const held: RawSummary[] = [
  {
    id: 99001,
    source: "apple_health",
    source_app: "Apple Watch",
    sport_raw: "Running",
    start_utc: `${iso(-2)}T07:02:00Z`,
    end_utc: `${iso(-2)}T07:40:00Z`,
    distance_m: 7020,
    avg_hr: 151,
  },
];

export async function mock<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const n = Number(args.days ?? args.weeks ?? 0);
  const answers: Record<string, () => unknown> = {
    app_info: () => info,
    get_settings: () => settings,
    save_settings: () => Object.assign(settings, args.settings),
    today_view: () => today(args),
    training_load: () => trainingLoad(n),
    running: () => running(n),
    strength: () => strength(n),
    recovery: () => recoveryDays.slice(-n),
    fuel: () => fuelPoints.slice(-n),
    weight_goal: () => ({
      goal_kg: 75,
      current_kg: 78.2,
      trend_kg: 78.0,
      avg_7d_kg: 78.1,
      avg_30d_kg: 78.6,
      change_7d_kg: -0.3,
      change_30d_kg: -1.1,
      remaining_kg: -3.0,
      weekly_rate_kg: -0.26,
      eta: iso(81),
    }),
    activities: () => activityItems(n),
    unlinked_records: () => held,
    connections: () => connections,
    hae_info: () => hae,
    rotate_hae: () => hae,
    sync_now: () => undefined,
    repcount_status: () => ({
      folder: settings.repcount_folder,
      last_import: {
        at: `${TODAY}T08:00:00Z`,
        counts: { new: 12, existing: 340, bad: 0 },
      },
      error: null,
    }),
    import_repcount_csv: () => ({ new: 12, existing: 340, bad: 0 }),
  };
  const f = answers[cmd];
  if (!f) throw `"${cmd}" is only available in the Baseline app`;
  return f() as T;
}
