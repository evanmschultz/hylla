# Content Processing Strategies

## Overview

Different content types require fundamentally different processing approaches. Code has explicit dependencies that can be deterministically extracted. Documents have implicit relationships that must be inferred. This document defines our processing strategies for each content type.

## Content Types

1. Code (full codebases)
2. Docs (coding docs for a codebase)
3. Paper (arxiv research papers)

## Codebase Processing (Deterministic)

### Node Hierarchy

Code is organized in a hierarchical structure:

```
Project (root node)
├── Directory (organizational)
│   ├── Directory (nested)
│   │   └── Package (contains code)
│   │       ├── Block (function/type/const)
│   │       └── Block (method)
│   └── Package (directly here)
│       └── Block
└── Package (at root level)
    └── Block
```

### Node Types

> [!IMPORTANT] NEED:
>
> 1. `ProjectNode` does need more information. It needs "dependencies" getting information from the go.mod file, and all other important information from that! (go only for now, but architect things such that we can add other language support without major refactoring or duplication of logic!)
> 2. `PackageNode` needs dependencies as well, right? What other information should it hold? think!

```go
type NodeType string

const (
    ProjectNode   NodeType = "project"      // Root of repository
    DirectoryNode NodeType = "directory"    // Organizational, no code
    PackageNode   NodeType = "package"      // Contains actual code
    BlockNode     NodeType = "block"        // Function/type/method/const
)
```

### Node ID Structure

Every element has a unique, hierarchical ID based on its import path (NO file extensions):

```
{project-name}/{import/path}/{symbol-name}
```

Examples:

```
# Project
hyphae

# Directories (organizational)
hyphae/internal
hyphae/internal/repository

# Packages (contain code)
hyphae/internal/repository/dgraph
hyphae/internal/domain/types

# Blocks (functions/types)
hyphae/internal/repository/dgraph/CreateNode
hyphae/internal/domain/types/Node

# Methods (dot notation for scope)
hyphae/internal/domain/types/Node.Validate
hyphae/internal/repository/repo/Repository.CreateNode

# Standard library
golang/fmt/Printf
golang/context/Context.Done

# Third-party packages
github.com/dgraph-io/dgo/v24/NewClient
github.com/dgraph-io/dgo/v24/Dgraph.NewTxn
```

This guarantees uniqueness because:

-   Import paths are unique
-   Symbol names within a scope are unique (language enforced)
-   Matches how imports actually work in code
-   Enables direct cross-project references

### ID Generation Implementation

> [!IMPORTANT] QUESTIONS:
>
> 1. Is there an easier way using the lsp to generate the block id without needing so many args? I can see the isMethod bool not being enough to figure out when we need the dot separation.
> 2. How do we handle blocks that are connected but a cst might see as separate, say an enum definition in go, or just recognizing that a struct is acting like a class in go? think!
> 3. what do we do to make id's for packages and directories? this should be simpler, can't it be? packages and directories are just paths, project is just the root name (compared to the go.mod name!)

```go
func generateBlockID(projectName, filePath, symbolName string, isMethod bool, parentType string) string {
    // Remove file extension
    pathWithoutExt := strings.TrimSuffix(filePath, filepath.Ext(filePath))

    // Base path
    id := fmt.Sprintf("%s/%s", projectName, pathWithoutExt)

    // Add symbol with appropriate notation
    if isMethod && parentType != "" {
        // Method: use dot notation for scope
        id = fmt.Sprintf("%s/%s.%s", id, parentType, symbolName)
    } else {
        // Top-level symbol (function, type, const, var)
        id = fmt.Sprintf("%s/%s", id, symbolName)
    }

    return id
}

// Examples:
generateBlockID("hyphae", "internal/repo/nodes.go", "CreateNode", false, "")
// → "hyphae/internal/repo/nodes/CreateNode"

generateBlockID("hyphae", "internal/repo/repository.go", "Create", true, "Repository")
// → "hyphae/internal/repo/repository/Repository.Create"

generateBlockID("github.com/dgraph-io/dgo/v24", "client.go", "NewTxn", true, "Dgraph")
// → "github.com/dgraph-io/dgo/v24/client/Dgraph.NewTxn"
```

This ID structure enables direct import mapping:

```go
// In code:
import "github.com/dgraph-io/dgo/v24"
client := dgo.NewClient()

// Maps to ID:
"github.com/dgraph-io/dgo/v24/NewClient" // NOTE this example only works with packages, if v24 is the package than should it not be `.../v24.NewClient`? think about how things would be in the dgo module! we want to always match that!!!!
```

### Dependency Extraction (via TreeSitter)

> [!IMPORTANT] NEED:
>
> 1. A BlockType enum (go specific) {struct, interface, enum (however we figure that out)} (go ONLY!!!)
>    [!IMPORTANT] QUESTIONS:
> 1. How do we use treesitter and lsp's to determine standard-library vs third-party vs codebase dependencies? We want a "universal" solution, but just for go works if other languages would work different!
> 1. Do we need a "standalone" blocktype for things that don't fit in the other standard cst node types? Do we need an import block type?

````go
// CodeBlock is an INTERMEDIATE struct used during processing
// It gets transformed into a Node before storage
// NOTE: We should have an "important_comments" attribute that the llm provides us with, a slice of strings that have any comments about "todo", "warning", "depricated", and so on! this is something we will use the llm for with tool calling so it is more universally applicable, but we would likely need a slice and a "map" for it. a slice for fast lookup of comment types, and a map for what the comments relate to and the full details that would be gathered after "getting" the node from the db. we need fast db lookup for important comment types though, and a code block could be big, so is the map needed at all or could we just have important comments as a slice of strings and index the whole thing, but that adds a lot of index load on dgraph, we could probably have something like important comment types gathered from the llm, and index that slice of strings, and then just get the full code block if someone wants to analyze what they are and why and deal with it there! think!
type CodeBlock struct {
    ID           string        // Package-based path: "project/package/path/SymbolName"
    FilePath     string        // Actual file with extension: "internal/repository/nodes.go"
    Content      string        // Raw source code (NEED CONTENT EMBEDDING!!!!!)
    Type         string        // "function", "class", "method", "struct", etc. (GO ONLY, GO ONLY, GO ONLY FOR NOW!!!!!)
    Level        int           // Dependency level (0 = no deps, N = entry points)
    Visibility   string        // "public" or "private" (exported vs unexported) (NOTE: this needs to be an enum!!! not a bool, not a string, an enum!!! we want it to be readable from a code call so an enum makes sense there (rather a string that we use an enum here for, but a bool would be simplest, just opaque from the caller, this is internal logic though, so, what would be best? ultrathink!))
    Dependencies DependencySet // Block-level dependencies
}

