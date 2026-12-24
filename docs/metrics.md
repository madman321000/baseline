# Metrics

All metrics are pure functions in `crates/core/src/metrics/`. Each one has unit tests with hand-computed expected
values (the arithmetic is in the test comments). Units: seconds, metres, bpm, kg, kcal.
Day bucketing uses the **local** date of the canonical activity.

**Bad inputs.** Non-finite (NaN/∞) or negative values never propagate. Daily loads, zone seconds, weigh-ins and
run distances that are not finite and ≥ 0 are ignored. `mean`/`std_dev`/`median` skip non-finite values. Functions
whose output would be meaningless return `None` (e.g. `acwr_band(NaN)`, `z_score(NaN, …)`).

---

## TRIMP (per session) — `metrics/trimp.rs`

**Banister TRIMP** (used when the session has an average HR):

```
HRr   = clamp((HRavg − HRrest) / (HRmax − HRrest), 0, 1)
TRIMP = T_min × HRr × k × e^(b · HRr)
```

| Sex (setting) | k | b |
|---|---|---|
| male (default) | 0.64 | 1.92 |
| female | 0.86 | 1.67 |

`T_min` is moving time in minutes when known, otherwise elapsed duration. The caller chooses: `session_load`
takes whatever duration it is given.

**Edwards TRIMP** (fallback when there is no average HR but zone times exist, e.g. some WHOOP records):

```
TRIMP = Σ_{z=1..5} minutes_in_zone_z × z
```

Time below Z1, and non-finite or negative zone seconds, contribute nothing.

**No HR:** load = 0 and the session is flagged `no_hr` (`LoadMethod::NoHr`). The UI shows a badge.

Edge cases:
- `HRmax ≤ HRrest` or a duration of 0 → Banister is unusable and we fall back to Edwards / NoHr.
- HR above HRmax clamps HRr to 1. HR below rest clamps it to 0.

Reference: Banister E.W. (1991), *Modeling elite athletic performance*. Edwards S. (1993), *The Heart Rate Monitor Book*.

## Daily load — `metrics/load.rs::daily_load`

`L_d = Σ TRIMP` over the canonical activities whose **local date** is `d`. Only canonical (merged) activities count,
so a run seen by Strava, WHOOP and Apple Health is counted once.

## ATL / CTL / TSB — `metrics/load.rs::pmc`

Exponentially weighted moving averages over every calendar day. Days without training have load 0.

```
α(τ)  = 1 − e^(−1/τ)
ATL_t = ATL_{t−1} + (L_t − ATL_{t−1}) · α(7)      fatigue
CTL_t = CTL_{t−1} + (L_t − CTL_{t−1}) · α(42)     fitness
TSB_t = CTL_{t−1} − ATL_{t−1}                     form (what you bring into today)
```

The series starts at 0/0 at the beginning of history. A window can also be computed from a seed `(ATL, CTL)` for
the day before it starts. Over a long, steady load ATL and CTL converge to that load, and TSB converges to 0
(a unit test checks this).

Reference: Banister impulse–response model; Coggan's Performance Manager (ATL/CTL/TSB naming).

## ACWR — `metrics/load.rs::acwr`

```
ACWR_t = ATL_t / CTL_t           (None while CTL < 1, i.e. not enough history)
```

This is the EWMA form: ATL and CTL already include today's load.

| Band | Range | Meaning |
|---|---|---|
| Under | < 0.8 | Detraining / underloaded |
| Optimal | 0.8 – 1.3 | The "sweet spot" |
| Caution | 1.3 – 1.5 | Ramping quickly |
| High risk | > 1.5 | Spike: injury risk rises |

The plan defines < 0.8, 0.8–1.3 and > 1.5. We name the 1.3–1.5 gap "Caution", and 1.5 itself counts as Caution.
`acwr_band` returns `None` for non-finite or negative input.

Shown prominently on Today, because the user is ramping back into running for a half marathon.
Reference: Gabbett T.J. (2016), *Br J Sports Med* 50:273. Williams et al. (2017) on the EWMA ACWR.

## WHOOP strain

Shown as-is (0–21) next to TRIMP. It is never mixed into load: different scale, proprietary model.

