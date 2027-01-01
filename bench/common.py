import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
HALFBIT = os.environ.get("HALFBIT", str(HERE.parent / "target/release/halfbit"))
RTL_433 = os.environ.get("RTL_433", "rtl_433")
RATE = 250_000

# rtl_433 is run with each of these, and its best score counts.
AUTO = ["-Y", "autolevel"]
RTL_SETTINGS = [
    [],
    AUTO,
    AUTO + ["-Y", "magest"],
    AUTO + ["-Y", "minsnr=3"],
    AUTO + ["-Y", "magest", "-Y", "minsnr=3"],
    AUTO + ["-Y", "magest", "-Y", "minsnr=6"],
]


def json_lines(command):
    try:
        out = subprocess.run(command, capture_output=True, text=True, errors="ignore").stdout
    except FileNotFoundError:
        sys.exit(f"{command[0]} not found. See bench/README.md")
    return [json.loads(line) for line in out.splitlines() if line.startswith("{")]


def halfbit(path, sensor):
    return json_lines([HALFBIT, "decode", str(path), "-p", sensor])


def rtl_433(path, *settings):
    return json_lines([RTL_433, "-c", "/dev/null", "-r", str(path), "-F", "json", *settings])


def recordings_dir():
    path = Path(sys.argv[1] if len(sys.argv) > 1 else HERE / "rtl_433_tests")
    if not (path / "tests").is_dir():
        sys.exit(f"{path} is not a copy of rtl_433_tests. See bench/README.md")
    return path / "tests"
