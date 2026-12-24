# Baseline

A macOS-only, local-first training dashboard. It pulls **Strava** and **WHOOP**, receives **Apple Health**
(including MacroFactor nutrition) from the iPhone app **Health Auto Export**, merges duplicate sessions into one
activity each, and shows load, readiness, fuel, running paces and HR zones. All data stays on your Mac; secrets
live in the macOS Keychain. There are no Baseline servers and no accounts.

## Contents
- [Install](#install)
- [Connect your data](#connect-your-data)
- [Using it](#using-it)
- [Your data](#your-data)
- [Develop](#develop)
- [Release, signing and notarization](#release-signing-and-notarization)
- [Memory footprint](#memory-footprint)

## Install

Download `Baseline_<version>_aarch64.dmg` from the GitHub release (Apple silicon, macOS 12 or newer), open it and
drag **Baseline** to Applications.

If the build is **unsigned**, macOS blocks the first launch. On macOS 15 or newer open **System Settings → Privacy &
Security** and press **Open Anyway** next to the Baseline message (on older macOS: right-click Baseline → **Open** →
**Open**), or run

```bash
xattr -dr com.apple.quarantine /Applications/Baseline.app
```

Baseline lives in the menu bar (tray: Open / Sync now / Quit). Closing the window keeps it running so the Health
Auto Export receiver stays available; **Settings → Open at login** starts it with your Mac.

To build it yourself instead, see [Develop](#develop) and run `just bundle`.

## Connect your data

Open **Connections**. Each source is independent; connect whichever you use.

### Strava
1. At [strava.com/settings/api](https://www.strava.com/settings/api) create an API application. Set
   **Authorization Callback Domain** to `127.0.0.1`.
2. In Baseline, paste the **Client ID** and **Client Secret** and press **Save**. The secret goes to the Keychain.
3. Press **Connect**, sign in to Strava in the browser and allow access. Baseline asks for
   `read,activity:read_all,profile:read_all` (private activities and your heart-rate zones); connecting fails if
   `activity:read_all` is unticked.
4. The first sync backfills **History to fetch** days (Settings, default 365). Strava allows 100 read requests per
   15 minutes, so a long backfill pauses at the limit and resumes by itself; the card shows when.

### WHOOP
1. At [developer-dashboard.whoop.com](https://developer-dashboard.whoop.com) create an app with the scopes
   `read:recovery read:cycles read:workout read:sleep read:body_measurement` and `offline`.
   Add the redirect URI shown on the WHOOP card (`http://127.0.0.1:8766/oauth/callback/whoop` by default).
2. Paste the Client ID and Secret, **Save**, then **Connect**.

> Not yet verified: whether WHOOP's dashboard accepts an `http://127.0.0.1` redirect URI for every app type. If it
> refuses, please open an issue with the message it shows.

### RepCount
1. In RepCount (Premium) open **Statistics** and use the **CSV export** at the bottom.
2. From the share sheet, save the file to the folder Baseline watches (for example a folder in iCloud Drive).
3. On the **RepCount** card, enter that folder under **Watched folder** and press **Save folder**. Baseline imports
   new or changed `.csv` files there at startup and on each sync. **Import CSV** imports one file by hand.

The card shows the last import time and how many sets were new, already stored (existing) or unreadable (bad).
Every export holds your full history, so importing the same file again adds nothing.

### Apple Health via Health Auto Export (HAE)
Your iPhone pushes Apple Health data to Baseline over your local network. Nutrition from **MacroFactor** arrives
this way: in MacroFactor, allow it to write nutrition to Apple Health.

1. On the **Connections** screen, note the **URL** (your Mac's LAN address, port 8765) and the **token**.
2. In Health Auto Export → Automations, add a **REST API** automation for **Health Metrics**:
   - URL: the URL from Baseline; Header: `X-Baseline-Token` = the token
   - Export Format **JSON**, Export Version **2**
   - Date Range **Default** or **Previous 7 Days**; Sync Cadence as you like (e.g. every hour)
   - **Summarize Data** on (recommended). If you turn it off, also turn off **Settings → Health Auto Export
     "Summarize Data" is on** in Baseline: the two must match.
3. Add a second automation the same way for **Workouts** (include heart-rate data).
4. Run each once (*Manual export*). The card shows the last push and which apps were seen (look for MacroFactor).

The iPhone and the Mac must be on the same network, and the Mac awake with Baseline running. Only the HAE
endpoint listens on the network, and it refuses requests without the token; **new token** rotates it (update HAE).

## Using it
- **Day**: WHOOP recovery, HRV and resting HR against your 7-day baseline, sleep, fitness/fatigue/form, the
  acute:chronic band, energy in/out, protein against target, weight trend, and the day's activities. Step back
  to earlier days, or return to today.
- **Training load**: daily TRIMP with fitness (42-day) and fatigue (7-day), form, WHOOP strain beside it, and the
  week × weekday pattern (3D, with a 2D heatmap a click away).
- **Running**: weekly distance, time in HR zones (runs or all training), a weekly table (pace per zone, best km),
  pace against HR.
- **Recovery**, **Fuel**: trends of each measure, and the previous day's load against next-morning HRV.
- **Activities**: every session once, with the source records behind it. Select activities to **merge** them,
  **split** one into its records, or **reset** an edited one to automatic merging. Records that overlap an
  activity you edited appear under **Needs review** instead of being merged silently.

How every number is computed: [docs/metrics.md](docs/metrics.md). How duplicates are merged and which source wins
each daily metric: [docs/dedup.md](docs/dedup.md).

## Your data
- **Database**: `~/Library/Application Support/dev.baseline.desktop/baseline.sqlite` (SQLite). **Settings** shows
  the exact path.
- **Logs**: `~/Library/Logs/Baseline/` (no tokens or health values are logged).
- **Secrets**: one Keychain item, service `dev.baseline.desktop`, account `secrets`, holding every token and
  client secret as JSON, so macOS asks for access once. Items from older versions are moved into it on first use.
- **Export**: quit Baseline and copy `baseline.sqlite`; open it with any SQLite tool (`sqlite3`, DB Browser). Raw
  records are kept as received (`raw_activity`, `metric_point`, …), merged ones in `activity`.
- **Reset**: quit Baseline, then

  ```bash
  rm -rf ~/Library/Application\ Support/dev.baseline.desktop
  ```

  and, to remove the secrets too, delete the Keychain item:

  ```bash
  security delete-generic-password -s dev.baseline.desktop -a secrets
  ```

  **Disconnect** on the Connections screen removes a provider's tokens but keeps its data.

## Develop

Prerequisites (once):

```bash
xcode-select --install
```

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

```bash
brew install just node@22
```

```bash
cargo install tauri-cli --version "^2" --locked
```

```bash
cargo install cargo-nextest --locked
```

```bash
cargo install sqlx-cli --version "^0.9" --no-default-features --features sqlite,rustls --locked
```

(sqlx-cli is only needed for new migrations.) Rust 1.92 or newer.

```bash
just setup
```

```bash
just dev
```

`just dev` runs the app with a hot-reloading UI against your normal data folder; `just dev-sandbox` uses a
throwaway one (`BASELINE_DATA_DIR`). `npm run dev` in
`ui/` shows the UI in a browser with synthetic demo data. `just check` is the full gate (format, clippy, tests,
svelte-check, vitest). Run it locally before pushing: CI only runs `just ci`, a small Linux gate (formatting,
baseline-core clippy and tests, the core-purity rule and the fixture scrubber's test). [CLAUDE.md](CLAUDE.md) has the architecture and every command;
[docs/architecture.md](docs/architecture.md) the runtime.

## Release, signing and notarization

`just bundle` builds `Baseline.app` and a `.dmg` locally. Pushing a tag `v*` runs
`.github/workflows/release.yml` on macOS and attaches the `.dmg` and a zipped `.app` to a GitHub release:

```bash
git tag v0.1.0 && git push origin v0.1.0
```

Without signing secrets the build is ad-hoc signed (see [Install](#install) for the first launch). To ship a
**signed and notarized** build with your Apple Developer account:

1. In Xcode → Settings → Accounts (or developer.apple.com → Certificates), create a **Developer ID Application**
   certificate. Export it from Keychain Access as a `.p12` with a password.
2. Create an app-specific password at [account.apple.com](https://account.apple.com) (Sign-In and Security →
   App-Specific Passwords). Note your **Team ID** (developer.apple.com → Membership).
3. In the GitHub repository → Settings → Secrets and variables → Actions, add:

   | Secret | Value |
   |---|---|
   | `APPLE_CERTIFICATE` | the `.p12`, base64: `base64 -i cert.p12 \| pbcopy` |
   | `APPLE_CERTIFICATE_PASSWORD` | the `.p12` password |
   | `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Your Name (TEAMID)` |
   | `APPLE_ID` | your Apple ID email |
   | `APPLE_PASSWORD` | the app-specific password |
   | `APPLE_TEAM_ID` | your Team ID |

4. Push a tag. The workflow passes these to `cargo tauri build`, which signs, notarizes and staples the app.

To sign locally instead, export the same variables in your shell before `just bundle`.

## Memory footprint

Targets: under ~40 MB for the app process while idle in the tray, under ~200 MB in total with the window open
(the WebKit view is most of it). Measure on your Mac with:

```bash
scripts/measure-memory.sh 60
```

> Not measured yet: the builds so far ran on Linux CI containers. The numbers will be added here from a release
> build on Apple silicon.
