"""minic: a small compiler for a toy expression language.

The package turns source text into bytecode for a stack virtual machine and can
run it. `compile_source` is the entry point most callers want.
"""

from .driver import compile_source, run_source

__all__ = ["compile_source", "run_source"]
