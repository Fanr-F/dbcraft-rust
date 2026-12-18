#!/usr/bin/env python3
"""Run the SQL completion test plan audit and write the report to prd/.

The script:
1. Extracts every regression test row (sections 1 and 2, rows with test IDs)
   from prd/SQL_COMPLETION_TEST_PLAN.md and evaluates it directly against the
   Rust completion engine through a temporary cargo example.
2. Runs the MySQL/MSSQL sweep test files with SQL_AUDIT_LOG enabled, both in
   normal mode and in --ignored mode, so every assertion inside the known-gap
   tests is recorded individually instead of stopping at the first failure.
3. Writes prd/SQL_COMPLETION_TEST_RESULT.md with implemented vs unimplemented
   features, including per-gap-ID status and the full failing assertion list.
"""

from __future__ import annotations

import datetime
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLAN = ROOT / "prd" / "SQL_COMPLETION_TEST_PLAN.md"
REPORT = ROOT / "prd" / "SQL_COMPLETION_TEST_RESULT.md"
MYSQL_TEST = ROOT / "crates" / "dbcraft-sql" / "tests" / "mysql_syntax_sweep.rs"
MSSQL_TEST = ROOT / "crates" / "dbcraft-sql" / "tests" / "mssql_syntax_sweep.rs"
TMP_EXAMPLE = ROOT / "crates" / "dbcraft-sql" / "examples" / "_plan_audit_tmp.rs"
EXAMPLES_DIR = TMP_EXAMPLE.parent


