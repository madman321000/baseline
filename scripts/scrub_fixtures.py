#!/usr/bin/env python3
"""Scrub PII from captured API payloads.

Reads every `*.raw.json` under the given directory and writes a scrubbed
`*.json` next to it. Raw files are git-ignored; only scrubbed ones are committed.

What is scrubbed:
  * names, emails, usernames, cities/states/countries, profile photos, bios
  * GPS: latlng streams, start/end_latlng, lat/lon keys, map polylines, workout routes
  * OAuth tokens, photos
Free text (activity names, descriptions) is kept apart from emails: review it by eye before committing.
  * user/athlete ids are replaced with a fixed fake id
Health values (HR, pace, kcal, dates) are kept: they are the point of the fixture.
"""
import json
import pathlib
import re
import sys

DROP = {
    "firstname", "lastname", "username", "email", "city", "state", "country",
    "profile", "profile_medium", "bio", "premium", "summit", "friend", "follower",
    "first_name", "last_name", "location_city", "location_state", "location_country",
    "route", "summary_polyline", "polyline", "foodType", "photos",
    # credentials that can appear in captured OAuth/API responses
    "access_token", "refresh_token", "embed_token", "id_token", "token", "client_secret",
    "authorization", "Authorization", "code", "nickname",
}
BLANK_GPS = {
    "latlng", "start_latlng", "end_latlng", "map",
    "start_latitude", "start_longitude", "end_latitude", "end_longitude",
    "lat", "lon", "lng", "latitude", "longitude", "location",
}
FAKE_ID_KEYS = {"user_id", "athlete_id"}
FAKE_ID = 4242
EMAIL = re.compile(r"[\w.+-]+@[\w-]+(\.[\w-]+)+")
# "Jane Doe's iPhone" -> "iPhone" (device names usually carry the owner's name)
POSSESSIVE = re.compile(r"^[^|]*?['\u2019]s\s+")
# Top-level documents that *are* the athlete/profile: their own `id` is personal.
PROFILE_HINT_KEYS = {"firstname", "lastname", "first_name", "last_name", "username", "email"}


def scrub_str(v: str, key=None) -> str:
    v = EMAIL.sub("redacted@example.com", v)
    if key in {"source", "name", "sourceName", "gear"}:
        v = "|".join(POSSESSIVE.sub("", part) for part in v.split("|"))
    return v


def scrub(node, parent_key=None):
    if isinstance(node, dict):
        out = {}
        if node.get("type") == "latlng" and "data" in node:  # Strava stream, array form
            node = {**node, "data": []}
        if PROFILE_HINT_KEYS & node.keys() and isinstance(node.get("id"), int):
            node = {**node, "id": FAKE_ID}
        for k, v in node.items():
            # `code` is an OAuth authorization code only at the top level of a captured response;
            # nested (e.g. {"error": {"code": "rate_limited"}}) it is an error code worth keeping.
            if k == "code" and parent_key is not None and not isinstance(v, (dict, list)):
                out[k] = v
                continue
            if k in DROP:
                continue
            if k in BLANK_GPS:
                out[k] = [] if isinstance(v, list) else None
                continue
            if k in FAKE_ID_KEYS and isinstance(v, int):
                out[k] = FAKE_ID
                continue
            if k == "athlete" and isinstance(v, dict):
                out[k] = {"id": FAKE_ID}
                continue
            if isinstance(v, str):
                owned = parent_key in {"source", "gear", "shoes", "bikes"} or (k != "name")
                out[k] = scrub_str(v, k if owned else None)
                continue
            out[k] = scrub(v, k)
        return out
    if isinstance(node, list):
        return [scrub(x, parent_key) for x in node]
    if isinstance(node, str):
        return scrub_str(node)
    return node


def main(root: str) -> int:
    n = 0
    for raw in pathlib.Path(root).rglob("*.raw.json"):
        dst = raw.with_name(raw.name.replace(".raw.json", ".json"))
        data = json.loads(raw.read_text())
        dst.write_text(json.dumps(scrub(data), indent=2, ensure_ascii=False) + "\n")
        print(f"scrubbed {raw} -> {dst}")
        n += 1
    if n == 0:
        print("no *.raw.json files found")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "fixtures"))
