# Metrics

All metrics are pure functions in `crates/core/src/metrics/`. Each one has unit tests with hand-computed expected
values (the arithmetic is in the test comments). Units: seconds, metres, bpm, kg, kcal.
Day bucketing uses the **local** date of the canonical activity.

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

`T_min` is moving time in minutes when known, otherwise elapsed duration.

**Edwards TRIMP** (fallback when there is no average HR but zone times exist, e.g. some WHOOP records):

```
TRIMP = Σ_{z=1..5} minutes_in_zone_z × z
```

Time below Z1 contributes nothing.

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

  The UI turns z into arrows. HRV up is good and RHR up is bad: ↑/↓ at |z| ≥ 0.5, double arrows at |z| ≥ 1.5.
- **Sleep**: duration and WHOOP sleep performance %.

Sources by precedence: WHOOP > Apple Health (see `docs/dedup.md`). One source per day, never mixed.

## Fuel — `metrics/fuel.rs`

```
energy_out = active_kcal + basal_kcal             (either may be missing; None if both are)
balance    = energy_in − energy_out               (None unless both known)
protein_g_per_kg = protein_g / weight_trend_kg
protein_target_g = weight_trend_kg × target_g_per_kg   (setting, default 1.8)
```

Energy in and protein come only from **MacroFactor-sourced** Apple Health samples. Active and basal energy come from Apple Health.

**Weight trend** (EWMA, α = 0.1). Days without a weigh-in carry the trend forward.

```
trend_t = trend_{t−1} + 0.1 · (weight_t − trend_{t−1})
```

The "7-day weight trend" is `trend_today − trend_{today−7}`.

## Weekly running — `metrics/running.rs`

ISO weeks, starting Monday. **Runs only** (`SportFamily::Run`: Run, TrailRun, VirtualRun, treadmill…).

| Field | Definition |
|---|---|
| distance | Σ distance |
| avg pace | Σ moving time / Σ distance (s/km). This is time-weighted, **not** a mean of per-run paces. |
| longest run | the max-distance run, and its pace |
| pace by zone | Σ time in zone z / Σ distance in zone z, from Strava streams (time + distance attributed to zones) |
| fastest-km equivalent | best 1 km within any run that week, from streams (`best_effort_s`, interpolated). Without streams, the fastest average pace of any run ≥ 1 km. |

The UI renders min/km or min/mi from s/km (`× 1.609344` for /mi).

## Weekly HR zones — `metrics/weekly_zones.rs` and `zones.rs`

Minutes and % of in-zone time in Z1–Z5 per ISO week, across all activities (or runs only).

**Zone model**: Strava athlete zones (`/athlete/zones`, the lower bound of each of the 5 ranges) when available.
Otherwise %HRmax lower bounds of 50/60/70/80/90 %. HR below Z1 is not counted.

**Per-activity zone time**, in precedence order:
1. **Strava streams** (`time`, `heartrate`, `distance`, `moving`). Each interval `[tᵢ, tᵢ₊₁)` is attributed to the zone of `hrᵢ`.
   Intervals > 120 s (pauses) and non-moving intervals are skipped. Distance is attributed the same way, which gives pace-by-zone.
2. **WHOOP `zone_durations`**: `zone_one..zone_five_milli` map to Z1..Z5, and `zone_zero` is dropped. WHOOP zones are
   %HRmax based, so they line up with the default model.
3. **Apple Health `heartRateData`** samples (per minute): same step attribution, using `Avg`.

## HR settings defaults

- **HRmax**: WHOOP body measurement `max_heart_rate`, else the max observed HR, else 190.
- **HRrest**: the median of the last 30 days of resting HR (WHOOP > Apple Health), else 60.

Both can be overridden in Settings.
