#!/usr/bin/env python3
"""Run every parity harness against a new version, in its candidate worktree (docs/version-ports.md, "Run every
harness against the new version").

Used through `version_port.py harnesses NEW` after `regen NEW`:

1. Check that the candidate has a resource bundle for the new version;
2. tools/parity.py there: every harness, or the ones named;
3. each harness classified: pass, oracle (its Java oracle no longer compiles against NEW: javac names what
   changed), or fail; and, against a baseline run on the pinned version (a tools/parity.py state.json), whether it
   newly fails, so the known failures of main don't count.

The result goes to diff-OLD-NEW/harnesses.json, which `version_port.py report` reads.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess

try:
    from . import port_regen
except ImportError:
    import port_regen

def require_resources(root, version):
    bundle = root / "resources"
    legacy = root / ".local" / "horizon-client" / version
    if not (bundle / "horizon-resources.json").is_file():
        bundle = legacy
    manifest = bundle / "horizon-resources.json"
    try:
        minecraft = json.loads(manifest.read_text(encoding="utf-8"))["minecraft"]
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise SystemExit(f"Put the resource bundle for Minecraft {version} in {root / 'resources'}: {error}")
    if minecraft != version:
        raise SystemExit(f"{manifest} is for Minecraft {minecraft}, expected {version}")
    if bundle != legacy and legacy.resolve() != bundle.resolve():
        port_regen.link(bundle.resolve(), legacy)


def run_harnesses(root, names=None, timeout=None):
    """tools/parity.py in the candidate, every harness from scratch (or the ones named); its state.json."""
    command = [port_regen.python(), "tools/parity.py", *(names or ["--all"])]
    if timeout:
        command += ["--timeout", str(timeout)]
    env = dict(os.environ, PARITY_HOSTS="")
    log = root / ".local" / "port-regen" / "parity.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open("w") as stream:
        subprocess.run(command, cwd=root, stdout=stream, stderr=subprocess.STDOUT, env=env)
    return root / ".local" / "parity-runner" / "state.json"


def harness_logs(logs, harness):
    """A harness's logs: its own, and its shards' (NAME#N.log)."""
    return sorted([*logs.glob(f"{harness}.log"), *logs.glob(f"{harness}#*.log")])


def statuses(state):
    """{harness: "pass" | "fail"} from a tools/parity.py state; a harness fails if one of its shards does."""
    found = {}
    for name, record in state.get("harnesses", {}).items():
        harness = name.split("#")[0]
        found[harness] = "fail" if record.get("status") != "pass" or found.get(harness) == "fail" else "pass"
    return found


def classify(state, logs, baseline=None, names=None):
    """{harness: {status: pass | oracle | fail, baseline, new, compile_errors}} for the harnesses that ran.
    oracle: the run's log has javac errors (the oracle no longer compiles against the new version). new: it does
    not pass now and passed in the baseline (or there is no baseline)."""
    now = statuses(state)
    before = statuses(baseline) if baseline else {}
    result = {}
    for harness, status in sorted(now.items()):
        if names and harness not in names:
            continue
        entry = {"status": status, "baseline": before.get(harness)}
        if status != "pass":
            text = "".join(path.read_text(errors="replace")[-(1 << 20):] for path in harness_logs(logs, harness))
            errors = port_regen.compile_errors(text)
            if errors:
                entry["status"] = "oracle"
                entry["compile_errors"] = errors
        entry["new"] = entry["status"] != "pass" and entry["baseline"] != "fail"
        result[harness] = entry
    return result


def summary(results):
    counts = {"pass": 0, "oracle": 0, "fail": 0, "new": 0, "known": 0}
    for entry in results.values():
        counts[entry["status"]] += 1
        if entry["status"] != "pass":
            counts["new" if entry["new"] else "known"] += 1
    return counts


def harnesses(version, root, baseline=None, names=None, timeout=None, previous=None):
    """The whole stage: {candidate, commit, prepare, harnesses, summary}. previous: an earlier result to classify
    again (against another baseline) without preparing or running anything."""
    root = Path(root)
    if not (root / ".git").exists():
        raise SystemExit(f"No candidate at {root}; run version_port.py regen {version} first")
    pinned = json.loads((root / "research-lock.json").read_text())["minecraft"]["version"]
    if pinned != version:
        raise SystemExit(f"{root} pins {pinned}, not {version}")
    if previous:
        prepared, names = dict(previous["prepare"]), names or list(previous["harnesses"])
        state = json.loads((root / ".local" / "parity-runner" / "state.json").read_text())
    else:
        require_resources(root, version)
        prepared = {"status": "ok"}
        print("tools/parity.py " + (" ".join(names) if names else "--all"), flush=True)
        state = json.loads(run_harnesses(root, names, timeout).read_text())
    base = json.loads(Path(baseline).read_text()) if baseline else None
    results = classify(state, root / ".local" / "parity-runner" / "logs", base, names)
    return {"candidate": str(root), "commit": port_regen.git("rev-parse", "HEAD", cwd=root).strip(),
            "baseline": str(baseline) if baseline else None, "prepare": prepared, "harnesses": results,
            "summary": summary(results)}


def keep_logs(result, destination):
    """Copy the logs of the harnesses that don't pass beside harnesses.json (the candidate may be removed)."""
    logs = Path(result["candidate"]) / ".local" / "parity-runner" / "logs"
    destination.mkdir(parents=True, exist_ok=True)
    for harness, entry in result["harnesses"].items():
        if entry["status"] != "pass":
            for path in harness_logs(logs, harness):
                shutil.copyfile(path, destination / path.name)
