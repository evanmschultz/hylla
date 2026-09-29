"""The pipeline: lex, parse, check, optimize, generate, then optionally run."""

import sys

from .cache import CompileCache, source_key
from .codegen import Instr, generate
from .config import Options, from_args
from .errors import CompileError
from .lexer import tokenize
from .optimizer import optimize
from .parser import parse
from .typecheck import check
from .vm import execute

_CACHE: CompileCache | None = None


def _cache(options: Options) -> CompileCache:
    global _CACHE
    if _CACHE is None or _CACHE.capacity != options.cache_capacity:
        _CACHE = CompileCache(options.cache_capacity)
    return _CACHE


def compile_source(source: str, options: Options = Options()) -> dict[str, list[Instr]]:
    """Runs every compiler stage in order and returns the bytecode, reusing a cached result."""
    cache = _cache(options)
    key = source_key(source, options.opt_level)
    cached = cache.get(key)
    if cached is not None:
        return cached
    program = parse(tokenize(source))
    check(program)
    compiled = generate(optimize(program, options.opt_level))
    cache.put(key, compiled)
    return compiled


def run_source(source: str, options: Options = Options()) -> int:
    """Compiles `source` and executes it on the virtual machine."""
    return execute(compile_source(source, options), options.max_call_depth)


def main(argv: list[str]) -> int:
    """Command-line entry: compile and run each file, print its result or its errors."""
    options, paths = from_args(argv)
    status = 0
    for path in paths:
        with open(path, encoding="utf-8") as f:
            source = f.read()
        try:
            if options.dump_bytecode:
                for name, code in compile_source(source, options).items():
                    print(name, [f"{i.op} {i.arg}" for i in code])
            print(run_source(source, options))
        except CompileError as err:
            print(err, file=sys.stderr)
            status = 1
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
