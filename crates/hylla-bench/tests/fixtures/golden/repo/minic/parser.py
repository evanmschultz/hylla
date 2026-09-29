"""Recursive descent over the token list, with precedence climbing for operators."""

from .errors import ParseError, fail
from .syntax import BinOp, Bool, Call, FuncDef, If, Let, Node, Num, Program, Var
from .tokens import Token, TokenKind

PRECEDENCE = {"==": 1, "<": 2, ">": 2, "<=": 2, ">=": 2, "+": 3, "-": 3, "*": 4, "/": 4}


class Parser:
    def __init__(self, tokens: list[Token]) -> None:
        self.tokens = tokens
        self.pos = 0

    def peek(self) -> Token:
        return self.tokens[self.pos]

    def advance(self) -> Token:
        token = self.tokens[self.pos]
        self.pos += 1
        return token

    def expect(self, kind: TokenKind, text: str | None = None) -> Token:
        token = self.peek()
        if token.kind != kind or (text is not None and token.text != text):
            wanted = text or kind.name.lower()
            raise fail(ParseError, f"expected {wanted}, found {token.text!r}", token.line, token.column)
        return self.advance()

    def program(self) -> Program:
        first = self.peek()
        functions = []
        while self.peek().kind == TokenKind.KEYWORD and self.peek().text == "fn":
            functions.append(self.function())
        main = self.expression(0)
        self.expect(TokenKind.EOF)
        return Program(first.line, first.column, functions, main)

    def function(self) -> FuncDef:
        start = self.expect(TokenKind.KEYWORD, "fn")
        name = self.expect(TokenKind.IDENT).text
        self.expect(TokenKind.LPAREN)
        params = []
        while self.peek().kind != TokenKind.RPAREN:
            params.append(self.expect(TokenKind.IDENT).text)
            if self.peek().kind == TokenKind.COMMA:
                self.advance()
        self.expect(TokenKind.RPAREN)
        self.expect(TokenKind.OPERATOR, "=")
        return FuncDef(start.line, start.column, name, params, self.expression(0))

    def expression(self, min_precedence: int) -> Node:
        """Precedence climbing: binds tighter operators first, left to right."""
        left = self.atom()
        while True:
            token = self.peek()
            prec = PRECEDENCE.get(token.text) if token.kind == TokenKind.OPERATOR else None
            if prec is None or prec < min_precedence:
                return left
            self.advance()
            right = self.expression(prec + 1)
            left = BinOp(token.line, token.column, token.text, left, right)

    def atom(self) -> Node:
        token = self.advance()
        if token.kind == TokenKind.NUMBER:
            return Num(token.line, token.column, int(token.text))
        if token.kind == TokenKind.KEYWORD and token.text in ("true", "false"):
            return Bool(token.line, token.column, token.text == "true")
        if token.kind == TokenKind.KEYWORD and token.text == "let":
            name = self.expect(TokenKind.IDENT).text
            self.expect(TokenKind.OPERATOR, "=")
            value = self.expression(0)
            self.expect(TokenKind.KEYWORD, "in")
            return Let(token.line, token.column, name, value, self.expression(0))
        if token.kind == TokenKind.KEYWORD and token.text == "if":
            cond = self.expression(0)
            self.expect(TokenKind.KEYWORD, "then")
            then = self.expression(0)
            self.expect(TokenKind.KEYWORD, "else")
            return If(token.line, token.column, cond, then, self.expression(0))
        if token.kind == TokenKind.IDENT:
            if self.peek().kind == TokenKind.LPAREN:
                self.advance()
                args = []
                while self.peek().kind != TokenKind.RPAREN:
                    args.append(self.expression(0))
                    if self.peek().kind == TokenKind.COMMA:
                        self.advance()
                self.expect(TokenKind.RPAREN)
                return Call(token.line, token.column, token.text, args)
            return Var(token.line, token.column, token.text)
        if token.kind == TokenKind.LPAREN:
            inner = self.expression(0)
            self.expect(TokenKind.RPAREN)
            return inner
        raise fail(ParseError, f"unexpected {token.text!r}", token.line, token.column)


def parse(tokens: list[Token]) -> Program:
    """Builds the syntax tree for a whole program from its tokens."""
    return Parser(tokens).program()
