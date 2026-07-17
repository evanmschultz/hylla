"""xfile py fixture: plain, aliased, star(glob), and submodule imports plus a
local shadow of the star-imported `helper`."""
from .api import widget
from .core import helper as h
from .api import *
from . import core


def f():
    helper = 3  # shadows the star-imported `helper` at this site
    return helper + h() + widget() + core.helper()