// Node is the FINAL struct stored in DGraph
// ```md
// > [!IMPORTANT] NOTE:
// > 1. Node should actually be "domain" specific, NOT a generic thing. docs have their own nodes and their types, papers the same, and code has `type NodeType string`. we shouldn't have
// > intermediary things to a "generic".
// ```
type Node struct {
    ID               string    `json:"id"`
    GraphID          string    `json:"graph_id"`  // Format: "project-branch"
    NodeType         string    `json:"node_type"` // "code" | "doc" | "test" | "metadata"
    Content          string    `json:"content"`
    ContentEmbedding []float32 `json:"content_embedding"`
    Summary          string    `json:"summary"`
    SummaryEmbedding []float32 `json:"summary_embedding"`

    // Version tracking - integers from GoVersionToInt()
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`
}

type DependencySet struct {
    Project    []string  // Specific project BLOCKS this code calls/uses
    ThirdParty []string  // Specific third-party BLOCKS this code calls/uses
    Language   []string  // Specific standard library BLOCKS this code calls/uses
}

// Example: Function that uses json.Marshal and calls CreateNode
// The dependencies are the EXACT blocks being used, not packages!
deps := DependencySet{
    Project: []string{
        "hyphae/internal/repository/nodes/CreateNode",  // Specific function called
        "hyphae/internal/domain/types/Node",            // Specific type used
        "hyphae/internal/domain/types/Node.Validate",   // Specific method called
    },
    ThirdParty: []string{
        "github.com/dgraph-io/dgo/v24/NewClient",      // Specific function called
        "github.com/dgraph-io/dgo/v24/Dgraph.NewTxn",  // Specific method called
    },
    Language: []string{
        "golang/fmt/Printf",              // NOT just "fmt" package!
        "golang/context/Background",       // Specific function used
        "golang/encoding/json/Marshal",    // Specific function used
    },
}

// This precision means:
// - If struct.DoSomething changes, only blocks using struct.DoSomething directly are unaffected
// - Summaries only need dependencies that are ACTUALLY used
// - Update cascades are minimal and precise
````

> [!IMPORTANT] QUESTIONS:
>
> 1. what do we do about the go.mod file? how do we handle that in the graph? do we need a new node type? do we need edges for it? how would that affect lookup as a dev tool? think!

### Processing Flow (Concurrent & Memory-Efficient)

> [!IMPORTANT] DESIGN DECISIONS:
>
> 1. **Concurrent Processing**: Use goroutines to process files in parallel, streaming nodes to DB immediately to avoid memory buildup
> 2. **LSP Timing**: TreeSitter first (structure) → LSP second (dependencies) → Write to DB (complete node)
> 3. **Doc Linking**: Process docs completely first, THEN identify code references (cleaner separation)

```go
// Concurrent processing with streaming
func ProcessFiles(files []string) error {
    nodeStream := make(chan Node, 100)  // Buffer for smooth streaming
    errChan := make(chan error, len(files))

    // DB writer goroutine - streams nodes as they're ready
    go func() {
        for node := range nodeStream {
            storage.CreateNode(node)  // Write immediately, no memory buildup!
        }
    }()

    // Process files concurrently
    var wg sync.WaitGroup
    for _, file := range files {
        wg.Add(1)
        go func(f string) {
            defer wg.Done()

            // Step 1: TreeSitter parsing
            blocks := treesitter.Parse(f)

            // Step 2: LSP resolution (BEFORE writing to DB)
            for _, block := range blocks {
                deps := lsp.ResolveDependencies(block)
                block.Dependencies = deps

                // Step 3: Stream to DB immediately
                node := transformToNode(block)
                nodeStream <- node
            }
        }(file)
    }

    wg.Wait()
    close(nodeStream)
    return nil
}
```

> [!IMPORTANT] QUESTIONS:
>
> 1. is this in the right section? this is for graphs that already exist and need a new namespace for a git branch!
> 2. Is this flow complete? it feels like things are missing. but I may be wrong!
>
> [!IMPORTANT] NOTES:
>
> 1. we do need to check the git branch regardless so the namespace is correct when building the graph, but we need user's to be able to define namespaces as well, or do we? should we prevent user's from defining namespaces for codebases and strictly use git branches for it? that does seem simplest. is that best? ultrathink!

```
1. Check branch & namespace
   - Get current branch from git
   - GraphID = "project-branch"
   - Duplicate from parent branch if new
   ↓
2. Incremental update via git diff
   - Get last processed commit from graph metadata
   - Git diff to find changed files only
   ↓
3. Concurrent file processing pipeline:
   a. TreeSitter parsing (goroutine per file)
      - Extract structure and symbols
   b. LSP resolution (same goroutine)
      - Resolve types and dependencies
   c. Stream to DB (dedicated writer goroutine)
      - Write nodes immediately, no memory accumulation
   ↓
4. Create/update nodes based on mode
   - Dev mode: Overwrite at current version
   - Release mode: Create versioned nodes
   ↓
5. Process documentation (SEPARATE PHASE)
   - Parse all docs completely first
   - Create doc nodes in same namespace
   - No code references yet
   ↓
6. Link docs to code (AFTER docs processed)
   - LLM identifies code references in docs
   - Search for matching code nodes
   - Create edges FROM code TO docs
   ↓
7. Create remaining edges
   - Hierarchy edges (contains)
   - Dependency edges (calls, uses)
   ↓
8. Generate summaries bottom-up
   - Level 0 blocks first (can be concurrent)
   - Then higher levels (sequential by level)
   - Finally packages & project
   ↓
9. Update graph metadata
   - Store last processed commit
   - Store current version
```

### How Block-Level Dependencies are Extracted (TreeSitter + LSP)

> [!IMPORTANT] QUESTIONS:
>
> 1. treesitter makes cst's not ast's right? should this mean that we change the verbage here? Does that affect any of the logic? think!

We use TreeSitter for AST parsing and Language Server Protocol (LSP) for type resolution:

```go
type DependencyExtractor struct {
    treesitter *TreeSitter  // For AST parsing
    lsp        *LSPClient   // For type resolution (gopls, pylsp, etc.)
}

func (d *DependencyExtractor) ExtractDependencies(filepath string) DependencySet {
    deps := DependencySet{}

    // Step 1: TreeSitter finds all calls and type references
    ast := d.treesitter.Parse(filepath)

    // Step 2: LSP resolves each to its definition
    for _, call := range ast.FindAll("call_expression") {
        // Example: repo.CreateNode()
        // TreeSitter sees: "repo.CreateNode"
        // LSP tells us: "Repository.CreateNode at internal/repository/repo.go:45"

        definition := d.lsp.GetDefinition(filepath, call.Position)
        blockID := d.convertLSPLocationToBlockID(definition)
        // Result: "hyphae/internal/repository/repo/Repository.CreateNode"

        // Categorize dependency NOTE: This should be a switch statement right? also, is this the best way to do this period? think!
        if isProjectCode(blockID) {
            deps.Project = append(deps.Project, blockID)
        } else if isStdLib(blockID) {
            deps.Language = append(deps.Language, blockID)
        } else {
            deps.ThirdParty = append(deps.ThirdParty, blockID)
        }
    }

    // Also handle type references
    for _, typeRef := range ast.FindAll("type_identifier") {
        definition := d.lsp.GetDefinition(filepath, typeRef.Position)
        blockID := d.convertLSPLocationToBlockID(definition)
        // Add to appropriate dependency list
    }

    return deps
}

// LSP handles all the complex cases:
// - Methods on types: repo.CreateNode() → Repository.CreateNode
// - Interface implementations: s.Save() → ConcreteType.Save
// - Cross-package calls: client.Query() → dgraph/client/Client.Query
// - Dependency injection: interface{} → concrete implementation
```

### Language Server Setup

> [!IMPORTANT] NOTE:
>
> 1. Go only for now, but needs to be architected so it is easy to extend! think

```go
// Initialize LSP servers for different languages
func InitializeLSPServers() map[string]*LSPClient {
    return map[string]*LSPClient{
        "go":         NewLSPClient("gopls"),
        "python":     NewLSPClient("pylsp"),
        "typescript": NewLSPClient("typescript-language-server"),
        "rust":       NewLSPClient("rust-analyzer"),
    }
}
```

### Benefits of Block-Level Dependencies\

> [!IMPORTANT] QUESTIONS:
>
> 1. Is this the way we should save the "id" here, `golang/encoding/json.Unmarshal`? Say we make a graph of the golang language, is that saved on github? what would the id be there?
> 2. How do we make the third-party and standard library dependencies "ids" such that we could very easily create edges between the two graphs if we have a graph of the dependent module? think!

Consider this example:

```go
// Function A uses only json.Marshal
func SaveData(data interface{}) error {
    bytes, err := json.Marshal(data)  // Depends on: golang/encoding/json.Marshal
    return writeFile(bytes)
}

// Function B uses only json.Unmarshal
func LoadData() (interface{}, error) {
    bytes := readFile()
    var data interface{}
    err := json.Unmarshal(bytes, &data)  // Depends on: golang/encoding/json.Unmarshal
    return data, err
}
```

With block-level dependencies:

-   When `json.Unmarshal` is updated, only `LoadData` needs re-summarization
-   When `json.Marshal` is updated, only `SaveData` needs re-summarization
-   More precise dependency graphs mean better summaries

With package-level dependencies (what we DON'T want):

-   Both functions would depend on "encoding/json"
-   Any change to the json package would trigger updates to both
-   Less precise, more unnecessary work

### CodeBlock to Node Transformation

> [!IMPORTANT] QUESTIONS:
>
> 1. Is this what we really need? Should we just have different `Node`'s based on type, like Code, Paper, and Doc? That could get rid of the `Labels` attribute and make things simpler right? Think!

```go
// After extracting CodeBlocks and resolving dependencies,
// transform them into Nodes for storage:
func transformToNode(block CodeBlock, summary string, graphID string, version string) Node {
    return Node{
        ID:               block.ID,
        GraphID:          graphID,  // "project-branch" format
        NodeType:         "code",   // Mark as code node
        Content:          block.Content,
        ContentEmbedding: embed(block.Content),
        Summary:          summary,
        SummaryEmbedding: embed(summary),

        // Version tracking
        VersionStart: GoVersionToInt(version),
        VersionEnd:   nil,
    }
}
```

> [!IMPORTANT] NOTES:
>
> 1. Those fields (visibility, block_type, file, level, dependencies) should be direct predicates on domain-specific node types, not JSON metadata!
>
> [!IMPORTANT] QUESTIONS:
>
> 1. should `ID` be "block_id", since UID's aren't meant to be shared outside the system, and this is a "path" id to the code block, should we make the name more clear? what is best practice here? remember, each node will have a type based on domain, code, docs, paper, and within that different types like metadata which will be slightly different across domain types! think!

### Level-Based Summary Generation

> [!IMPORTANT] NOTES:
>
> 1. This func is purely an example. It is WAAAAYYYYY to big, does too much, and gross.
>
> [!IMPORTANT] QUESTIONS:
>
> 1. Is this even correct even as "pseudo-code"? make sure to see the questions and notes above in the file about processing and saving nodes with memory considerations and so on!

```go
func ProcessCodebase(root string) error {
    // Step 1: Parse and extract all code blocks (intermediate structs)
    blocks := parseAllFiles(root)  // Uses TreeSitter → CodeBlock

    // Step 2: Resolve dependencies with LSP
    for i, block := range blocks {
        blocks[i].Dependencies = extractDependencies(block.FilePath)
    }

    // Step 3: Identify dependency levels
    levels := buildDependencyLevels(blocks)
    // Level 0: No dependencies (pure functions, simple types)
    // Level 1: Depends only on Level 0
    // Level N: Entry points (main, handlers)

    // Step 4: Create hierarchy nodes (project, directories, packages)
    idToUID := make(map[string]string)

    // Create project node
    projectNode := Node{
        ID:      projectName,
        GraphID: projectGraphID,
        Content: readmeContent,  // Or project description
        NodeType: "project",
        VersionStart: GoVersionToInt(initialVersion),
        VersionEnd:   nil,
    }
    projectUID := storage.CreateNode(projectNode)
    idToUID[projectName] = projectUID

    // Create directory and package nodes
    for _, path := range discoverAllPaths(root) {
        if isDirectory(path) {
            dirNode := Node{
                ID:      path,
                GraphID: projectGraphID,
                NodeType: "directory",
                VersionStart: GoVersionToInt(initialVersion),
                VersionEnd:   nil,
            }
            uid := storage.CreateNode(dirNode)
            idToUID[path] = uid
        } else if isPackage(path) {
            pkgNode := Node{
                ID:      path,
                GraphID: projectGraphID,
                Content: getPackageDoc(path),  // Package documentation
                NodeType: "package",
                VersionStart: GoVersionToInt(initialVersion),
                VersionEnd:   nil,
            }
            uid := storage.CreateNode(pkgNode)
            idToUID[path] = uid
        }
    }

    // Step 5: Create block nodes (WITHOUT summaries yet)
    for _, block := range blocks {
        node := Node{
            ID:               block.ID,
            GraphID:          projectGraphID,
            Content:          block.Content,
            ContentEmbedding: embed(block.Content),
            Summary:          "",  // Empty for now!
            SummaryEmbedding: []float32{},  // Empty for now!
            NodeType: "block",
            VersionStart: GoVersionToInt(initialVersion),
            VersionEnd:   nil,
            // NOTE: In final implementation, these become direct fields on CodeBlock type:
            // Level: block.Level
            // BlockType: block.Type
            // FilePath: block.FilePath
            // Dependencies: block.Dependencies
        }
        uid := storage.CreateNode(node)
        idToUID[block.ID] = uid
    }

    // Step 6: Create hierarchy edges (contains)
    for path, uid := range idToUID {
        parentPath := getParentPath(path)
        if parentUID, exists := idToUID[parentPath]; exists {
            edge := Edge{
                From: parentUID,
                To: uid,
                Type: Contains,
                VersionStart: GoVersionToInt(initialVersion),
                VersionEnd:   nil,
            }
            storage.CreateEdge(edge)
        }
    }

    // Step 7: Create dependency edges (now we can traverse!)
    for _, block := range blocks {
        fromUID := idToUID[block.ID]

        // Create edges for project dependencies
        for _, depBlockID := range block.Dependencies.Project {
            if toUID, exists := idToUID[depBlockID]; exists {
                edge := Edge{
                    From: fromUID,
                    To: toUID,
                    Type: DependsOn,  // Or Calls, UsesType, etc. based on LSP info
                    Summary: generateEdgeSummary(block, depBlock),
                    SummaryEmbedding: embed(edge.Summary),
                    VersionStart: GoVersionToInt(initialVersion),
                    VersionEnd:   nil,
                }
                storage.CreateEdge(edge)
            }
        }
    }

    // Step 8: Generate block summaries bottom-up (now we can traverse dependencies!)
    for level := 0; level <= maxLevel; level++ {
        for _, block := range levels[level] {
            uid := idToUID[block.ID]

            // Generate summary using dependency summaries
            var depSummaries []string
            for _, depID := range block.Dependencies.Project {
                if depUID, exists := idToUID[depID]; exists {
                    depNode := storage.GetNode(depUID)
                    depSummaries = append(depSummaries, depNode.Summary)
                }
            }

            summary := generateSummary(block.Content, depSummaries)

            // Update node with summary
            storage.UpdateNode(uid, map[string]interface{}{
                "Node.summary": summary,
                "Node.summary_embedding": embed(summary),
            })
        }
    }

    // Step 9: Generate package summaries (from their blocks)
    for _, pkg := range packages {
        pkgUID := idToUID[pkg.ID]

        // Get summaries of all blocks in package
        var blockSummaries []string
        childBlocks := getChildNodes(pkgUID, Contains)
        for _, childBlock := range childBlocks {
            blockSummaries = append(blockSummaries, childBlock.Summary)
        }

        pkgSummary := generatePackageSummary(pkg.Doc, blockSummaries)
        storage.UpdateNode(pkgUID, map[string]interface{}{
            "Node.summary": pkgSummary,
            "Node.summary_embedding": embed(pkgSummary),
        })
    }

    // Step 10: Generate project summary
    // Combines entry points + top-level package summaries
    entryPoints := levels[maxLevel]
    topLevelPackages := getTopLevelPackages()
    projectSummary := generateProjectSummary(entryPoints, topLevelPackages)

    storage.UpdateNode(projectUID, map[string]interface{}{
        "Node.summary": projectSummary,
        "Node.summary_embedding": embed(projectSummary),
    })

    return nil
}
```

### Key Characteristics

for code domain!

1. **Four node types**:
    - Project (root)
    - Directory (organizational)
    - Package (contains code)
    - Block (function/type/method)
2. **Multi-phase processing**:
    > [!IMPORTANT] QUESTIONS:
    >
    > 1. Is this correct considering the questions and notes above? think!
    - Extract `CodeBlock` structs with TreeSitter (intermediate)
    - Create full hierarchy (project → directory → package → block)
    - Create edges (both `contains` and `depends_on`)
    - Generate summaries bottom-up (blocks → packages → project)
        > 2. is `CodeBlock` the right name considering it is in the "code" "domain"? what is the "go" way?
3. **Deterministic structure**: TreeSitter + LSP for precise dependency resolution
4. **Edges before summaries**: Must create edges first to enable traversal
5. **Edge types as enum**: `Type` field with values like `Contains`, `DependsOn`, `Calls`
6. **Edge summaries**: Complex relationships include summary + embedding
7. **Unique IDs**: Import-path-based (matches how code imports work)
8. **Block-level precision**: Dependencies track EXACT blocks used
9. **Minimal update cascades**: Precise dependencies mean targeted updates
10. **File tracking**: `file` field stores full path with extension for editor integration

## Domain-Specific Node Types

> [!IMPORTANT] NOTE:
> Instead of a generic Node with Labels, we need domain-specific types.
> Each domain (code, docs, papers) has its own node types with direct fields.

### Code Domain Types

```go
// In package: internal/domains/code

type Block struct {  // Not "CodeNode" - we're already in code package
    ID               string    `json:"id"`
    GraphID          string    `json:"graph_id"`
    Content          string    `json:"content"`
    ContentEmbedding []float32 `json:"content_embedding"`
    Summary          string    `json:"summary"`
    SummaryEmbedding []float32 `json:"summary_embedding"`

    // Version tracking
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`

    // Block-specific fields (no Labels map!)
    Level            int           `json:"level"`
    BlockType        string        `json:"block_type"` // function, method, struct, etc.
    Visibility       string        `json:"visibility"` // public/private
    FilePath         string        `json:"file_path"`
    Dependencies     DependencySet `json:"dependencies"`
}

type Package struct {
    ID               string    `json:"id"`
    GraphID          string    `json:"graph_id"`
    Content          string    `json:"content"` // Package doc
    ContentEmbedding []float32 `json:"content_embedding"`
    Summary          string    `json:"summary"`
    SummaryEmbedding []float32 `json:"summary_embedding"`

    // Version tracking
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`

    // Package-specific fields
    ImportPath       string   `json:"import_path"`
}

type Directory struct {
    ID               string  `json:"id"`
    GraphID          string  `json:"graph_id"`
    Path             string  `json:"path"`

    // Version tracking
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`
}

type Project struct {
    ID               string    `json:"id"`
    GraphID          string    `json:"graph_id"`
    Content          string    `json:"content"` // README content
    ContentEmbedding []float32 `json:"content_embedding"`
    Summary          string    `json:"summary"`
    SummaryEmbedding []float32 `json:"summary_embedding"`

    // Version tracking
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`

    // Project-specific fields
    Dependencies     []string `json:"dependencies"` // From go.mod
    GoVersion        string   `json:"go_version"`
}
```

> [!IMPORTANT] QUESTIONS:
>
> 1. Do we need separate types for docs and papers domains too? How should those be structured?

## Version Conversion Algorithms

### Go Semantic Version to Integer

```go
// Converts semantic versions to integers for efficient DB queries
// Go versions: v1.2.3 → Integer: 1002003
// Formula: Major*1000000 + Minor*1000 + Patch
// Max values: Major=999, Minor=999, Patch=999

func GoVersionToInt(version string) int64 {
    version = strings.TrimPrefix(version, "v")
    
    // Handle pre-release (v1.2.3-rc1 → 1.2.3)
    if idx := strings.IndexAny(version, "-+"); idx > 0 {
        version = version[:idx]
    }
    
    parts := strings.Split(version, ".")
    major, _ := strconv.Atoi(parts[0])
    minor, _ := strconv.Atoi(parts[1])
    patch, _ := strconv.Atoi(parts[2])
    
    return int64(major*1000000 + minor*1000 + patch)
}

func IntToGoVersion(n int64) string {
    patch := n % 1000
    minor := (n / 1000) % 1000
    major := n / 1000000
    return fmt.Sprintf("v%d.%d.%d", major, minor, patch)
}
```

## Graph Metadata Structure

### Commit Tracking at Graph Level

```go
// Graph-level metadata - stored as a node with NodeType="metadata"
// NOT stored in regular nodes - keeps them clean!
type GraphMetadata struct {
    GraphID              string `json:"graph_id"`  // "project-branch"
    NodeType             string `json:"node_type"` // Always "metadata"
    LastProcessedCommit  string `json:"last_processed_commit"`
    LastProcessedVersion string `json:"last_processed_version"`
    ProcessedAt          int64  `json:"processed_at"`
    Mode                 string `json:"mode"` // "dev" or "release"
}
```

This metadata node tracks the processing state for each graph namespace, enabling incremental updates and version management without polluting individual nodes.

## Time-Travel Queries

### Query at Specific Version

```go
// Get code at version v1.2.3 (converted to int: 1002003)
versionInt := GoVersionToInt("v1.2.3")

nodes := storage.Query(Filter{
    And: []Filter{
        {Field: "graph_id", Op: "eq", Value: "myproject-main"},
        {Field: "version_start", Op: "<=", Value: versionInt},
        {Field: "version_end", Op: ">", Value: versionInt, OrNull: true},
    },
})
```

### Current State Query

```go
// Get only current/active nodes
nodes := storage.Query(Filter{
    And: []Filter{
        {Field: "graph_id", Op: "eq", Value: "myproject-main"},
        {Field: "version_end", Op: "eq", Value: nil},
    },
})
```

### Dependency Queries

```go
// Find all blocks using a specific function
nodes := storage.Query(Filter{
    And: []Filter{
        {Field: "graph_id", Op: "eq", Value: "myproject-main"},
        {Field: "dependencies.project", Op: "contains", Value: "hyphae/internal/repository.CreateNode"},
        {Field: "version_end", Op: "eq", Value: nil},
    },
})
```

## File Processing Strategy

### Processing Approach by File Type

-   **Code files (.go, .py, etc.)**: TreeSitter + LSP for deterministic parsing
-   **Documentation (.md, .txt)**: langchaingo for parsing, git diff for incremental updates
-   **Research papers (PDFs)**: langchaingo for parsing, separate namespace, no versioning

> [!IMPORTANT] NOTE:
> Binary files like PDFs don't need versioning since they're replaced wholesale.
> Text-based documentation uses git diff for incremental updates.
> Code uses TreeSitter/LSP for precise dependency tracking.

## Update Modes

### Development Mode (Default)

```go
// Dev mode: Overwrite nodes at SAME version number
func UpdateDev() error {
    graphMeta := getGraphMetadata()
    lastCommit := graphMeta.LastProcessedCommit
    currentCommit := getCurrentCommit()
    version := parseGoMod()  // Get version from go.mod

    // Use git diff to find changes
    changes := gitDiff(lastCommit, currentCommit)

    for _, file := range changes.Modified {
        // Overwrite existing nodes at same version
        overwriteNodes(file, GoVersionToInt(version))
    }

    updateGraphMetadata(currentCommit, version)
}
```

### Release Mode (Version Change)

```go
// Release mode: Create new versioned nodes when go.mod version changes
func Release(newVersion string) error {
    graphMeta := getGraphMetadata()
    oldVersion := graphMeta.LastProcessedVersion

    // Mark old nodes as ended
    updateQuery := `{
        set {
            <nodes> * {
                version_end: %d
            }
        }
    }`

    // Create all nodes at new version
    processAllFiles(GoVersionToInt(newVersion))

    updateGraphMetadata(getCurrentCommit(), newVersion)
}
```

> [!IMPORTANT] NOTE:
> "Release" mode is triggered by version changes in go.mod, not by pushing to main.
> It creates permanent version history for tagged releases.

## Incremental Updates with Git Diff

### Using git diff --name-status

The `git diff --name-status` command provides:

```
M internal/repo/node.go       # Modified file
A internal/new/file.go        # Added file
D internal/old/file.go        # Deleted file
```

This is **essential** for incremental updates:

-   **M (Modified)**: Reprocess and update existing nodes
-   **A (Added)**: Create new nodes for new files
-   **D (Deleted)**: Remove nodes for deleted files

Without this, we'd have to reprocess the entire codebase on every update!

```go
func IncrementalUpdate() error {
    graphMeta := getGraphMetadata()
    lastCommit := graphMeta.LastProcessedCommit
    currentCommit := getCurrentCommit()

    // Get file changes
    cmd := exec.Command("git", "diff", "--name-status", lastCommit, currentCommit)
    output, _ := cmd.Output()

    changes := parseGitDiff(output)

    // Process only changed files
    for _, file := range changes.Modified {
        updateFileNodes(file)
    }
    for _, file := range changes.Added {
        createFileNodes(file)
    }
    for _, file := range changes.Deleted {
        deleteFileNodes(file)
    }

    updateGraphMetadata(currentCommit, parseGoMod())
}
```

## Document Processing (Docs and Papers)

### The Challenge

Unlike code which has explicit structure via CST/LSP (TreeSitter provides CST not AST), documents and papers require fundamentally different approaches:

-   No deterministic structure across formats (markdown, HTML, JSX, PDFs)
-   LLMs help find code blocks to create edges, not determine nodes in the docs graph
-   **Critical**: Docs and papers need COMPLETELY SEPARATE methodologies

### Two Distinct Processing Strategies

#### Code Documentation (Needs Hierarchy)

-   **Must have hierarchical structure** for stable IDs and incremental updates
-   **Structure detection**: Build hierarchy from markdown headings, HTML sections, etc.
-   **Stable IDs**: Each section needs persistent ID like "README.md/installation/prerequisites"
-   **LLM-assisted code linking**: When processing docs for a codebase we have a graph for
-   **Same namespace as code**: Version together in same graph
-   **Incremental updates**: Use git diff to update only changed sections

> [!IMPORTANT] NOTE:
> We need different functions or a parameter to distinguish between:
>
> 1. Processing standalone docs (no code linking needed)
> 2. Processing docs for a codebase we already have a graph for (LLM searches for code blocks to create edges)

#### Research Papers (KG2RAG Approach)

-   **Flat chunking**: Default 1200-1500 tokens (larger than 600) with overlap
-   **Entity extraction**: Use KG2RAG approach from [resources/arxiv/2502.06864_kg2rag.txt]
-   **No hierarchy needed**: Connected components via shared entities
-   **Separate namespace**: Papers always isolated from code
-   **No versioning**: Papers are immutable once processed

> [!IMPORTANT] NOTE:
> In the future, we can create logic to link from code/docs to papers, creating edges that show what inspired implementations!

> [!IMPORTANT] NOTE:
> PDF table handling and optimal chunk sizes still need investigation with langchaingo capabilities.

### Implementation Reality

#### What LangChainGo Can Do

-   Basic document loading (PDF, HTML, markdown, text)
-   Flat text splitting with configurable chunk size
-   Preserve code blocks as units in markdown
-   Generate embeddings via various providers

#### What We Must Build

-   **Hierarchical document parser**: langchaingo only does flat chunks
-   **Stable section IDs**: For incremental updates
-   **Tree structure tracking**: Parent-child relationships between sections
-   **LLM-based code reference detection**: Identify which code blocks relate to each section
-   **Cross-graph edge creation**: Connect docs to code blocks

### Node Types (Domain-Specific)

#### For Code Documentation

```
// In package: internal/domains/doc

type File struct {
    ID               string    // "README.md"
    GraphID          string    // "project-branch" (same as code)
    Path             string    // Full file path
    Content          string    // Full file content
    ContentEmbedding []float32 // Generated immediately
    VersionStart     int64     // Same versioning as code
    VersionEnd       *int64
}

type Section struct {
    ID               string    // "README.md/installation/prerequisites"
    GraphID          string
    Title            string    // Section heading
    Level            int       // Heading level (1-6)
    Content          string    // Section content
    ContentEmbedding []float32 // Generated immediately
    Summary          string    // LLM-generated
    SummaryEmbedding []float32
    CodeReferences   []string  // Code block IDs this section references
    VersionStart     int64
    VersionEnd       *int64
}

type Chunk struct {
    ID               string    // "README.md/installation/prerequisites/chunk-1"
    GraphID          string
    SectionID        string    // Parent section
    Content          string    // Chunk content
    ContentEmbedding []float32 // Generated immediately at creation
    Position         int       // Order within section (sequential from chunking)
    CodeReferences   []string  // Code blocks mentioned
    VersionStart     int64
    VersionEnd       *int64
}
```

#### For Research Papers

```go
// Research papers are PDFs/documents - not code!
// These types represent extracted content from papers

type Chunk struct {
    // NO ID - papers don't have deterministic structure!
    GraphID          string    // "arxiv-papers" (separate namespace)
    Content          string
    ContentEmbedding []float32 // Generated immediately
    PageNumber       int       // For reference only
    // NO versioning for papers
}

type Entity struct {
    // NO ID - entities are found by Name and Type!
    GraphID          string
    Name             string    // The entity name itself
    EntityType       string    // What types work? TBD from research
    Description      string
    Embedding        []float32 // Generated immediately
}
```

> [!IMPORTANT] QUESTIONS:
>
> 1. **Entity types**: Are specific types (concept, method, dataset) useful or should this be open-ended?
> 2. **Entity vs Chunk**: What's the real value of entities vs just chunks with good embeddings?
> 3. **Paper identification**: Without IDs, how do we track which paper a chunk came from? Paper title in GraphID or separate field?

## Edge Structure and Types

> [!IMPORTANT] NOTES:
>
> 1. This section makes it look like we are planning a "single" edge struct, or rather edge type const (enum). this should probably be dependent upon content type (code, docs, papers). We also need to figure out how to create edges between graphs and should like have a set of types that are for cross graph edges which also changes the `Edge` struct because it wouldn't have a `GraphID`!
>    [!IMPORTANT] QUESTIONS:
> 1. Since dgraph needs from and to to be `UID`'s (confirm by looking at docs online), how do we do this? Should we also then hold from and to block id in here so we can give a person or llm as much context as they could need to understand it, especially if UID's are meant to only be dgraph internal and are suggested to not be shared externally? Think, what do we actually need here? what is best practice? what is simplest but still works as we would need it? Considering edges can be "traversed" to get to the to or from nodes, would we just use that for node lookup if we are searching through edges?
> 1. What is id here at all, especially if UID's are meant to not be shared? think!

### Edge Definition

```go
type Edge struct {
    ID               string    `json:"id"`
    GraphID          string    `json:"graph_id"`
    From             string    `json:"from"`        // Source node UID
    To               string    `json:"to"`          // Target node UID
    Type             EdgeType  `json:"type"`        // Enum, not free text!
    Summary          string    `json:"summary"`     // Optional edge description
    SummaryEmbedding []float32 `json:"summary_embedding"`

    // Version tracking - same as Node!
    VersionStart     int64   `json:"version_start"`
    VersionEnd       *int64  `json:"version_end"`
}

type EdgeType string

const (
    // Hierarchical relationships
    Contains   EdgeType = "contains"      // Directory→Package, Package→Block

    // Code dependencies
    DependsOn  EdgeType = "depends_on"    // General dependency
    Calls      EdgeType = "calls"         // Direct function call
    UsesType   EdgeType = "uses_type"     // Type dependency
    Implements EdgeType = "implements"    // Interface implementation
    Extends    EdgeType = "extends"       // Inheritance

    // Documentation relationships
    Documents  EdgeType = "documents"     // Doc→Code reference
    References EdgeType = "references"    // Citation/reference

    // Semantic relationships (for papers/docs)
    Contradicts EdgeType = "contradicts"  // Disputes findings
    Supports    EdgeType = "supports"     // Confirms findings
)
```

### When Edges Need Summaries

```go
// Simple hierarchical - no summary needed
Edge{
    From: packageUID,
    To: blockUID,
    Type: Contains,
    Summary: "",  // Not needed
}

// Complex dependency - summary valuable
Edge{
    From: saveUserUID,
    To: validateUID,
    Type: Calls,
    Summary: "Validates user data meets business rules before persistence",
    SummaryEmbedding: embed("Validates user data meets business rules before persistence"),
}

// Cross-domain - summary essential
Edge{
    From: docUID,
    To: codeUID,
    Type: Documents,
    Summary: "Explains the retry logic implementation with exponential backoff",
    SummaryEmbedding: embed("Explains the retry logic implementation with exponential backoff"),
}
```

> [!IMPORTANT] NOTES:
>
> 1. This struct is just pseudo-code. obviously these would happen in a func with proper error handling for the embedding and so on!
> 2. Also, we would need to create the edges before we create the summaries, the edge summaries should be created when we are making the `from`'s summary and have the llm make the "edge" summaries at the same time, right? or is this too complex? think! We do want to reduce the amount of llm calls when we can!

## Edge Creation Strategies

### Code Edges (Deterministic via TreeSitter + LSP)

```
Source: Function A
Target: Function B
Type: Calls | UsesType | Implements | Extends
Detection: CST parsing + LSP type resolution
Summary: Generated for complex relationships
```

### Document Edges (Different per Type)

> [!IMPORTANT] QUESTIONS:
>
> 1. If we do the "hierarchical" thing, which I think we need for coding docs, does that mean we shouldn't, don't want, "communities" like mentioned in the microsoft graphrag paper, what should we do, make sure to look at the [resources](/resources/arxiv/) docs and see what methodology would be best here! think! what about for research papers vs coding docs? think!

#### For Code Documentation

Docs have a `CodeReferences` predicate (like Dependencies in code blocks). Edges flow FROM code TO docs for easier impact tracking:

```
Code Block → "documents" → Doc Section
```

This enables tracking which docs need updating when code changes.

#### For Research Papers

```
Chunk → "contains" → Entity
Entity → "relates_to" → Entity
```

Connections emerge through shared entities (KG2RAG approach).

## Chunking Strategies

### Code Chunking

-   **Unit**: Individual functions/classes/modules
-   **Size**: Natural boundaries (complete code blocks)
-   **Overlap**: None (each block is discrete)

### Document Chunking

> [!IMPORTANT] QUESTIONS:
>
> 1. Should this be different for research papers? what is best for either
>    [!IMPORTANT] NOTES:
> 1. Look at the langchaingo docs for how parsing of PDF's mds, and so on is handled here and what we should do! think!

#### Code Documentation

-   **Unit**: Sections and subsections based on structure
-   **Size**: Smaller chunks within sections (400-800 tokens)
-   **Overlap**: Minimal, respect section boundaries

#### Research Papers

-   **Unit**: Paragraphs or fixed token counts
-   **Size**: 1200-1500 tokens (larger default per KG2RAG research)
-   **Overlap**: 10-20% for context preservation

## Performance Considerations

### Code Processing

10,000 files × 10 blocks/file = 100,000 nodes
Dependencies: Already known from CST
LLM calls: 100,000 (for summaries only)
Edges: Direct lookup, add llm calls unless we do that at the same time we do the summary for the `from` node!

### Document Processing

#### Code Documentation

100-page docs × hierarchical structure = ~500 sections + ~2000 chunks
LLM calls: For code reference detection + summaries
Edges: FROM code TO docs, created after LLM identifies references

#### Research Papers

100-page PDF × 10 chunks/page = 1,000 chunks
LLM calls: 1,000 (entity extraction) + summaries
Edges: Created during extraction via entity overlap

> [!IMPORTANT] NOTE:
> No communities needed! KG2RAG shows connected components work better.
> Is this really true? what about community creation or other methods of organization. I think this is closer to N^2 llm calls! also, is it different for papers vs coding docs?

## Implementation Priority

> [!IMPORTANT] NOTES:
>
> 1. We really need to discuss this before we settle on a path forward. also, we need to figure out the architecture first!
> 2. We haven't even addressed how llm calls will be made

1. **Phase 1**: Code processing (deterministic, simpler)
2. **Phase 2**: Document hierarchical structure
3. **Phase 3**: Entity/relationship extraction
4. **Phase 4**: Hybrid approach with optimizations

## Processing Flow

### Documentation Processor (When linked to code)

1. **Parse markdown/HTML** into hierarchical structure (custom parser needed)
2. **Create stable section IDs** based on heading hierarchy
3. **Chunk within sections** using langchaingo splitters
4. **Generate embeddings immediately** when creating chunks
5. **LLM identifies code references** for each section/chunk (ONLY if codebase graph exists)
6. **Create edges FROM code TO docs** based on references
7. **Store with version tracking** in same namespace as code

### Documentation Processor (Standalone)

1. Same as above but **skip step 5-6** (no code linking)
2. Store in separate namespace if not part of codebase

### Paper Processor

1. **Load PDF** using langchaingo (noting table limitations)
2. **Flat chunk** with larger size (1200-1500 tokens)
3. **Generate embeddings immediately** for each chunk
4. **LLM extracts entities/relationships** (KG2RAG style)
5. **Create entity nodes and edges**
6. **Store in separate namespace** without versioning

## Key Insights

1. **Code is deterministic**: Structure comes from CST (not AST), not LLM
2. **Documents need inference**: LLM helps find code blocks for edge creation
3. **Hierarchical for docs, flat for papers**: Different content needs different approaches
4. **Edge creation timing differs**:
    - Code: After all nodes (lookup by ID)
    - Doc-to-code: After docs processed, IF codebase graph exists
    - Papers: During extraction (entities found together)
5. **Chunk size varies**: 1200-1500 tokens for papers, smaller for docs within sections

## Cross-Content References (Code → Documentation)

### Important: graph_id is NOT a True Namespace

In DGraph OSS v24, `graph_id` is just a regular field used for filtering, not actual namespace isolation. This means:

-   **CAN** query across different graph_id values
-   **CAN** create edges between nodes with different graph_id values
-   **CAN** search one "namespace" from another's processing pipeline

This enables powerful cross-referencing between documentation and code!

### Code-to-Documentation Reference Flow

> [!IMPORTANT] TIMING DECISION:
>
> Doc-to-code linking happens AFTER all docs are processed, not during summary generation. This allows:
>
> 1. Docs to be processed independently (useful for external library docs)
> 2. Cleaner separation of concerns
> 3. Ability to skip linking if code graph doesn't exist

```go
// Phase 1: Process all docs first (no code linking)
func ProcessDocs(docsPath string, graphID string) error {
    docs := findAllDocs(docsPath)

    for _, doc := range docs {
        docNode := Node{
            GraphID: graphID,  // Same namespace as code
            Content: doc.Content,
            ContentEmbedding: embed(doc.Content),
            // No code references yet!
        }
        storage.CreateNode(docNode)
    }
    return nil
}

// Phase 2: Link docs to code (SEPARATE STEP)
func LinkDocsToCode(graphID string) error {
    // Get all doc nodes
    docs := getDocNodes(graphID)

    for _, doc := range docs {
        // NOW identify code references
        searchTerms := llm.IdentifyCodeReferences(doc.Content)

        for _, term := range searchTerms {
            // Search for code nodes
            query := `{
                codeNodes(func: alloftext(content, $term))
                    @filter(eq(graph_id, $graphID)) {
                    uid
                    expand(_all_)
                }
            }`

            candidateNodes := executeQuery(query, map[string]interface{}{
                "term": term,
                "graphID": graphID,
            })

            // LLM selects relevant code
            relevantNodes := llm.SelectRelevantCode(doc.Content, candidateNodes)

            // Create edges FROM code TO docs (CRITICAL for branch duplication!)
            // Direction: Code (volatile) → Docs (stable)
            // This allows branch duplication to maintain doc links
            for _, codeNode := range relevantNodes {
                edge := Edge{
                    GraphID: graphID,         // Code namespace owns the edge!
                    From:    codeNode.UID,    // FROM code node
                    To:      doc.UID,         // TO doc node (can be different namespace)
                    Type:    Documents,       // "documents"
                    Summary: generateEdgeSummary(codeNode, doc),
                }
                storage.CreateEdge(edge)
            }

            // Impact Analysis: Developer uses edges to track what needs updating
            // This happens BEFORE committing changes!
        }
    }
    return nil
}
```

### Complete Processing Order

```
1. Prepare namespace for current branch
   → GraphID = "project-branch" (e.g., "hylla-main")
   → If new branch, duplicate from parent namespace
   → Papers ALWAYS get separate namespace (e.g., "arxiv-papers")

2. Process code incrementally
   → Git diff from last processed commit
   → Parse only changed files with TreeSitter
   → Extract public/private visibility
   → Create/update nodes with NodeType="code"

3. Process documentation (if in same repo)
   → Scan /docs, README.md, *.md files
   → Create doc nodes with NodeType="doc" in SAME namespace
   → Extract code references via LLM
   → External docs (separate repo) get their own namespace

4. Create edges (Code → Docs direction)
   → Find code nodes referenced in docs
   → Create edges FROM code TO docs
   → External edges preserved during branch duplication

5. Generate summaries (bottom-up)
   → Start with Level 0 blocks
   → Progress through dependency levels
   → Include edge summaries for complex relationships

6. Store graph metadata as node
   → NodeType="metadata" with last commit, version
   → Gets duplicated automatically with namespace
```

### Query Examples

```graphql
# Find all code nodes in current branch
{
    codeNodes(func: eq(graph_id, "hylla-main"))
    @filter(eq(node_type, "code")) {
        uid
        id
        content
    }
}

# Find all docs in same namespace
{
    docNodes(func: eq(graph_id, "hylla-main"))
    @filter(eq(node_type, "doc")) {
        uid
        content
    }
}

# Find docs that reference a specific code node
{
    docs(func: uid("0x123")) {  # The code node UID
        ~Edge.to @filter(eq(node_type, "doc")) {
            uid
            content
        }
    }
}

# Find all nodes affected by a code change (FindReferences)
{
    affected(func: uid("0x456")) {
        ~Edge.to {  # All nodes with edges TO this one
            uid
            id
            node_type
        }
    }
}
```

### Benefits of This Approach

1. **Branch Isolation**: Each branch has its own namespace
2. **Incremental Updates**: Only process changed files via git diff
3. **Impact Analysis**: FindReferences() shows what needs updating BEFORE commits
4. **Edge Direction**: Code→Docs enables both branch duplication and impact tracking
5. **Visibility Tracking**: Public/private APIs clearly marked

### Edge Direction Principle

**"Edges flow FROM code TO its references"**

-   Code → Documentation (docs that describe this code)
-   Code → External Libraries (dependencies)
-   Code → Research Papers (references)

This ensures:

1. Branch duplication maintains correct references
2. Developers can track impact via FindReferences() before making changes

## Project Dependencies

1. dgo - v24
2. go v1.24+
3. langchaingo
4. treesitter
5. lsp (go only for now)

## References

-   Microsoft GraphRAG: Extracts entities/relationships per chunk
-   KG2RAG: Links chunks via shared entities
-   TreeSitter: AST parsing for deterministic code structure
-   DGraph v24: Field-based multi-tenancy via graph_id filtering

## Branch Namespace Management

### Namespace Duplication (Proper Go Idioms)

```go
// NamespaceManager handles DGraph namespace operations
type NamespaceManager struct {
    storage Storage   // Injected dependency
    reader  GitReader // Injected dependency
}

// ValidateDuplication ensures source exists and target doesn't
func (nm *NamespaceManager) ValidateDuplication(sourceGraphID, targetGraphID string) error {
    if !nm.storage.NamespaceExists(sourceGraphID) {
        return fmt.Errorf("source namespace %s not found", sourceGraphID)
    }
    if nm.storage.NamespaceExists(targetGraphID) {
        return fmt.Errorf("target namespace %s already exists", targetGraphID)
    }
    return nil
}

// DuplicateNamespace copies all nodes/edges from source to target
func (nm *NamespaceManager) DuplicateNamespace(sourceGraphID, targetGraphID string) error {
    // Build UID mapping from node duplication
    uidMap, err := nm.duplicateNodes(sourceGraphID, targetGraphID)
    if err != nil {
        return fmt.Errorf("duplicate nodes failed: %w", err)
    }

    // Use mapping for edges
    if err := nm.duplicateEdges(sourceGraphID, targetGraphID, uidMap); err != nil {
        return fmt.Errorf("duplicate edges failed: %w", err)
    }

    return nil
}

// duplicateNodes copies nodes and returns UID mapping
func (nm *NamespaceManager) duplicateNodes(source, target string) (map[string]string, error) {
    uidMap := make(map[string]string)

    nodes, err := nm.storage.Query(Filter{
        Field: "graph_id",
        Op:    "eq",
        Value: source,
    })
    if err != nil {
        return nil, err
    }

    for _, node := range nodes {
        oldUID := node.UID
        node.GraphID = target
        node.UID = ""  // Let DGraph assign

        newUID, err := nm.storage.CreateNode(node)  // Returns new UID!
        if err != nil {
            return nil, err
        }
        uidMap[oldUID] = newUID
    }

    return uidMap, nil
}

// duplicateEdges copies edges using UID mapping
func (nm *NamespaceManager) duplicateEdges(source, target string, uidMap map[string]string) error {
    edges, err := nm.storage.QueryEdges(Filter{
        Field: "graph_id",
        Op:    "eq",
        Value: source,
    })
    if err != nil {
        return err
    }

    for _, edge := range edges {
        edge.GraphID = target

        // Map to new UIDs if internal, keep if external
        if newFrom, exists := uidMap[edge.From]; exists {
            edge.From = newFrom
        }
        if newTo, exists := uidMap[edge.To]; exists {
            edge.To = newTo
        }
        // External edges (e.g., to papers) keep original UIDs

        _, err := nm.storage.CreateEdge(edge)
        if err != nil {
            return err
        }
    }

    return nil
}

// DeleteNamespace removes all nodes/edges for a namespace
func (nm *NamespaceManager) DeleteNamespace(graphID string) error {
    return nm.storage.DeleteByGraphID(graphID)
}
```

## Developer Workflow & API

### Impact Analysis API (Pre-Commit)

```go
// Single function for tracking impact - used BEFORE making changes
func FindReferences(nodeID string) ([]string, error) {
    // Returns IDs of all nodes that have edges TO this node
    // Includes: dependent code, documentation, tests
    // Developer uses this to understand impact before changing code
}
```

### Pre-Commit Workflow (Impact Analysis)

```bash
# 1. Identify what you want to change
node := "hylla/repo/CreateNode"

# 2. Check what depends on it
refs := FindReferences(node)
# Returns: ["hylla/service/Handler", "hylla/tests/CreateNode_test", "docs/api.md"]

# 3. Update those files manually
vi service/Handler.go
vi tests/CreateNode_test.go
vi docs/api.md

# 4. Check THEIR dependencies (cascade)
refs2 := FindReferences("hylla/service/Handler")
# Continue until all impacts handled

# 5. NOW commit your changes
git commit -m "Refactored CreateNode API"
```

### Post-Commit Workflow (Graph Update)

```bash
# After committing, update the graph
hylla update

# This triggers:
# - Git diff from last processed commit
# - Updates only changed nodes
# - Regenerates summaries (internal)
# - Updates graph metadata with new commit
```

## Implementation Roadmap

### Architectural Decisions Made (Design Phase Complete)

1. **Version Tracking**: Go semantic versions (v1.2.3) convert to integers (1002003) for efficient DGraph queries
2. **Branch Namespaces**: Each git branch gets `{project}-{branch}` namespace with duplication support
3. **Commit Tracking**: Stored at graph metadata level only - enables git diff incremental updates
4. **Edge Direction**: Code→Docs/Libraries/Papers for clean branch duplication and impact tracking
5. **Update Modes**: Dev mode (overwrite) vs Release mode (version history)
6. **Visibility Tracking**: Public/private marking for accurate API documentation
7. **Memory Efficiency**: Stream nodes to DB during processing, no accumulation
8. **Impact Analysis**: FindReferences() API for pre-commit workflow

### Implementation Required (Build Phase)

1. **Core Architecture**: Hexagonal pattern with ports/adapters
2. **FindReferences API**: Graph traversal for impact analysis
3. **LLM Integration**: Summary generation and doc→code reference identification
4. **Language Abstraction**: Interface layer to support languages beyond Go
5. **Transaction Support**: Atomic updates for crash recovery
6. **DGraph v25 Migration Path**: From field-based to true namespace isolation

## Key Insights

1. **Graph Metadata as Node**: NodeType="metadata" stores commit/version info, gets duplicated automatically
2. **Branch = Namespace**: Each git branch gets `project-branch` namespace
3. **Same Repo = Same Namespace**: Code and docs share namespace, distinguished by NodeType field
4. **Edge Direction Matters**: Code→Docs/Libraries/Papers enables clean branch duplication
5. **No Git Operations**: Hylla only READS git state (branch, diff), never modifies it
6. **Papers Always Separate**: Research papers get their own namespace regardless of location
