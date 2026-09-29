"""Scanning: source characters in, a flat list of tokens out."""

from .errors import LexError, fail
from .tokens import Token, TokenKind, is_keyword

OPERATORS = ("==", "<=", ">=", "+", "-", "*", "/", "<", ">", "=")
SINGLE = {"(": TokenKind.LPAREN, ")": TokenKind.RPAREN, ",": TokenKind.COMMA}


def tokenize(source: str) -> list[Token]:
    """Splits `source` into tokens, skipping blanks and `#` comments.

    The list always ends with an EOF token so the parser never runs off the end.
    """
    tokens: list[Token] = []
    line, column, i = 1, 1, 0
    while i < len(source):
        ch = source[i]
        if ch == "\n":
            line, column, i = line + 1, 1, i + 1
            continue
        if ch.isspace():
            column, i = column + 1, i + 1
            continue
        if ch == "#":
            while i < len(source) and source[i] != "\n":
                i += 1
            continue
        start = i
        if ch.isdigit():
            while i < len(source) and source[i].isdigit():
                i += 1
            tokens.append(Token(TokenKind.NUMBER, source[start:i], line, column))
        elif ch.isalpha() or ch == "_":
            while i < len(source) and (source[i].isalnum() or source[i] == "_"):
                i += 1
            word = source[start:i]
            kind = TokenKind.KEYWORD if is_keyword(word) else TokenKind.IDENT
            tokens.append(Token(kind, word, line, column))
        elif ch in SINGLE:
            i += 1
            tokens.append(Token(SINGLE[ch], ch, line, column))
        else:
            op = next((o for o in OPERATORS if source.startswith(o, i)), None)
            if op is None:
                raise fail(LexError, f"unexpected character {ch!r}", line, column)
            i += len(op)
            tokens.append(Token(TokenKind.OPERATOR, op, line, column))
        column += i - start
    tokens.append(Token(TokenKind.EOF, "", line, column))
    return tokens
