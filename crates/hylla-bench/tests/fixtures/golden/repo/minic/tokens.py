"""Token kinds and the reserved words of the language."""

from dataclasses import dataclass
from enum import Enum, auto


class TokenKind(Enum):
    NUMBER = auto()
    IDENT = auto()
    KEYWORD = auto()
    OPERATOR = auto()
    LPAREN = auto()
    RPAREN = auto()
    COMMA = auto()
    EOF = auto()


KEYWORDS = frozenset({"let", "in", "fn", "if", "then", "else", "true", "false"})


@dataclass(frozen=True)
class Token:
    """One lexeme with its kind and where it starts in the source."""

    kind: TokenKind
    text: str
    line: int
    column: int


def is_keyword(word: str) -> bool:
    """True when `word` is reserved and cannot name a variable."""
    return word in KEYWORDS
