"""Parse frozen benchmark program outputs into portable measurement tables."""
from pathlib import Path
import csv
import re
from collections import defaultdict
from statistics import median

root = Path(__file__).resolve().parent
samples = defaultdict(list)
columns = ["example", "run", "measurement", "value", "unit"]
with (root.parent / "samples.csv").open("w", newline="") as out:
    writer = csv.writer(out)
    writer.writerow(columns)
    for example in ["mortgage", "schedule", "live"]:
        for log in sorted(root.glob(f"{example}-[1-5].log")):
            run = int(log.stem.split("-")[-1])
            body = log.read_text()
            if example == "mortgage":
                metric = re.search(
                    r"calculate_payment median ([\d.]+) ms\s+min ([\d.]+) ms"
                    r" \| forecast ([\d.]+) ms \| accrual eval ([\d.]+) ns"
                    r" \| prepare ([\d.]+) ms \| payment=([\d.]+) forecasts=(\d+)", body
                )
                assert metric is not None
                labels = [("solve process median", "ms"), ("solve process min", "ms"),
                          ("forecast process median", "ms"), ("accrual expression mean", "ns"),
                          ("prepare once", "ms"), ("payment", "amount"), ("forecasts", "count")]
                rows = [(name, value, unit) for (name, unit), value in zip(labels, metric.groups())]
            else:
                rows = re.findall(r"^\| ([^|]+?) \| (-?[\d.]+) (µs|ns|s) \|", body, re.M)
            assert rows
            for label, value, unit in rows:
                writer.writerow([example, run, label, value, unit])
                samples[example, label, unit].append(float(value))
assert len(samples) == 32, len(samples)
with (root / "summary.csv").open("w", newline="") as out:
    writer = csv.writer(out)
    writer.writerow(["example", "measurement", "unit", "runs", "median", "min", "max"])
    for (example, label, unit), values in samples.items():
        assert len(values) == 5
        writer.writerow([example, label, unit, len(values), median(values), min(values), max(values)])
