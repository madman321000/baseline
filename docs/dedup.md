# Deduplication

_Filled in M6._

## Field semantics across sources (decided before M6)

- `kj` is **energy expended** in kJ for every source. Apple Health active energy and WHOOP `kilojoule` are
  already expended energy. Strava's `kilojoules` is mechanical work from a power meter; at ~24% gross efficiency
  1 kJ of work ≈ 1 kcal expended, so the Strava connector stores `kilojoules × 4.184`.
