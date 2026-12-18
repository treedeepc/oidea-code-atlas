# Code Atlas

**Explore source code, read novels, compare historical events and learn new languages in one workspace.**

Atlas provides a workspace for reading source code in OpenIDEA. It currently offers core analysis for Rust, Java, Kotlin, Groovy, TypeScript, JavaScript, React (TSX / JSX), and Vue; analysis of syntax structure and candidate static relationships for Python, Go, PHP, C#, C, C++, Objective-C, Dart, Swift, Elixir, Haskell, Scala, Ruby, Odin, and Zig; and basic HTML / CSS analysis. Use it to get familiar with an unfamiliar project, find a starting point for development or maintenance, and study the project's architecture and design patterns.

Sass / SCSS, Less, and Stylus support file recognition, dependencies, source reading, and AI context. Atlas does not run preprocessors, expand mixins, or calculate the final CSS.

## Using Document Vault, Code Atlas and Markdown Exporter together

Open `首页.md` in **Document Vault** and link a note with `[First note](笔记/第一篇笔记.md)`. Right-click the home page or folder in the project tree and choose **Atlas: Analyze Current** to inspect links and backlinks. Open the note you want to share and use **Markdown Exporter** to create a PDF, PNG, editable Word document or offline HTML.

Each plugin works independently. They share ordinary Markdown files in the project. Encrypted `.oivault` files are excluded from analysis and export.

Place YAML metadata at the start of a Markdown file. Document Vault's tag editor also writes the `tags` field.

```markdown
---
title: 所有权与借用
date: 2026-12-18
aliases: [借用笔记]
tags: [Rust, 编程]
---
```

Analyze the notes folder to see titles, dates, aliases and tags in document summaries. Shared tags connect related notes. Link to the example from another note with `[[借用笔记]]`. Title and alias matches must be unique in the same analysis batch. Use relative paths across batches. Simple values and lists are supported. Complex YAML fields are skipped.

