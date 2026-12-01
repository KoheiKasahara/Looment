"""Render the three Windows jobs in the required check's Actions summary."""

from datetime import datetime
import json
import os
from pathlib import Path
import sys


SUITES = {"desktop": "デスクトップアプリ（WPF）", "rust": "Rust テスト・ビルド", "host": "ホスト・ワーカー結合"}
STATUS = {"success": "✅ 成功", "failure": "❌ 失敗", "cancelled": "キャンセル",
          "timed_out": "タイムアウト", "skipped": "スキップ"}


def render(pages, details, overall):
    jobs = {}
    for page in pages:
        for job in page["jobs"]:
            name = job["name"]
            if name not in jobs or job["id"] > jobs[name]["id"]:
                jobs[name] = job
    rows = []
    passed = 0
    problems = []
    for suite, label in SUITES.items():
        job = jobs.get(f"Windows / {suite}", {})
        conclusion = job.get("conclusion")
        passed += conclusion == "success"
        duration = "—"
        if job.get("started_at") and job.get("completed_at"):
            seconds = (datetime.fromisoformat(job["completed_at"]) - datetime.fromisoformat(job["started_at"])).total_seconds()
            minutes, seconds = divmod(max(0, int(seconds)), 60)
            duration = f"{minutes}分{seconds:02}秒"
        detail = details.get(suite) or ""
        if conclusion and conclusion != "success":
            problems.append(label)
            steps = [s["name"] for s in job["steps"] if s["conclusion"] in ("failure", "timed_out", "cancelled")]
            if steps and "失敗工程" not in detail:
                detail = " / ".join([*steps, detail]).rstrip(" /")
        elif conclusion == "success" and suite == "host" and not detail:
            detail = "合成素材でホストとワーカーの連携を確認"
        if job:
            label = f"[{label}]({job['html_url']})"
        rows.append(f"| {label} | {STATUS.get(conclusion, '情報なし')} | {detail or '—'} | {duration} |")
    complete = all(f"Windows / {suite}" in jobs for suite in SUITES)
    headline = STATUS.get(overall, "未完了")
    if complete:
        headline += f"（{passed}/3 系統成功）"
    if problems:
        headline += " ｜ " + "、".join(problems)
    return "\n".join([f"## Windows CI {headline}", "", "| 検査・ログ | 結果 | 内訳 | 所要時間 |",
                      "| --- | --- | --- | ---: |", *rows])


if __name__ == "__main__":
    try:
        pages = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        pages = []
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf-8") as summary:
        print(render(pages, json.loads(os.environ["DETAILS"]), os.environ["SUITES"]), file=summary)
