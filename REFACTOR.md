# Refactor Plan Whatever

We need to refactor for maintainability, testability, and extensibility.

## Goals

Break up all the packages and code into good logical separate modules/binaries

## Reqs

We need a package management type system in the controllable in the cli and tui. The idea is that when installing with a package manager, such as brew, it sends a small-ish binary of just the most basic and necessary functionality.

- Hylla "package management" where the cli or tui can control which binaries are downloaded and used. This would need to auto update every binary picked by the user when the whole thing is updated using brew or whatever download system used so everything stays up to date. But users only download what they need and want!

> [!IMPORTANT] QUESTIONS:
>
> 1. Considering this is going to work as a Dev used development tool but also a remote db graph management system for our hylla db system that users will connect to to use as an external rag system, but we would likely need a cli type thing to manage that and build, extend, manage the db (right?), but we couldn't or wouldn't want a tui for that right? would a tui even if not used be bad in that system because it would be nice to not split the cli and tui binaries since the tui would need to ship with the cli.

### Most Basic Necessary Functionality in the Package Management Downloaded Binary

- SDK and MCP to connect to a remote server with OAuth and API Key, namely our Hylla remote server

#### What is not included in simple download

No graph construction or management:

- Local docker dgraph services
- Language support
- Graph management MCP

## Languages

This is meant to work with multiple languages, and even with a single language it will require other language support, for instance go would require json additionally. let me know what others we would need. Each language though should be its own binary. but the hylla internal package manager thing would need to package languages into groups, so if the user wants to add go support they would also be downloading the json, tmpl, and so on binaries with it. Language download would only be a thing and the tui would render differently based on this, if the user had first added the graph management hylla binary/system/app whatever we call it!
