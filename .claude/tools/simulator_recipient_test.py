"""Expose recipient guard tests to the tool-suites discovery boundary."""
import runpy
from pathlib import Path


if __name__ == "__main__":
    suite = (Path(__file__).resolve().parents[2] / "app" / "tests" / "real-app"
             / "simulator-recipient_test.py")
    runpy.run_path(str(suite), run_name="__main__")