## Readiness — `metrics/readiness.rs`

- **Recovery score**: WHOOP's `recovery_score` (0–100) as-is.
- **HRV and RHR vs baseline**: for today's value `x`, take the preceding 7 days (and, separately, 30 days), *excluding today*:

  ```
  z = (x − mean(window)) / sd(window)      sample sd; needs ≥ 3 values and sd > 0, else None
  ```

  `trend_arrow(z)` turns z into an arrow: Up/Down at |z| ≥ 0.5 (`ARROW_Z`) and StrongUp/StrongDown at |z| ≥ 1.5
  (`STRONG_ARROW_Z`). The direction is that of the value. The UI colours it by metric: HRV up is good, RHR up is bad.
- **Sleep**: duration and WHOOP sleep performance %.

Sources by precedence: WHOOP > Apple Health (see `docs/dedup.md`). One source per day, never mixed.

## Fuel — `metrics/fuel.rs`

```
energy_out = active_kcal + basal_kcal             (either may be missing; None if both are)
balance    = energy_in − energy_out               (None unless both known)
protein_g_per_kg = protein_g / weight_trend_kg
protein_target_g = weight_trend_kg × target_g_per_kg   (setting, default DEFAULT_PROTEIN_G_PER_KG = 1.8)
```

Energy in and protein come only from **MacroFactor-sourced** Apple Health samples. Active and basal energy come from Apple Health.

**Weight trend** (EWMA, α = 0.1). Days without a weigh-in carry the trend forward.

```
trend_t = trend_{t−1} + 0.1 · (weight_t − trend_{t−1})
```

The "7-day weight trend" is `weight_change_7d` = `trend_today − trend_{today−7}`.
Weigh-ins that are not finite and > 0 are ignored.

## Weight goal — `metrics/weight_goal.rs`

Shown only when the `weight_goal_kg` setting is set (stored in kg whatever the display units).

```
current        = latest valid weigh-in in the last 30 days
avg_7d, avg_30d = mean of valid weigh-ins in the last 7 / 30 days (today included)
change_7d/30d  = trend_today − trend_{today−7 / today−30}
remaining      = goal − trend_today
weekly_rate    = change_30d × 7 / 30
eta            = today + remaining / weekly_rate × 7 days
```

There is no `eta` when the trend moves away from the goal, when `|weekly_rate|` is below `MIN_WEEKLY_RATE_KG` (0.02 kg/week), or when the estimate is more than `MAX_ETA_DAYS` (5 years) away. If the trend already equals the goal, `eta` is today.

## Strength — `metrics/strength.rs`

Input: sets with exercise, load (kg, negative for assistance), reps, set type, workout start, and an
optional bodyweight (kg).

```
e1RM           = load × (1 + reps / 30)     (Epley; reps = 1 gives the load itself)
effective load = load                        (load >= 0)
               = bodyweight + load           (load < 0, assisted)
```

A set counts only when it is a **normal** set (warmups and dropsets never count), has **1–10 reps**, and its effective
load is finite and > 0. Assisted sets are skipped when bodyweight is unknown or not positive.

- **Best per workout**: the highest set e1RM per exercise and workout start.
- **Series**: an exercise's workout bests ordered by time.
- **All-time PR**: the maximum of the series. **Rolling PR**: the maximum within `(now − N days, now]`.
- **Percent change** (`SHORT_WINDOW_DAYS` = 28, `LONG_WINDOW_DAYS` = 84):
  `(best in (now − N, now] − best in (now − 2N, now − N]) / best in the earlier window × 100`.
  `None` when either window has no counted set.
- **Relative strength** = e1RM / bodyweight; `None` when bodyweight is unknown or not positive.

### Lift catalog — `lifts.rs`

Maps exercise names as written in RepCount to a canonical lift. Names are matched case-insensitively after trimming;
unknown exercises keep their trimmed name.

