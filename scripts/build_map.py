"""Rebuild assets/map.json with Python 3, independently of the Rust build.

Pass the two local input paths in order. Both datasets are public domain.
https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_50m_admin_0_map_units.geojson
https://davidmegginson.github.io/ourairports-data/airports.csv
"""
import csv
import json
import sys
from pathlib import Path

ASSETS = Path(__file__).resolve().parents[1] / "assets"
# Local city/legacy codes mapped to the corresponding OurAirports ident.
ALIASES = {"FRU": "UAFM", "JXG": "CN-0154", "KIV": "LUKK", "QWJ": "SDAI", "TXL": "DE-0876"}


def land(path):
    # Equirectangular view from 86 N to 60 S. See renderMarkers in assets/app.js.
    world = json.loads(path.read_text(encoding="utf8"))
    regions = {}
    for feature in world["features"]:
        props = feature["properties"]
        if props["NAME"] == "Antarctica":
            continue
        cc = props["ISO_A2_EH"]
        paths = regions.setdefault(cc if cc != "-99" else props["GU_A3"], [])
        geom = feature["geometry"]
        polygons = [geom["coordinates"]] if geom["type"] == "Polygon" else geom["coordinates"]
        for polygon in polygons:
            for ring in polygon:
                # Snap adjacent coastlines to a shared grid. Retain small islands.
                points = []
                for lon, lat in ring[:-1]:
                    xy = (round((lon + 180) * 6) / 2, round((86 - lat) * 7) / 2)
                    if not points or xy != points[-1]:
                        points.append(xy)
                if len(set(points)) < 3:
                    points = [((lon + 180) * 3, (86 - lat) * 3.5) for lon, lat in ring[:-1]]
                    points = [(round(x, 2), round(y, 2)) for x, y in points]
                paths.append("M" + " ".join("%g,%g" % xy for xy in points) + "Z")
    return {code: "".join(paths) for code, paths in regions.items()}


def locations(path):
    by_airport = {}
    with path.open(encoding="utf8", newline="") as f:
        for a in csv.DictReader(f):
            for key in (a["iata_code"], a["ident"]):
                if key:
                    by_airport[key, a["iso_country"]] = a
    points = {}
    with (ASSETS / "colos.csv").open(encoding="utf8", newline="") as f:
        for code, cc, city in csv.reader(f):
            a = by_airport[ALIASES.get(code, code), cc]
            points[code] = [round(float(a["longitude_deg"]), 2),
                            round(float(a["latitude_deg"]), 2), city or a["municipality"]]
    return points


if __name__ == "__main__":
    world, airports = map(Path, sys.argv[1:])
    data = {"land": land(world), "locations": locations(airports)}
    with (ASSETS / "colos.csv").open(encoding="utf8", newline="") as f:
        missing = {cc for _, cc, _ in csv.reader(f)} - data["land"].keys()
        if missing:
            raise ValueError(f"Missing region outlines: {missing}")
    print(len(data["locations"]), "locations")
    (ASSETS / "map.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )
