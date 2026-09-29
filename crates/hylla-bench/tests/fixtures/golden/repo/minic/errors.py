"""Diagnostics: every problem the compiler finds, with its source position."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Diagnostic:
    """A message pinned to a line and column of the input."""

    message: str
    line: int
    column: int


class CompileError(Exception):
    """Raised when compilation cannot continue; carries every diagnostic so far."""

    def __init__(self, diagnostics: list[Diagnostic]) -> None:
        super().__init__(format_diagnostics(diagnostics))
        self.diagnostics = diagnostics


class LexError(CompileError):
    """A character sequence that forms no token."""


class ParseError(CompileError):
    """Tokens that do not fit the grammar."""


class TypeCheckError(CompileError):
    """A well-formed program whose operand types disagree."""


def format_diagnostics(diagnostics: list[Diagnostic]) -> str:
    """Renders diagnostics one per line as `line:column: message`, in source order."""
    ordered = sorted(diagnostics, key=lambda d: (d.line, d.column))
    return "\n".join(f"{d.line}:{d.column}: {d.message}" for d in ordered)


def fail(kind: type[CompileError], message: str, line: int, column: int) -> CompileError:
    """Builds an error of `kind` holding one diagnostic."""
    return kind([Diagnostic(message, line, column)])