Browse all 366 dates offline in 史海拾贝 or request additional research. The calendar adapts [TodayInHistory](https://github.com/PrintNow/TodayInHistory) and [Chinese Wikipedia contributors' date pages](https://zh.wikipedia.org/wiki/历史上的今天) with selections, abridgments and corrections under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). Follow each day's source link to check details. Open 学习工坊 (Learning Workshop) to choose English and Rust lessons by stage.

## Reading and study

Choose a reading mode from the toolbar or use Atlas: Read in the project tree. Atlas detects plain-text encodings and hands complex documents to the host viewer. Import TXT, Markdown or JSON files, or bring Rust source files into the Rust course.

- **Novels** — Each character has a distinct color on the whole-book map. Highlight the current cast or select a legend entry to focus on AI analysis, local estimates or mentions in the same sentence. Select a line to see how two characters are related, how that changes and which passages support it. Right-click a misidentified character to hide the name and its connections throughout the book. Exclusions are saved locally and can be undone from the map toolbar. Drag, zoom or expand the map. Explore the plot, foreshadowing, character development and worldbuilding.
- **History** — Compare 43 entries on Chinese history with 50 on world history. Explore people, causes, consequences and conflicting accounts.
- **English and Rust** — Each course has 36 lessons across six stages with examples, exercises and review. Practice spoken English or read and rewrite Rust examples.

Save reading progress, paragraph bookmarks and chapter reflections locally. Expand the map or analysis pane independently. AI can check relationship clues against the text. Whole-book review shows an estimated request count, runs chapter by chapter and can resume after cancellation. It sends chapter text, candidate relationships, specified names and earlier note excerpts. Bookmarks and reflections stay private.

Optionally use your configured AI service for analysis and web research. Search requests use public topics and categories. Analysis sends the selected chapter, relevant earlier notes and applicable study material. Batches start on request, exclude exercise drafts and may incur model charges.

## Project Architecture Overview

Use the AI configured in Atlas to generate an overview of the current project's modules, responsibilities, and main dependencies, with source references and coverage information. When required settings are missing, open "Configure Model" from the overview. This entry disappears once configuration is complete; later changes are available in Settings. You do not need to replace the IDE Agent used for node explanations with the tool's model.

Architecture generation prepares a limited set of main entry points and necessary context on demand, without waiting for analysis of the entire project. The diagram is cached in the current project's .atlas/ and can be viewed when you reopen it. If only the directory listing has been loaded, Atlas indicates that source versions have not yet been checked. Click Refresh explicitly when you need an update; cancellation or failure keeps the existing diagram.

## Start Reading from the Map

- Opening Atlas first shows the actual directories and files. Expand a directory to browse its structure; source is read when you click a file. Click "Analyze This Directory" once to update the selected directory's results automatically in background batches, with progress and a stop action.
- Source navigation separates project code from third-party dependencies. Identify nodes by type icons, paths, and versions.
- Directories, packages, modules, and groups have separate nodes that you can expand and collapse level by level. Collapsed relationships are summarized at visible nodes; expanding reveals the actual children. When the canvas reaches its limit, necessary parents take priority, so deeply nested files are not flattened into one level.
- File cards show their package name, version, and relative directory. Distinguish files with the same name, such as mod.rs or lib.rs, by their origin. Long directories keep the trailing portion visible; hover to see the full information.
- Nodes with source comments show a one-line summary and a scrollable preview on hover. Source comments, reading notes, and AI explanations are displayed separately.
- Search for symbols, filter relationships, focus on a local map, and inspect upstream and downstream code. For files, directories, and packages, you can toggle project callers outside the current scope.
- View function calls, module imports and exports, class / interface inheritance, React component rendering, and actual dependency origins. Click a connection to highlight both endpoints.
- Java supports `.java`, showing packages, classes, interfaces, enums, records, annotations, fields, methods, and constructors, along with imports, inheritance, implementations, type uses, and call candidates that can be located in the supplied source. Maven / Gradle modules retain their own names, manifests, and declared versions.
- Kotlin supports `.kt` / `.kts`. Groovy supports `.groovy` / `.gvy` / `.gy` / `.gsh`, ordinary `.gradle` scripts, and `Jenkinsfile`. All three JVM languages share Maven / Gradle module information. Kotlin objects and properties and static Groovy declarations can appear in the source map. `build.gradle` / `settings.gradle` and their `.kts` variants are treated as build manifests rather than counted again as Groovy / Kotlin source.
- Python / Go / PHP / C#, C / C++ / Objective-C, Dart / Swift, and Elixir / Haskell / Scala / Ruby / Odin / Zig support actual source declarations, type references, static imports, and explicit call candidates. Locate types, methods, constructors, properties, and language-specific declarations from the map. Unknown receivers, ambiguous overloads, and dynamic dispatch remain unresolved.
- Entry points also cover `.pyi` / `.pyw`, `.csx`, common legacy PHP extensions, uppercase C++ `.C` / `.H`, and inline headers. `.mm` supports an Objective-C / C syntax subset; unsupported C++ constructs produce explicit syntax errors and incomplete coverage.
- `Package.swift`, `mix.exs`, and `build.zig` take precedence as build manifests so they are not counted again as source. Project manifests provide only static identity and limited dependency clues; Atlas does not execute build tasks.
- TypeScript supports `.ts` / `.mts` / `.cts`, JavaScript supports `.js` / `.mjs` / `.cjs`, React supports `.tsx` / `.jsx`, and Vue supports `.vue`. Components, classes, and interfaces have distinct types that can be filtered on the map.
- HTML / CSS provide elements, selectors, style variables, and dependencies. Read them alongside `.scss` / `.sass` / `.less` / `.styl` / `.stylus` files.
- Drag nodes to arrange your reading layout, or click "Format" to restore automatic layout. Save the view to restore manual positions later.
- A single click on a map or navigation node previews it only within Atlas. Choose **Go to Source** from the node's context menu to explicitly navigate to its file, function, or type.
- Source navigation verifies the target source. If analysis of other files updates the overall graph, an unchanged target can still be opened. If the target source has changed, Atlas explains why; select it again or use "Parse Current", then explicitly navigate again.
- In the maximized canvas, a single click selects a node. Double-click, or focus it and press Enter, to open source, explanations, and notes in a dialog. Close the dialog to continue browsing the maximized map.
- Choose "Atlas: Analyze Current" from the project tree, a file tab, or a supported source editor to view the direct upstream and downstream relationships of the selected file, directory, or supported project manifest. Source structure and calls take priority, and relationship connections remain visible when collapsed.
- Open the "Code Reading Guide" and choose a recommended route, or search for and select a start and end point. Read the source, points to focus on, and call evidence step by step.
- On-demand reading shows only the direct dependencies of the package containing the current source, preserving actual versions and origins from lockfiles. Third-party dependencies are collapsed by default and can be expanded on demand when source information and read permission are available.
- When a slice reaches its budget, an inline notice remains visible; continuing to expand does not repeatedly open dialogs. You can inspect actual usage, the limit for this operation, and the reason it was reached.
- Modules in a file relationship graph can be expanded level by level into actual child files and symbols. Collapsing restores the original scope, and expansion counts include only children that can currently be displayed.

Java, Kotlin, and Groovy are parsed inside the plugin. No local JDK is required, and Atlas does not run Maven / Gradle, the Kotlin compiler, or Groovy scripts. Build manifests provide only static module information and direct dependency declarations; property interpolation, parent configuration merging, dynamic Gradle configuration, and version catalogs are not evaluated. Java overload resolution, dynamic dispatch, reflection, dependency injection, Lombok / annotation-processor-generated code, Kotlin extension-function selection, and Groovy metaprogramming and closure delegation still require compiler or runtime verification. Atlas does not invent dependency source that has not been read.

The additional languages use Tree-sitter syntax trees built into the plugin. Projects do not need the corresponding compilers or runtimes installed, and Atlas does not execute source, package managers, macros, or build scripts. Neighboring files in a batch contribute declarations only. Source errors and budget limits are recorded explicitly; candidate calls are not a complete runtime call graph. See [Multilingual Analysis Support and Limitations](polyglot-analysis-2026-12-14.md) for detailed extensions, project manifests, and language boundaries.

Structural facts, syntax candidates, and uncovered areas are presented separately. Static paths on the map help explain source code; they do not indicate that actual program execution or component rendering has been recorded. JS / TS and component scripts use the plugin's built-in parser, without executing project scripts. Complex type inference, dynamic properties, and runtime component selection require further verification.

A compact toolbar and resizable sidebars leave more room for the map and source. Expand full origin details, signatures, and documentation as needed; package versions, source fingerprints, and historical snapshot notices remain visible.

A vertical pin means the reading panel is pinned; a tilted pin means it is unpinned. By default, Atlas analyzes only the area you are reading and reuses small cached slices after checking source versions. Click "Analyze Entire Project" separately when you need relationships across the repository; it shows processed counts and can be stopped. Old tasks do not resume automatically when Atlas is reopened.

For directory and entire-project analysis, both the recommended defaults and permitted maximums are 100,000 files, 500,000 nodes, and 2,000,000 relationships. The recommended per-file size is 4 MiB, cumulative source size is 512 MiB, and node / relationship / total graph data budgets are 256/256/768 MiB. Capacity is measured cumulatively across archive shards; the canvas still loads only the reading scope. Known historical default combinations are upgraded, while custom combinations are preserved. The budget actually used by an older graph is shown separately from current settings. "Restore Recommended Budgets" first fills the draft; saving updates only the catalog. Ordinary file reading and architecture entry-point reading retain smaller slice limits. Explicitly started directory tasks use the saved cumulative budgets, beginning with 8 target files per batch and then adapting to actual node, relationship, and byte pressure, up to 32 target files. Including required context, each batch is limited to 32 source files and 8 package manifests, lockfiles, or JS / TS configuration files. A single file with many relationships can advance in shards and is counted as complete only after all shards are saved successfully. Stopping or reaching a cumulative budget preserves completed results.

## Code Reading Guide

Recommended routes include tracing entry points, core calls, data-access clues, and external calls. You can also search by function name, fully qualified name, or file path and choose a start and end point. Each step provides reading focus and evidence for adjacent calls, with Previous, Next, and source navigation. The guide works without AI.

For additional explanation, explicitly click "Explain This Step with AI" or "Explain This Route with AI". "Write Reading Summary" prefills the route, source references, and items to verify; add your conclusions before saving. Completed AI explanations can also be added as notes tied to the source version.

Routes use the currently analyzed static calls and JSX or Vue template component-use relationships. Candidate relationships require source verification; data-access classifications are naming clues only. A one-way search covers at most 15 relationship steps and 5,000 nodes, and AI explanation of an entire route supports up to 16 steps with source. Saving the view lets you restore the route. Positions are retained when some nodes are not yet loaded, and relationships are checked again after a source snapshot update.

## Save Your Understanding with the Source Version

Attach learning notes to nodes. Completed AI explanations can become independent note drafts; edit and save them while retaining the original source version. Editing a note preserves earlier revisions. When source or dependency versions change, confirm migration before linking a note to the new version. The earlier text, bindings, and source excerpts remain available.

Reading records can organize current questions, key paths, candidate change locations, constraints to preserve, verification clues, and unresolved items. Save views, resume reading, and import or export complete reading results.

All of this is stored in .atlas/ at the current project root. Reading a third-party library does not write notes into its cache.

## AI Help for the Code You Are Reading

Atlas supports code explanation, architecture breakdown, design-pattern analysis, guided learning, reading summaries, and static flow explanations.

Choose IDE Agent collaboration or explicitly configure a model through a compatible API. Host collaboration first creates a task waiting to be sent; you must send it in the host. Results can be written back through Atlas tools or the current project's dedicated result file. You can also receive an existing JSON reply on the original task card. Compatible APIs support both Chat Completions and Responses. Maps, source reading, notes, and reading records remain available without AI configuration.

AI analysis includes its sources and scope. Design judgments still need to be checked against the source.

Compatible API explanations show a Markdown preview as text arrives, with headings, code, lists, and tables. Cancellation or failure preserves the unfinished text on the current page. Long code and wide tables scroll within their content area, and existing explanations do not need to be generated again.

When first access to a domain is waiting for permission, click "Notification Center" on the task card, then choose "Authorize and Continue" in the Atlas notification. If you cannot find the notification, you can resend it. The permissions page and manual native command remain available as recovery options.

## Open Atlas

In OpenIDEA's action search, run **Atlas: Open Source Reading Workspace** to browse directories and choose files to read. "Refresh Catalog" updates the file listing; use "Analyze Entire Project" only when you need analysis across the repository.

Use "Floating Window" or "Standalone Window" to move Atlas out of the main window, and "Dock Window" to return. Switching windows preserves the current project, map, and unsaved reading view; manually saved views remain separate. Save any unsaved notes, reading records, or settings before switching. This feature requires the ide.commands permission and an OpenIDEA build containing the fixes for the cross-window message bridge and view handoff. The host issues in the original 0.1.60 release cannot be resolved by upgrading the plugin alone.

Author: TreeDeep

Email: shushen@treedeep.cn

Website: [treedeep.cn](https://treedeep.cn)

## Connect through MCP

The host must declare mcp.project-root-isolation.v1 at activation. Without it, atlas_status reports isolation unavailable and all other MCP calls are denied. The canvas and menus remain available.

Use the OpenIDEA MCP server to analyze saved files independently or work with the live canvas. Analyze directories, trace calls and impact, navigate source, save notes, export records, and request AI explanations. Obtain the project ID with atlas_status, then initialize the workspace with atlas_analysis. Confirm workspace changes and model requests in the IDE.
