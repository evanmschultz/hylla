"""Rewrites that keep a program's meaning while making it smaller or faster."""

from .syntax import BinOp, Bool, Call, FuncDef, If, Let, Node, Num, Program


def fold_constants(node: Node) -> Node:
    """Evaluates arithmetic whose operands are both literal numbers at compile time."""
    if isinstance(node, BinOp):
        left, right = fold_constants(node.left), fold_constants(node.right)
        if isinstance(left, Num) and isinstance(right, Num):
            if node.op == "+":
                return Num(node.line, node.column, left.value + right.value)
            if node.op == "-":
                return Num(node.line, node.column, left.value - right.value)
            if node.op == "*":
                return Num(node.line, node.column, left.value * right.value)
            if node.op == "/" and right.value != 0:
                return Num(node.line, node.column, left.value // right.value)
        return BinOp(node.line, node.column, node.op, left, right)
    if isinstance(node, If):
        return If(node.line, node.column, fold_constants(node.cond),
                  fold_constants(node.then), fold_constants(node.otherwise))
    if isinstance(node, Let):
        return Let(node.line, node.column, node.name,
                   fold_constants(node.value), fold_constants(node.body))
    if isinstance(node, Call):
        return Call(node.line, node.column, node.callee, [fold_constants(a) for a in node.args])
    return node


def prune_branches(node: Node) -> Node:
    """Drops the arm of an `if` whose condition is a known literal: unreachable code."""
    if isinstance(node, If):
        cond = prune_branches(node.cond)
        if isinstance(cond, Bool):
            return prune_branches(node.then if cond.value else node.otherwise)
        return If(node.line, node.column, cond, prune_branches(node.then),
                  prune_branches(node.otherwise))
    if isinstance(node, Let):
        return Let(node.line, node.column, node.name,
                   prune_branches(node.value), prune_branches(node.body))
    return node


def optimize(program: Program, level: int) -> Program:
    """Level 0 leaves the tree alone; 1 folds constants; 2 also prunes dead branches."""
    if level <= 0:
        return program

    def run(node: Node) -> Node:
        node = fold_constants(node)
        return prune_branches(node) if level >= 2 else node

    functions = [FuncDef(f.line, f.column, f.name, f.params, run(f.body)) for f in program.functions]
    return Program(program.line, program.column, functions, run(program.main))
