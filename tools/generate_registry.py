#!/usr/bin/env python3
"""Generate the Project Blender-Rust migration registry from upstream trees.

Fetches the recursive git trees of blender/blender and python/cpython
(main) from the GitHub API and derives:

  migration-registry/inventory.json  -- measured upstream scope
  migration-registry/teams.json      -- exactly 100 teams, each owning
                                        concrete upstream directories

Honesty contract: teams.json is a *work partition*, not a roster of
running agents. Every team records `agents_running_now` (0 unless a
real, tested Rust deliverable exists) and `target_staffing` (the
1 leader + 10 specialists the mission asks for, to be filled by
whatever executor capacity actually exists).

Usage:  python3 tools/generate_registry.py
Requires network access to api.github.com only.
"""
import collections
import datetime
import json
import pathlib
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "migration-registry"
NATIVE_EXTS = {"c", "cc", "cpp", "cxx", "h", "hh", "hpp", "cu", "m", "mm", "metal", "glsl", "osl"}


def fetch_json(url):
    req = urllib.request.Request(
        url, headers={"User-Agent": "blender-rust-registry", "Accept": "application/vnd.github+json"}
    )
    with urllib.request.urlopen(req, timeout=120) as fh:
        return json.load(fh)


def head_sha(repo):
    return fetch_json(f"https://api.github.com/repos/{repo}/commits/main")["sha"]


def tree_paths(repo, sha):
    data = fetch_json(f"https://api.github.com/repos/{repo}/git/trees/{sha}?recursive=1")
    if data.get("truncated"):
        raise SystemExit(f"GitHub tree for {repo} was truncated; counts would be wrong. Aborting.")
    return [t["path"] for t in data["tree"] if t["type"] == "blob"]


def ext_of(path):
    name = path.rsplit("/", 1)[-1]
    return name.rsplit(".", 1)[-1].lower() if "." in name else "(none)"


def summarize(paths):
    by_ext = collections.Counter(ext_of(p) for p in paths)
    by_top = collections.Counter(p.split("/")[0] for p in paths)
    native = sum(1 for p in paths if ext_of(p) in NATIVE_EXTS)
    return {
        "total_files": len(paths),
        "native_source_files": native,
        "by_extension_top30": dict(by_ext.most_common(30)),
        "by_top_level": dict(by_top.most_common()),
    }


# --- Team derivation -------------------------------------------------------
# Ordered (division, keywords) rules; first match wins.
DIVISIONS = [
    ("Core Architecture & Memory", ["blenlib", "guardedalloc", "memutil", "clog", "libc_compat", "utfconv", "profile", "uriconvert", "wayland", "dbus", "rangetree"]),
    ("Geometry & Mesh Systems", ["bmesh", "geometry", "modifiers", "dualcon", "mikktspace", "quadriflow", "slim", "meshoptimizer", "draco", "curve_fit"]),
    ("DNA, RNA & Dependency Graph", ["makesdna", "makesrna", "depsgraph", "functions", "asset_system"]),
    ("Rendering: Cycles & Core Render", ["cycles", "render", "compositor", "openexr"]),
    ("GPU, Draw & Windowing", ["gpu", "draw", "ghost", "windowmanager", "volk", "vulkan_memory_allocator", "glew-es", "cuew", "hipew", "renderdoc", "tracy"]),
    ("Animation, Rigging & Simulation", ["animrig", "ikplugin", "iksolver", "itasc", "simulation", "rigidbody", "bullet2", "mantaflow", "sequencer", "eigen"]),
    ("Nodes, Python & Scripting", ["nodes", "python", "scripts", "shader_fx", "bpy"]),
    ("IO, Formats & Media", ["io/", "imbuf", "audaspace", "blendloader", "blendthumb", "blentranslation", "ufbx", "tinygltf", "ktx", "sky", "opensubdiv", "openvdb", "libmv", "freestyle", "json", "toml11"]),
    ("Build, Test & Third-Party", ["build_files", "tests", "extern/", "gtest", "gmock", "fast_float", "xxhash", "wcwidth", "md4c"]),
    ("Editors & Application", []),  # fallback
]


def division_for(path):
    for name, keys in DIVISIONS:
        if any(k in path for k in keys):
            return name
    return "Editors & Application"


def initial_units(paths):
    """path-prefix -> [file paths] for depth-2/3 work units."""
    units = {}

    def add(prefix, depth):
        for p in paths:
            if p.startswith(prefix):
                parts = p.split("/")
                if len(parts) > depth:
                    key = "/".join(parts[:depth])
                    units.setdefault(key, []).append(p)

    add("source/blender/", 3)
    add("intern/", 2)
    add("extern/", 2)
    for extra in ("source/creator", "scripts/modules", "scripts/startup", "build_files"):
        if any(p.startswith(extra + "/") for p in paths):
            units.setdefault(extra, [p for p in paths if p.startswith(extra + "/")])
    units.setdefault("tests", [p for p in paths if p.startswith("tests/")])
    return units