- **Default merges**: Pulldowns → Lat pulldown, Overhead press → Shoulder press, Tricep press down → Pushdowns.
- **Main lifts** (relative strength): Bench Press, Hack squat, Deadlift.
- **Tracked lifts** (1RM series, in addition to the main lifts): Lat pulldown, Cable Row, Barbell Row, T bar row,
  Straight arm lat pulldown, Face pulls, Incline Dumbbell Press, Shoulder Dumbbell Press, Incline Bench Press,
  Chest press, Shoulder press, Seated mid chest cable fly, Machine flies, Pushdowns, Overhead tricep rope extension,
  Barbell Bicep Curl, Hammer Curl, Curl machine 2, Curl machine, Incline dumbell curls, Cable curl, Squat,
  Split Squats, Leg Curls, Leg Extensions, Assisted Dips (assisted).
- **Overrides** (Settings): `lift_merges` (extra from → to pairs, added to the defaults), `main_lifts` and
  `tracked_lifts` (replace the default lists). Each `from` may appear only once (ignoring case). A merge target is
  resolved after all merges are applied, so a merge into a name that is itself merged follows the chain (cycles stop).
- **Volume** (`strength::total_volume_kg`): sum of effective load × reps over every set except warm-ups, tracked or
  not. Dropsets count; assisted sets use bodyweight + load and are skipped when bodyweight is unknown.

## Weekly running — `metrics/running.rs`

ISO weeks, starting Monday. **Runs only** (`SportFamily::Run`: Run, TrailRun, VirtualRun, treadmill…).

| Field | Definition |
|---|---|
| distance | Σ distance |
| avg pace | Σ moving time / Σ distance (s/km). This is time-weighted, **not** a mean of per-run paces. |
| longest run | the max-distance run, and its pace |
| pace by zone | Σ time in zone z / Σ distance in zone z, from Strava streams (time + distance attributed to zones) |
| fastest-km equivalent | best 1 km within any run that week, from streams (`best_effort_s`). Without streams, the fastest average pace of any run ≥ 1 km. |

`best_effort_s` treats time as piecewise-linear in distance between samples. The optimal window then starts or ends
at a sample, so two O(n) two-pointer passes (windows ending at a sample, windows starting at a sample) give the exact
optimum, even for sparse samples. Runs with a non-finite or negative distance or time are skipped.

The UI renders min/km or min/mi from s/km (`× 1.609344` for /mi).

## Weekly HR zones — `metrics/weekly_zones.rs` and `zones.rs`

Minutes and % of in-zone time in Z1–Z5 per ISO week, across all activities (or runs only).

**Zone model**: Strava athlete zones (`/athlete/zones`, the lower bound of each of the 5 ranges) when available.
Otherwise %HRmax lower bounds of 50/60/70/80/90 %. HR below Z1 is not counted.

**Per-activity zone time**, in precedence order:
1. **Strava streams** (`time`, `heartrate`, `distance`, `moving`). Each interval `[tᵢ, tᵢ₊₁)` is attributed to the zone of `hrᵢ`.
   Intervals > 120 s (`MAX_GAP_S`, pauses) and non-moving intervals are skipped. Distance is attributed the same way,
   which gives pace-by-zone. Samples are visited in time order even if unsorted, and non-finite timestamps are ignored.
2. **WHOOP `zone_durations`**: `zone_one..zone_five_milli` map to Z1..Z5, and `zone_zero` is dropped. WHOOP zones are
   %HRmax based, so they line up with the default model.
3. **Apple Health `heartRateData`** samples (per minute): same step attribution, using `Avg`.

## HR settings defaults — `metrics/trimp.rs::default_hr`

- **HRmax**: WHOOP body measurement `max_heart_rate`, else the max observed HR, else 190 (`DEFAULT_HR_MAX`).
- **HRrest**: the median of the last 30 days of resting HR (WHOOP > Apple Health), else 60 (`DEFAULT_HR_REST`).

Both can be overridden in Settings.

## Sport mapping — `sport.rs`

Each source has a table of exact names, matched on a normalised key (lowercase alphanumerics), so `TrailRun`,
`trail run` and `Trail-Run` are the same. Unknown names fall back to keywords. A keyword must start a **word**
(words are split on punctuation and camelCase), so "Treadmill Running" is a run but "Brunch", "Stride" and
"Sidewalk" are not. Wheelchair-pace workouts and "Swim Bike Run" map to Other. Anything else is Other.
