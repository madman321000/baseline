"""Tests for scrub_fixtures.py: python3 -I scripts/test_scrub_fixtures.py"""
import importlib.util
import pathlib

spec = importlib.util.spec_from_file_location("scrub", pathlib.Path(__file__).with_name("scrub_fixtures.py"))
scrub = importlib.util.module_from_spec(spec)
spec.loader.exec_module(scrub)

athlete = {"id": 98765, "firstname": "Jane", "lastname": "Doe", "city": "Berlin", "sex": "F", "weight": 60.0}
out = scrub.scrub(athlete)
assert out == {"id": 4242, "sex": "F", "weight": 60.0}, out

streams = [{"type": "latlng", "data": [[52.5, 13.4]]}, {"type": "heartrate", "data": [120, 121]}]
out = scrub.scrub(streams)
assert out[0]["data"] == [] and out[1]["data"] == [120, 121], out

keyed = {"latlng": {"data": [[1, 2]]}, "start_latlng": [1, 2], "map": {"polyline": "x"}}
assert scrub.scrub(keyed) == {"latlng": None, "start_latlng": [], "map": None}

hae = {"source": "Jane Doe's iPhone|MacroFactor", "notes": "ran with bob@example.com",
       "w": {"source": {"name": "Jane’s Apple Watch", "identifier": "com.apple.health"}, "name": "Outdoor Run"},
       "foodType": "Chicken"}
out = scrub.scrub(hae)
assert out["source"] == "iPhone|MacroFactor", out
assert out["notes"] == "ran with redacted@example.com", out
assert out["w"]["source"]["name"] == "Apple Watch", out
assert out["w"]["name"] == "Outdoor Run", out  # workout names untouched
assert "foodType" not in out

whoop = {"user_id": 10129, "records": [{"user_id": 10129, "score": {"strain": 8.2}}]}
assert scrub.scrub(whoop) == {"user_id": 4242, "records": [{"user_id": 4242, "score": {"strain": 8.2}}]}
print("scrub tests: ok")
