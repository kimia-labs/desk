"""`python -I -m kimia_bt <run dir>`: writes result.json (exit 0) or error.json (exit 1).
With `liveFrom` in spec.json (paper/live) it writes signal.json instead of result.json."""

import json
import sys
import traceback
from pathlib import Path

MAX_TRACE_CHARS = 8_000


def main(argv: list[str]) -> int:
    run_dir = Path(argv[-1])
    try:
        from . import engine, rundir  # PyneCore import errors are reported like any other

        run = rundir.load(run_dir)
        if run.live_from is None:
            _write(run_dir / "result.json", engine.run(run))
        else:
            _write(run_dir / "signal.json", engine.signal(run))
    except Exception as e:  # noqa: BLE001 - every failure must reach the desk as error.json
        _write(run_dir / "error.json", describe(e, run_dir / "strategy.py"))
        return 1
    finally:
        _save_tables(run_dir)
    return 0


def _save_tables(run_dir: Path) -> None:
    """The strategy's tables, even from a failed run. A bad table must not hide the real outcome."""
    try:
        from . import kimia

        kimia.write_tables(run_dir)
    except Exception as e:  # noqa: BLE001
        print(f"tables not saved: {type(e).__name__}: {e}", file=sys.stderr)


def describe(e: BaseException, strategy: Path) -> dict:
    """Message, the strategy's own line when the error is in it, and the trace (`BtError`)."""
    return {
        "message": f"{type(e).__name__}: {e}",
        "line": _strategy_line(e, strategy),
        "trace": "".join(traceback.format_exception(e))[-MAX_TRACE_CHARS:],
    }


def _strategy_line(e: BaseException, strategy: Path) -> int | None:
    # PyneCore's import hook compiles the strategy (and only it) as "<unknown>"
    if isinstance(e, SyntaxError) and e.filename in (str(strategy), "<unknown>"):
        return e.lineno
    lines = [f.lineno for f in traceback.extract_tb(e.__traceback__)
             if Path(f.filename) == strategy]
    return lines[-1] if lines else None


def _write(path: Path, data: dict) -> None:
    """NaN/inf are refused: the desk's JSON parser would reject them anyway."""
    path.write_text(json.dumps(data, allow_nan=False))


if __name__ == "__main__":  # guard: PyneCore's request.security spawns worker processes
    sys.exit(main(sys.argv))