def split_largest(units, all_paths):
    """Split the largest unit that has subdirectories at its next depth."""
    candidates = []
    for name, files in units.items():
        depth = name.count("/") + 1
        children = collections.defaultdict(list)
        for p in files:
            parts = p.split("/")
            if len(parts) > depth + 1:
                children["/".join(parts[: depth + 1])].append(p)
        if len(children) >= 2:
            candidates.append((len(files), name, children))
    if not candidates:
        return False
    candidates.sort(reverse=True)
    _, name, children = candidates[0]
    rest = [p for p in units.pop(name) if "/".join(p.split("/")[: name.count("/") + 2]) not in children]
    for child, files in sorted(children.items()):
        units[child] = files
    if rest:
        units[name] = rest
    return True


def build_teams(paths):
    units = initial_units(paths)
    while len(units) < 100:
        if not split_largest(units, paths):
            break
    while len(units) > 100:
        # Merge the two smallest units (keeps owned_paths honest lists).
        (n1, f1), (n2, f2) = sorted(units.items(), key=lambda kv: len(kv[1]))[:2]
        del units[n1], units[n2]
        units[n1 + " + " + n2] = f1 + f2
    assert len(units) == 100, f"expected exactly 100 teams, got {len(units)}"

    teams = []
    for idx, (name, files) in enumerate(sorted(units.items()), start=1):
        native = sum(1 for p in files if ext_of(p) in NATIVE_EXTS)
        owned = sorted({p.rsplit("/", 1)[0] if "/" in p else p for p in files})
        # Deliverable-aware status: only teams with a real, tested Rust
        # crate in this repo may claim anything but not_started.
        if name == "source/blender/blenlib" or name.startswith("source/blender/blenlib/"):
            status, deliverables = "in_progress", ["crates/blender-math"]
        elif name == "source/blender/blenkernel" or name.startswith("source/blender/blenkernel"):
            status, deliverables = "partial", [
                "crates/blender-version (BKE_blender_version.h + blender.cc version-string fns only)"
            ]
        else:
            status, deliverables = "not_started", []
        teams.append(
            {
                "id": f"T{idx:03d}",
                "division": division_for(name),
                "owned_unit": name,
                "owned_paths_sample": owned[:5],
                "total_files": len(files),
                "native_source_files": native,
                "status": status,
                "rust_deliverables": deliverables,
                "target_staffing": {"team_leader": 1, "specialist_agents": 10},
                "agents_running_now": 0,
            }
        )
    return teams


def main():
    blender_sha = head_sha("blender/blender")
    cpython_sha = head_sha("python/cpython")
    blender_paths = tree_paths("blender/blender", blender_sha)
    cpython_paths = tree_paths("python/cpython", cpython_sha)

    inventory = {
        "generated_at": datetime.date.today().isoformat(),
        "generator": "tools/generate_registry.py",
        "blender": {"repo": "blender/blender", "ref": "main", "commit": blender_sha, **summarize(blender_paths)},
        "cpython_reference_only": {
            "repo": "python/cpython",
            "ref": "main",
            "commit": cpython_sha,
            **summarize(cpython_paths),
            "note": "Engineering reference for Blender's embedded-Python surface. CPython itself is NOT in migration scope (see docs/ARCHITECTURE.md).",
        },
        "clone_note": (
            "Full clones were not vendored into this repo (Blender's tree is "
            f"{len(blender_paths)} files; CPython's is {len(cpython_paths)}). "
            "This registry is derived from the complete recursive GitHub trees; "
            "shallow/sparse local clones under upstream/ (gitignored) are the "
            "way to work on individual modules."
        ),
    }
    teams = {
        "generated_at": inventory["generated_at"],
        "upstream_blender_commit": blender_sha,
        "staffing_honesty": (
            "1 leader + 10 specialists per team is the TARGET organization from the "
            "mission. agents_running_now is 0 for every team: no agents are claimed "
            "to be running. Work is executed by available capacity (in the founding "
            "sandbox: 2 CPUs) and recorded here as it lands with tests."
        ),
        "team_count": 100,
        "teams": build_teams(blender_paths),
    }

    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "inventory.json").write_text(json.dumps(inventory, indent=2) + "\n")
    (OUT / "teams.json").write_text(json.dumps(teams, indent=2) + "\n")
    print(f"Blender {blender_sha[:12]}: {len(blender_paths)} files, "
          f"{inventory['blender']['native_source_files']} native-source")
    print(f"CPython {cpython_sha[:12]}: {len(cpython_paths)} files (reference only)")
    print(f"Wrote {OUT/'inventory.json'} and {OUT/'teams.json'} (100 teams)")


if __name__ == "__main__":
    main()
