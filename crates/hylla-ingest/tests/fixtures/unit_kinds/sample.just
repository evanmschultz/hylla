# Declaration constructs a justfile can carry.
set shell := ["sh", "-c"]

export TOKEN := "abc"
version := "1.0"

alias b := build

import? 'optional.just'

mod? tools

# Build the sample.
build:
    echo building {{version}}

test: build
    echo testing
