# Fixtures

Real API payloads with PII removed, used by the parser snapshot tests.

1. Save a captured response as `fixtures/<source>/<name>.raw.json`. `*.raw.json` is git-ignored.
2. Run `just fixtures-scrub`. It writes `<name>.json` without names, emails, GPS, routes or food names.
3. Check the scrubbed file by eye, then commit it.

Files named `*.synthetic.json` were built from the provider's documented schema (see `docs/sources.md`),
not captured. Replace them with real captures when available.