def parse_cells(line: str) -> list[str]:
    line = line.strip()
    if line.startswith("|"):
        line = line[1:]
    if line.endswith("|"):
        line = line[:-1]
    return [c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", line)]


def iter_tables(text: str):
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        if (
            lines[i].strip().startswith("|")
            and i + 1 < len(lines)
            and re.match(r"^\s*\|[\s:\-|]+\|\s*$", lines[i + 1])
        ):
            header = parse_cells(lines[i])
            j = i + 2
            rows = []
            while j < len(lines) and lines[j].strip().startswith("|"):
                rows.append(parse_cells(lines[j]))
                j += 1
            yield i + 1, header, rows
            i = j
        else:
            i += 1


def code_spans(cell: str) -> list[tuple[str, int]]:
    """Return (content, start_index) for markdown code spans, supporting ``...``."""
    spans: list[tuple[str, int]] = []
    i = 0
    while i < len(cell):
        if cell[i] == "`":
            j = i
            while j < len(cell) and cell[j] == "`":
                j += 1
            ticks = cell[i:j]
            k = cell.find(ticks, j)
            if k == -1:
                break
            spans.append((cell[j:k], i))
            i = k + len(ticks)
        else:
            i += 1
    return spans


def escape_field(s: str) -> str:
    return (
        s.replace("\\", "\\\\")
        .replace("\t", "\\t")
        .replace("\n", "\\n")
        .replace("\r", "\\r")
    )


def md_cell(s: str) -> str:
    return s.replace("|", "\\|").replace("\n", " ")


def md_code(s: str) -> str:
    s = s.replace("\n", " ")
    if "`" in s:
        return f"`` {s} ``"
    return f"`{s}`"


def extract_catalog(path: Path, next_marker: str) -> str:
    text = path.read_text(encoding="utf-8")
    start = text.index("fn catalog() -> Catalog {")
    nxt = text.index(next_marker, start)
    body = text[start:nxt].rstrip()
    body = body.split("\n", 1)[1].rstrip()
    if body.endswith("}"):
        body = body[:-1].rstrip()
    return body


def write_temp_example() -> None:
    mysql_cat = extract_catalog(MYSQL_TEST, "\nfn labels")
    mssql_cat = extract_catalog(MSSQL_TEST, "\nfn engine")
    rust = f'''use dbcraft_sql::{{
    Catalog, ColumnInfo, CompletionEngine, Dialect, EventInfo, IndexInfo, RoutineInfo,
    RoutineKind, TableInfo, TriggerInfo,
}};
use std::io::{{BufRead, Write}};

fn mysql_catalog() -> Catalog {{
{mysql_cat}
}}

fn mssql_catalog() -> Catalog {{
{mssql_cat}
}}

fn unescape(s: &str) -> String {{
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {{
        if c == '\\\\' {{
            match it.next() {{
                Some('n') => out.push('\\n'),
                Some('t') => out.push('\\t'),
                Some('r') => out.push('\\r'),
                Some('\\\\') => out.push('\\\\'),
                Some(other) => {{
                    out.push('\\\\');
                    out.push(other);
                }}
                None => out.push('\\\\'),
            }}
        }} else {{
            out.push(c);
        }}
    }}
    out
}}

fn main() {{
    let path = std::env::var("PLAN_AUDIT_CASES").expect("PLAN_AUDIT_CASES");
    let file = std::fs::File::open(path).expect("open cases");
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::BufReader::new(file).lines() {{
        let line = line.expect("read case");
        if line.is_empty() {{
            continue;
        }}
        let (dialect, raw) = line.split_once('\\t').expect("dialect tab sql");
        let sql = unescape(raw);
        let dialect = match dialect {{
            "mssql" => Dialect::MsSql,
            "mariadb" => Dialect::MariaDb,
            _ => Dialect::MySql,
        }};
        let mut engine = CompletionEngine::new(dialect);
        engine.set_catalog(if matches!(dialect, Dialect::MsSql) {{
            mssql_catalog()
        }} else {{
            mysql_catalog()
        }});
        let labels: Vec<String> = engine
            .complete(&sql, sql.len())
            .into_iter()
            .map(|item| item.label)
            .collect();
        writeln!(out, "{{}}", labels.join("\\u{{1f}}")).expect("write labels");
    }}
}}
'''
    EXAMPLES_DIR.mkdir(parents=True, exist_ok=True)
    TMP_EXAMPLE.write_text(rust, encoding="utf-8")


def run_plan_cases(rows: list[dict]) -> dict[str, list[str]]:
    """Run all distinct (dialect, sql) pairs through the temporary example."""
    unique: list[tuple[str, str]] = []
    index: dict[tuple[str, str], int] = {}
    for row in rows:
        for sql in row["inputs"]:
            key = (row["dialect"], sql)
            if key not in index:
                index[key] = len(unique)
                unique.append(key)

    with tempfile.NamedTemporaryFile("w", encoding="utf-8", delete=False, suffix=".tsv") as case_file:
        for dialect, sql in unique:
            case_file.write(f"{dialect}\t{escape_field(sql)}\n")
        case_path = case_file.name

    write_temp_example()
    try:
        env = os.environ.copy()
        env["PLAN_AUDIT_CASES"] = case_path
        proc = subprocess.run(
            ["cargo", "run", "-q", "-p", "dbcraft-sql", "--example", "_plan_audit_tmp"],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if proc.returncode != 0:
            raise RuntimeError(f"plan audit example failed:\n{proc.stderr}\n{proc.stdout}")
        lines = proc.stdout.split("\n")
        if lines and lines[-1] == "":
            lines = lines[:-1]
        if len(lines) != len(unique):
            raise RuntimeError(
                f"expected {len(unique)} label lines, got {len(lines)}; stderr={proc.stderr[:1000]}"
            )
        labels_by_key = {
            unique[i]: (lines[i].split("\x1f") if lines[i] else [])
            for i in range(len(unique))
        }
        return labels_by_key
    finally:
        try:
            TMP_EXAMPLE.unlink()
        except FileNotFoundError:
            pass
        try:
            if not any(EXAMPLES_DIR.iterdir()):
                EXAMPLES_DIR.rmdir()
        except OSError:
            pass
        try:
            Path(case_path).unlink()
        except OSError:
            pass


def parse_regression_rows(text: str) -> tuple[list[dict], list[str]]:
    rows: list[dict] = []
    issues: list[str] = []
    for start_line, header, trows in iter_tables(text):
        if (
            len(header) == 4
            and header[0] == "ID"
            and "语法位置" in header[1]
            and header[3] == "期望"
        ):
            for cells in trows:
                if len(cells) != 4:
                    issues.append(f"line {start_line}: unexpected column count {cells}")
                    continue
                tid, pos, input_cell, expect_cell = cells
                inputs = [c for c, _ in code_spans(input_cell)]
                if not inputs:
                    inputs = [input_cell.strip()]
                spans = code_spans(expect_cell)
                has: list[str] = []
                absent: list[str] = []
                for content, at in spans:
                    prefix = expect_cell[:at]
                    ctx = prefix[-12:]
                    after = expect_cell[at + len(content) + 2 :]
                    # MY-Q08 wording: "不含 `OR` 作为唯一连接词（至少有 `AND`）"
                    # describes that OR is not the sole connector; it does not
                    # require OR to be absent from the candidate list.
                    if "不含" in ctx and not after.startswith(" 作为"):
                        if content not in absent:
                            absent.append(content)
                    else:
                        if content not in has:
                            has.append(content)
                known_gap = "已知缺口" in expect_cell
                is_empty = bool(re.search(r"(?<!不)为空", expect_cell))
                not_empty = "不为空" in expect_cell
                rows.append(
                    {
                        "id": tid,
                        "position": pos,
                        "input_cell": input_cell,
                        "expect_cell": expect_cell,
                        "inputs": inputs,
                        "dialect": "mysql" if tid.startswith("MY-") else "mssql",
                        "has": has,
                        "absent": absent,
                        "empty": is_empty,
                        "not_empty": not_empty,
                        "known_gap": known_gap,
                    }
                )
    return rows, issues


def eval_regression(row: dict, labels_by_key: dict[tuple[str, str], list[str]]) -> dict:
    if row["known_gap"]:
        return {"status": "KNOWN_GAP", "passed": False, "detail": "计划标注为已知缺口"}
    failures: list[str] = []
    actual_head: list[str] = []
    for sql in row["inputs"]:
        labels = labels_by_key.get((row["dialect"], sql), [])
        if not actual_head:
            actual_head = labels[:15]
        if row["has"]:
            missing = [t for t in row["has"] if t not in labels]
            if missing:
                failures.append(f"{sql!r} missing {missing}")
        if row["absent"]:
            present = [t for t in row["absent"] if t in labels]
            if present:
                failures.append(f"{sql!r} should not include {present}")
        if row["empty"] and labels:
            failures.append(f"{sql!r} expected empty, got {len(labels)} items: {labels[:8]}")
        if row["not_empty"] and not labels:
            failures.append(f"{sql!r} expected non-empty")
    return {
        "status": "PASS" if not failures else "FAIL",
        "passed": not failures,
        "detail": "; ".join(failures) if failures else "ok",
        "actual_head": actual_head,
    }


def run_sweep_audit() -> dict:
    logs: dict[str, Path] = {}
    results: dict[str, dict] = {}
    with tempfile.TemporaryDirectory(prefix="sql_audit_") as td:
        td_path = Path(td)
        for suite, test_file in [
            ("mysql", "mysql_syntax_sweep"),
            ("mssql", "mssql_syntax_sweep"),
        ]:
            for mode, extra in [("normal", []), ("ignored", ["--", "--ignored"])]:
                log_path = td_path / f"{suite}_{mode}.jsonl"
                env = os.environ.copy()
                env["SQL_AUDIT_LOG"] = str(log_path)
                proc = subprocess.run(
                    ["cargo", "test", "-q", "-p", "dbcraft-sql", "--test", test_file, *extra],
                    cwd=ROOT,
                    env=env,
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                )
                records = []
                if log_path.exists():
                    for line in log_path.read_text(encoding="utf-8").splitlines():
                        line = line.strip()
                        if not line:
                            continue
                        try:
                            records.append(json.loads(line))
                        except json.JSONDecodeError:
                            pass
                results[f"{suite}_{mode}"] = {
                    "returncode": proc.returncode,
                    "records": records,
                    "stdout_tail": proc.stdout[-2000:],
                    "stderr_tail": proc.stderr[-2000:],
                }
    return results


def parse_gap_rows(text: str) -> list[dict]:
    rows: list[dict] = []
    for start_line, header, trows in iter_tables(text):
        if (
            len(header) >= 4
            and header[0] == "ID"
            and "当前表现" in " ".join(header)
            and not (len(header) == 4 and "语法位置" in header[1])
        ):
            for cells in trows:
                if len(cells) < 4:
                    continue
                tid, input_cell, expected_cell, current_cell = cells[:4]
                spans = [c for c, _ in code_spans(input_cell)]
                rows.append(
                    {
                        "id": tid,
                        "line": start_line,
                        "inputs": spans,
                        "input_cell": input_cell,
                        "expected": expected_cell,
                        "current": current_cell,
                    }
                )
    return rows


def match_gap_records(inputs: list[str], records: list[dict]) -> list[dict]:
    matched: list[dict] = []
    seen = set()
    for span in inputs:
        hit: list[dict] = []
        for rec in records:
            if rec.get("sql") == span:
                hit.append(rec)
        if not hit and span.startswith("..."):
            suffix = span[3:].strip()
            for rec in records:
                sql = rec.get("sql", "")
                if sql.strip().endswith(suffix):
                    hit.append(rec)
        for rec in hit:
            key = (
                rec.get("test"),
                rec.get("kind"),
                rec.get("sql"),
                rec.get("expected"),
            )
            if key not in seen:
                seen.add(key)
                matched.append(rec)
    return matched


def build_report(reg_rows: list[dict], labels_by_key: dict, reg_issues: list[str], audit: dict, gap_rows: list[dict]) -> str:
    now = datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    out: list[str] = []
    out.append("# SQL 补全测试计划执行结果\n")
    out.append(f"- 生成时间：{now}")
    out.append(f"- 测试计划：`prd/{PLAN.name}`")
    out.append("- 生成脚本：`scripts/sql_completion_audit.py`")
    out.append("- 执行方式：逐条执行计划 §1/§2 回归用例 + 以 `SQL_AUDIT_LOG` 审计模式运行 MySQL/MSSQL sweep 测试（含 `--ignored` 缺口测试），逐断言记录通过/失败。\n")

    # Regression evaluation
    reg_results = []
    for row in reg_rows:
        res = eval_regression(row, labels_by_key)
        reg_results.append((row, res))
    reg_pass = sum(1 for _, r in reg_results if r["passed"])
    reg_fail = [x for x in reg_results if x[1]["status"] == "FAIL"]
    reg_known_gap = [x for x in reg_results if x[1]["status"] == "KNOWN_GAP"]

    # Audit stats
    def stats(records: list[dict]) -> tuple[int, int, int]:
        passed = sum(1 for r in records if r.get("passed"))
        return len(records), passed, len(records) - passed

    m_norm = audit["mysql_normal"]
    s_norm = audit["mssql_normal"]
    m_ign = audit["mysql_ignored"]
    s_ign = audit["mssql_ignored"]
    ign_records = m_ign["records"] + s_ign["records"]
    norm_records = m_norm["records"] + s_norm["records"]
    gap_records = [
        r for r in (ign_records + norm_records) if "gap" in r.get("test", "")
    ]
    ign_total, ign_pass, ign_fail = stats(gap_records)
    norm_total, norm_pass, norm_fail = stats(norm_records)

    out.append("## 1. 汇总\n")
    out.append("| 范围 | 用例/断言数 | 通过 | 失败 / 未实现 |")
    out.append("| --- | ---: | ---: | ---: |")
    out.append(
        f"| 计划 §1–§2 回归用例（按 ID 逐条执行，不含已知缺口行） | {len(reg_rows) - len(reg_known_gap)} | {reg_pass} | {len(reg_fail)} |"
    )
    out.append(
        f"| 计划标注为已知缺口的回归行（MS-A15/A16） | {len(reg_known_gap)} | 0 | {len(reg_known_gap)} |"
    )
    out.append(
        f"| sweep 非 ignore 测试断言（MySQL+MSSQL） | {norm_total} | {norm_pass} | {norm_fail} |"
    )
    out.append(
        f"| sweep 缺口测试断言（MySQL+MSSQL，含已移出 ignore 的用例） | {ign_total} | {ign_pass} | {ign_fail} |"
    )
    out.append("")
    if reg_issues:
        out.append("解析提示：")
        for issue in reg_issues:
            out.append(f"- {issue}")
        out.append("")
    out.append(
        f"> `sweep` 返回码：mysql normal={m_norm['returncode']}, ignored={m_ign['returncode']}；"
        f"mssql normal={s_norm['returncode']}, ignored={s_ign['returncode']}。"
    )
    if norm_fail or any(x["returncode"] != 0 for x in audit.values()):
        out.append("> 注意：非 ignore 测试或测试进程存在失败/非零返回码，详见文末诊断。\n")
    out.append("")

    out.append("## 2. §1–§2 回归用例结果\n")
    if not reg_fail:
        out.append("全部回归用例通过，未发现未实现项。\n")
    else:
        out.append(f"以下 {len(reg_fail)} 条回归用例未实现/未通过：\n")
        out.append("| ID | 输入 SQL | 期望 | 实际 |")
        out.append("| --- | --- | --- | --- |")
        for row, res in reg_fail:
            out.append(
                f"| {row['id']} | {md_code(' / '.join(row['inputs']))} | "
                f"{md_cell(row['expect_cell'])} | {md_cell(res['detail'])} |"
            )
        out.append("")

    # Unimplemented assertions from ignored tests
    failures = [r for r in gap_records if not r.get("passed")]
    passes = [r for r in gap_records if r.get("passed")]
    out.append("## 3. 未实现功能（已知缺口测试逐断言结果）\n")
    out.append(
        f"共有 **{len(failures)}** 条缺口断言失败（未实现），{len(passes)} 条缺口断言通过。"
    )
    out.append("")
    # Quick per-ID status lists (computed below in full detail too)
    _unimpl_ids: list[str] = []
    _pass_ids: list[str] = []
    _unmatched_ids: list[str] = []
    for _g in gap_rows:
        _matched = match_gap_records(_g["inputs"], gap_records)
        if any(not r.get("passed") for r in _matched):
            _unimpl_ids.append(_g["id"])
        elif _matched:
            _pass_ids.append(_g["id"])
        else:
            _unmatched_ids.append(_g["id"])
    out.append(f"- 未实现缺口 ID（{len(_unimpl_ids)} 个）：{', '.join(_unimpl_ids) if _unimpl_ids else '无'}")
    out.append(f"- 已实现并通过的缺口 ID：{', '.join(_pass_ids) if _pass_ids else '无'}")
    out.append(f"- 未匹配到断言的 ID：{', '.join(_unmatched_ids) if _unmatched_ids else '无'}")
    out.append("")

    # per test function stats
    by_test: dict[str, list[dict]] = {}
    for r in gap_records:
        by_test.setdefault(r.get("test", "?"), []).append(r)
    out.append("### 3.1 缺口测试函数汇总\n")
    out.append("| 测试函数 | 断言数 | 失败 | 通过 |")
    out.append("| --- | ---: | ---: | ---: |")
    for name in sorted(by_test):
        recs = by_test[name]
        fails = sum(1 for r in recs if not r.get("passed"))
        out.append(f"| `{name}` | {len(recs)} | {fails} | {len(recs) - fails} |")
    out.append("")

    # Gap ID mapping
    out.append("### 3.2 按计划缺口 ID 汇总（§3 / §6 / §7）\n")
    out.append("| ID | 输入 SQL | 状态 | 说明 |")
    out.append("| --- | --- | --- | --- |")
    unmatched_ids: list[str] = []
    passed_ids: list[str] = []
    for g in gap_rows:
        matched = match_gap_records(g["inputs"], gap_records)
        fail_recs = [r for r in matched if not r.get("passed")]
        if fail_recs:
            first = fail_recs[0]
            detail = (
                f"missing/present/actual: {first.get('detail', '')} "
                f"（断言: {first.get('kind')} {first.get('expected','')}）"
            )
            if len(fail_recs) > 1:
                detail += f"；共 {len(fail_recs)} 条失败断言"
            status = "未实现"
        elif matched:
            status = "已实现"
            detail = "缺口测试断言已通过（已移出 `#[ignore]`）"
            passed_ids.append(g["id"])
        else:
            status = "未匹配到断言"
            detail = "未在 ignore 测试日志中找到对应 SQL 的断言，需人工复核"
            unmatched_ids.append(g["id"])
        out.append(
            f"| {g['id']} | {md_code(' / '.join(g['inputs']) if g['inputs'] else g['input_cell'])} | "
            f"{status} | {md_cell(detail)} |"
        )
    out.append("")
    if passed_ids:
        out.append(f"- 缺口 ID 中已有断言通过：{', '.join(passed_ids)}")
    if unmatched_ids:
        out.append(f"- 未匹配到断言、需人工复核的 ID：{', '.join(unmatched_ids)}")
    out.append("")

    # Full failing assertion detail
    out.append("### 3.3 全部未实现断言明细（按测试函数）\n")
    for name in sorted(by_test):
        recs = [r for r in by_test[name] if not r.get("passed")]
        if not recs:
            continue
        out.append(f"#### `{name}`（{len(recs)} 条失败）\n")
        out.append("| 类型 | 方言 | 输入 SQL | 期望 | 实际/缺失 |")
        out.append("| --- | --- | --- | --- | --- |")
        for r in recs:
            dialect = r.get("dialect", "")
            sql = r.get("sql", "")
            kind = r.get("kind", "")
            expected = r.get("expected", "")
            detail = r.get("detail", "")
            out.append(
                f"| {kind} | {dialect} | {md_code(sql)} | "
                f"{md_code(expected)} | {md_cell(detail)} |"
            )
        out.append("")

    if passes:
        out.append("### 3.4 缺口测试中通过的断言（需复核）\n")
        out.append("| 测试函数 | 类型 | 输入 SQL | 期望 |")
        out.append("| --- | --- | --- | --- |")
        for r in passes:
            out.append(
                f"| `{r.get('test','')}` | {r.get('kind','')} | "
                f"{md_code(r.get('sql',''))} | {md_code(r.get('expected',''))} |"
            )
        out.append("")

    # normal mode failures if any
    if norm_fail:
        out.append("## 4. 非 ignore 测试失败断言\n")
        out.append("| 测试函数 | 类型 | 方言 | 输入 SQL | 期望 | 实际/缺失 |")
        out.append("| --- | --- | --- | --- | --- | --- |")
        for r in [x for x in norm_records if not x.get("passed")]:
            out.append(
                f"| `{r.get('test','')}` | {r.get('kind','')} | {r.get('dialect','')} | "
                f"{md_code(r.get('sql',''))} | {md_code(r.get('expected',''))} | {md_cell(r.get('detail',''))} |"
            )
        out.append("")

    # Diagnostics if cargo returned nonzero
    nonzero = {k: v for k, v in audit.items() if v["returncode"] != 0}
    if nonzero:
        out.append("## 5. 诊断信息\n")
        for k, v in nonzero.items():
            out.append(f"### {k} (exit {v['returncode']})\n")
            out.append("```text")
            out.append((v.get("stdout_tail", "") + "\n" + v.get("stderr_tail", "")).strip())
            out.append("```\n")

    out.append("## 6. 说明\n")
    out.append(
        "- §1–§2 回归用例是脚本按计划表格解析、直接调用补全引擎逐条验证的结果；输入中的 `\\n` 按字面反斜杠+n 保留，与计划/测试夹具一致。"
    )
    out.append(
        "- §3.2 的「未匹配到断言」不等于已实现，只表示该 ID 的输入是以省略号/多变体写法记录，未能在 ignore 测试日志中做精确匹配；对应行为请结合 §3.3 的失败断言列表与 §5.x / §6.x 的说明确认。"
    )
    out.append(
        "- §3.3 列出的失败断言即当前尚未实现的功能；`passed=false` 由测试断言的实际引擎输出产生。"
    )
    out.append("")
    return "\n".join(out)


def main() -> int:
    text = PLAN.read_text(encoding="utf-8")
    reg_rows, reg_issues = parse_regression_rows(text)
    gap_rows = parse_gap_rows(text)
    labels_by_key = run_plan_cases(reg_rows)
    audit = run_sweep_audit()
    report = build_report(reg_rows, labels_by_key, reg_issues, audit, gap_rows)
    REPORT.write_text(report, encoding="utf-8")
    print(f"wrote {REPORT}")
    # concise console summary
    reg_results = [eval_regression(row, labels_by_key) for row in reg_rows]
    print(
        "regression:",
        f"{sum(1 for r in reg_results if r['passed'])}/{len(reg_results)} passed",
        f"({sum(1 for r in reg_results if r['status']=='KNOWN_GAP')} known-gap rows)",
    )
    for k, v in audit.items():
        recs = v["records"]
        fails = sum(1 for r in recs if not r.get("passed"))
        print(f"audit {k}: exit={v['returncode']} assertions={len(recs)} failed={fails}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
