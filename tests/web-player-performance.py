"""Benchmark the web player's queue import and interaction hot paths.

Run with the project-local environment:
  artifacts/benchmark-venv/Scripts/python tests/web-player-performance.py \
    --approach baseline --app-js artifacts/web-player-baseline/app.js

Each measured run uses a fresh browser context. One small warm-up is discarded.
"""
from __future__ import annotations

import argparse
import asyncio
import io
import json
import math
from pathlib import Path
import shutil
import statistics
import tempfile
import wave

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
CHROME = Path(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
ARTIFACTS = ROOT / "artifacts"
ARTIFACTS.mkdir(exist_ok=True)
SUMMARY_FIELDS = [
    "import_ms", "search_ms", "playback_ui_ms", "script_ms", "layout_ms",
    "recalc_style_ms", "task_ms", "retained_heap_mb", "dom_nodes",
    "js_listeners", "queue_rows_added", "queue_mutations",
]


def wav_bytes(seconds: float = 0.2) -> bytes:
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(8000)
        output.writeframes(b"\x00\x00" * int(8000 * seconds))
    return buffer.getvalue()


def cdp_metrics(session) -> dict[str, float]:
    response = session.send("Performance.getMetrics")
    return {item["name"]: item["value"] for item in response["metrics"]}


def run_once(browser, app_dir: Path, tracks: int, secondary_repetitions: int) -> dict:
    context = browser.new_context(viewport={"width": 1440, "height": 900})
    page = context.new_page()
    errors: list[str] = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto((app_dir / "index.html").as_uri())
    page.wait_for_load_state("load")
    session = context.new_cdp_session(page)
    session.send("Performance.enable")
    page.evaluate(
        """
        () => {
          window.__queueMetrics = { mutations: 0, rowsAdded: 0, rowsRemoved: 0 };
          const target = document.querySelector('#track-list');
          window.__queueObserver = new MutationObserver((records) => {
            for (const record of records) {
              window.__queueMetrics.mutations += 1;
              for (const node of record.addedNodes) {
                if (node.nodeType === 1 && node.matches('.track-item')) {
                  window.__queueMetrics.rowsAdded += 1;
                }
              }
              for (const node of record.removedNodes) {
                if (node.nodeType === 1 && node.matches('.track-item')) {
                  window.__queueMetrics.rowsRemoved += 1;
                }
              }
            }
          });
          window.__queueObserver.observe(target, { childList: true });
        }
        """
    )

    payloads = [
        {
            "name": f"Song {index:04d} (Benchmark Artist).wav",
            "mimeType": "audio/wav",
            "buffer": wav_bytes(),
        }
        for index in range(tracks)
    ]
    before = cdp_metrics(session)
    page.evaluate("window.__benchmarkStart = performance.now()")
    page.locator("#file-input").set_input_files(payloads)
    if page.locator("#metadata-dialog").count():
        page.locator("#metadata-dialog").wait_for(state="visible")
        page.locator("#metadata-confirm").click()
    page.wait_for_function(
        """
        (expected) => {
          const durations = Array.from(document.querySelectorAll('.track-duration'));
          return durations.length === expected &&
            durations.every((element) => element.textContent !== '--:--');
        }
        """,
        arg=tracks,
        timeout=120_000,
    )
    import_ms = page.evaluate("performance.now() - window.__benchmarkStart")
    after = cdp_metrics(session)
    queue_metrics = page.evaluate("window.__queueMetrics")
    assert page.locator(".track-item").count() == tracks

    interaction_script = """
        async ({ selector, eventName, query, repetitions }) => {
          const samples = [];
          for (let index = 0; index < repetitions; index += 1) {
            const element = document.querySelector(selector);
            const start = performance.now();
            if (eventName === 'input') {
              element.value = index % 2 === 0 ? query : '';
              element.dispatchEvent(new Event('input', { bubbles: true }));
            } else {
              element.click();
            }
            await new Promise((resolve) => requestAnimationFrame(resolve));
            samples.push(performance.now() - start);
          }
          return samples;
        }
    """
    search_samples = page.evaluate(
        interaction_script,
        {
            "selector": "#search-input", "eventName": "input",
            "query": "Song 15", "repetitions": secondary_repetitions,
        },
    )
    playback_samples = page.evaluate(
        interaction_script,
        {
            "selector": "#shuffle", "eventName": "click",
            "query": "", "repetitions": secondary_repetitions,
        },
    )
    assert page.locator(".track-item").count() == tracks

    session.send("HeapProfiler.collectGarbage")
    retained = cdp_metrics(session)
    dom = session.send("Memory.getDOMCounters")
    context.close()
    if errors:
        raise AssertionError("JavaScript errors: " + "; ".join(errors))

    return {
        "import_ms": import_ms,
        "search_ms": statistics.median(search_samples),
        "playback_ui_ms": statistics.median(playback_samples),
        "script_ms": (after.get("ScriptDuration", 0) - before.get("ScriptDuration", 0)) * 1000,
        "layout_ms": (after.get("LayoutDuration", 0) - before.get("LayoutDuration", 0)) * 1000,
        "recalc_style_ms": (after.get("RecalcStyleDuration", 0) - before.get("RecalcStyleDuration", 0)) * 1000,
        "task_ms": (after.get("TaskDuration", 0) - before.get("TaskDuration", 0)) * 1000,
        "retained_heap_mb": retained.get("JSHeapUsedSize", math.nan) / 1024 / 1024,
        "dom_nodes": float(dom["nodes"]),
        "js_listeners": float(dom["jsEventListeners"]),
        "queue_rows_added": float(queue_metrics["rowsAdded"]),
        "queue_mutations": float(queue_metrics["mutations"]),
    }


async def record_summary(args, summary: dict) -> None:
    import qualia

    table = qualia.table(args.table, title="Web player performance by approach")
    record = {field: float(summary[field]) for field in SUMMARY_FIELDS}
    record.update({
        "approach": args.approach,
        "layer": args.layer,
        "track_count": args.tracks,
        "repetitions": args.repeats,
    })
    receipt = await table.write([record], row_ids=[args.row_id])
    if args.task_id:
        for name in ("import_ms", "search_ms", "playback_ui_ms"):
            await table.bind_output(args.task_id, name, row_ids=[args.row_id], columns=[name])
    print("QUALIA_RECEIPT", json.dumps(receipt, ensure_ascii=False))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--approach", required=True)
    parser.add_argument("--app-js", type=Path, default=ROOT / "dist" / "app.js")
    parser.add_argument("--tracks", type=int, default=300)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--interaction-repeats", type=int, default=12)
    parser.add_argument("--layer", type=int, default=0)
    parser.add_argument("--row-id")
    parser.add_argument("--task-id")
    parser.add_argument("--table", default="slmr-web-player-optimization")
    parser.add_argument("--skip-evidence", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not CHROME.is_file():
        raise FileNotFoundError(f"Chrome not found: {CHROME}")
    app_js = args.app_js.resolve()
    output = args.output or ARTIFACTS / f"web-player-performance-{args.approach}-{args.tracks}.json"

    with tempfile.TemporaryDirectory(prefix="slmr-benchmark-", dir=ARTIFACTS) as temporary:
        app_dir = Path(temporary) / "dist"
        shutil.copytree(
            ROOT / "dist", app_dir,
            ignore=shutil.ignore_patterns("music", "synced", "*.exe"),
        )
        shutil.copy2(app_js, app_dir / "app.js")
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(
                executable_path=str(CHROME), headless=True,
                args=["--disable-background-timer-throttling", "--disable-renderer-backgrounding"],
            )
            run_once(browser, app_dir, min(20, args.tracks), 2)
            runs = [run_once(browser, app_dir, args.tracks, args.interaction_repeats) for _ in range(args.repeats)]
            browser.close()

    summary = {field: statistics.median(run[field] for run in runs) for field in SUMMARY_FIELDS}
    summary.update({
        "approach": args.approach,
        "track_count": args.tracks,
        "repetitions": args.repeats,
        "interaction_repetitions": args.interaction_repeats,
        "import_min_ms": min(run["import_ms"] for run in runs),
        "import_max_ms": max(run["import_ms"] for run in runs),
        "protocol": "warm browser, fresh context, discarded warm-up, headless Chrome",
    })
    output.write_text(json.dumps({"summary": summary, "runs": runs}, indent=2), encoding="utf-8")
    print("SUMMARY", json.dumps(summary, ensure_ascii=False))
    print("OUTPUT", output)
    if not args.skip_evidence:
        if not args.row_id:
            parser.error("--row-id is required unless --skip-evidence is used")
        asyncio.run(record_summary(args, summary))


if __name__ == "__main__":
    main()
