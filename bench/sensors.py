"""Which public recordings to use for each sensor, and how to compare the two tools' readings."""


def celsius(high, low, mask):
    return round((((high & mask) << 8 | low) - 400) * 0.1, 1)


def schrader(b):
    b = int.from_bytes(b, "big") >> 4
    b = b.to_bytes(8, "big")
    return "%07X" % int.from_bytes(bytes([b[1] & 15]) + b[2:5], "big"), round(b[5] * 2.5, 1), b[6] - 50


def tx141w(b):
    ident = (b[0] & 7) << 16 | b[1] << 8 | b[2]
    first, second = b[4] << 4 | b[5] >> 4, (b[5] & 15) << 8 | b[6]
    if b[3] & 15 == 1:
        return ident, "temperature", round((first - 500) * 0.1, 1), second
    return ident, "wind", round(first * 0.1, 1), second


def toyota(b):
    """halfbit gives the 144 half-bits. Equal halves make a one."""
    half = [b[i // 8] >> (7 - i % 8) & 1 for i in range(144)]
    d = int("".join("01"[half[i] == half[i + 1]] for i in range(0, 144, 2)), 2).to_bytes(9, "big")
    return d[:4].hex(), round(((d[4] & 127) << 1 | d[5] >> 7) * 0.25 - 7, 2), ((d[5] & 127) << 1 | d[6] >> 7) - 40


def climate(d):
    return d["id"], round(d["temperature_C"], 1), d["humidity"]


def wh24(b):
    return b[1], celsius(b[3], b[4], 7), b[5]


# code: rtl_433's decoder number. length: of the packet, in seconds. lead: how much earlier
# than rtl_433 halfbit puts the start. group: copies this close together are one message.
SENSORS = {
    "toyota": dict(
        title="Toyota PMV-C210 tyre", code=88, model="Toyota", length=0.0078, files=["Toyota_TPMS/**/*"], ours=toyota,
        theirs=lambda d: (d["id"], round(d["pressure_PSI"], 2), round(d["temperature_C"]))),
    "eg53ma4": dict(
        title="Schrader EG53MA4 tyre", code=95, model="Schrader-EG53MA4", length=0.028, lead=0.0007,
        files=["Schrader_EG53MA4_TPMS/01/*", "Schrader_TPMS_SMD3MA4/02/*"],
        ours=lambda b: (b[4:7].hex().upper(), round(b[7] * 2.5, 1), b[8]),
        theirs=lambda d: (d["id"], round(d["pressure_kPa"], 1), round(d["temperature_F"]))),
    "schrader": dict(
        title="Schrader tyre", code=60, model="Schrader", length=0.0168, files=["Schrader/01/*"], ours=schrader,
        theirs=lambda d: (d["id"], round(d["pressure_kPa"], 1), round(d["temperature_C"]))),
    "gm": dict(
        title="GM aftermarket tyre", code=275, model="GM-Aftermarket", length=0.03, lead=0.0009, files=["gm_tpms/*"],
        ours=lambda b: (int.from_bytes(b[2:7], "big"), round(b[7] * 2.75, 1), b[8] - 60),
        theirs=lambda d: (d["id"], round(d["pressure_kPa"], 1), round(d["temperature_C"]))),
    "wh31e": dict(
        title="Ambient Weather WH31E", code=113, model="AmbientWeather-WH31E", length=0.0055,
        files=["ambient_weather/04/*", "ambient_weather/06/*"],
        ours=lambda b: (b[1], celsius(b[2], b[3], 3), b[4]), theirs=climate),
    "wh25": dict(
        title="Fine Offset WH25", code=78, model="Fineoffset-WH25", length=0.006, lead=-0.0203,
        files=["fineoffset/fineoffset_wh25/**/*"],
        ours=lambda b: ((b[0] & 15) << 4 | b[1] >> 4, celsius(b[1], b[2], 3), b[3]), theirs=climate),
    "wh24": dict(
        title="Fine Offset WH24", code=78, model="Fineoffset-WH24", length=0.0113,
        files=["fineoffset/fineoffset_wh2303/**/*", "fineoffset/fineoffset_wh24/**/*"], ours=wh24, theirs=climate),
    "wh65b": dict(
        title="Fine Offset WH65B", code=78, model="Fineoffset-WH65B", length=0.0113,
        files=["fineoffset/fineoffset_wh65b/**/*"], ours=wh24, theirs=climate),
    "acurite": dict(
        title="Acurite Tower", code=40, model="Acurite-Tower", length=0.039, group=0.5, files=["acurite/Acurite_592TXR/*"],
        ours=lambda b: ((b[0] & 63) << 8 | b[1], round(((b[4] & 127) << 7 | b[5] & 127) * 0.1 - 100, 1), b[3] & 127),
        theirs=climate),
    "tx141w": dict(
        title="LaCrosse TX141W", code=73, model="LaCrosse-TX141W", length=0.42, group=0.5,
        files=["lacrosse/tx145wsdth/0*/*", "lacrosse/tx141w/*"], ours=tx141w,
        theirs=lambda d: (d["id"], "temperature", round(d["temperature_C"], 1), d["humidity"]) if "temperature_C" in d
        else (d["id"], "wind", round(d["wind_avg_km_h"], 1), d["wind_dir_deg"])),
}
