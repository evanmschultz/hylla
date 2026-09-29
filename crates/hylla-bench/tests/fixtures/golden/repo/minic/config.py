"""Compiler options and how they are read from command-line arguments."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Options:
    """What the driver does: optimisation level, VM call depth, cache size, output."""

    opt_level: int = 1
    max_call_depth: int = 256
    cache_capacity: int = 64
    dump_bytecode: bool = False


def from_args(argv: list[str]) -> tuple[Options, list[str]]:
    """Parses `-O<n>`, `--max-depth=<n>`, `--cache=<n>` and `--dump`; the rest are input paths."""
    options = Options()
    paths = []
    for arg in argv:
        if arg.startswith("-O"):
            options = Options(int(arg[2:]), options.max_call_depth, options.cache_capacity, options.dump_bytecode)
        elif arg.startswith("--max-depth="):
            options = Options(options.opt_level, int(arg.split("=", 1)[1]), options.cache_capacity, options.dump_bytecode)
        elif arg.startswith("--cache="):
            options = Options(options.opt_level, options.max_call_depth, int(arg.split("=", 1)[1]), options.dump_bytecode)
        elif arg == "--dump":
            options = Options(options.opt_level, options.max_call_depth, options.cache_capacity, True)
        else:
            paths.append(arg)
    return options, paths
